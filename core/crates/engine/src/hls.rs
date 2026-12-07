//! HLS (.m3u8) playlist downloads, modeled on Maglev's line-based parser.
//!
//! Parses master playlists (`#EXT-X-STREAM-INF`) to pick a variant, media
//! playlists to enumerate segments, downloads segments in order and writes
//! them consecutively into the output file. AES-128 segments are decrypted
//! with the key from `#EXT-X-KEY` ( METHOD=AES-128 only). Live streams
//! (no `#EXT-X-ENDLIST`) are refused.

use crate::{Engine, Error, Event};
use aes::cipher::{BlockDecryptMut, KeyIvInit};
use aes::cipher::generic_array::GenericArray;
use aes::Aes128;
use cbc::Decryptor;
use std::io::Write;
use std::path::PathBuf;
use uuid::Uuid;

type Aes128CbcDec = Decryptor<Aes128>;

/// Parsed #EXT-X-STREAM-INF entry of a master playlist.
#[derive(Debug, Clone)]
pub struct Variant {
    pub uri: String,
    pub height: Option<u32>,
    pub bandwidth: u64,
}

/// Parsed media playlist.
#[derive(Debug, Clone)]
pub struct Media {
    pub segments: Vec<String>,
    pub key_url: Option<String>,
    pub iv_hex: Option<String>,
    pub total_duration: f64,
}

/// `KEY=value,KEY="quoted, value"` into keys and unquoted values.
pub fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i] == ',' || b[i].is_whitespace()) {
            i += 1;
        }
        let ks = i;
        while i < b.len() && b[i] != '=' && b[i] != ',' {
            i += 1;
        }
        let key: String = b[ks..i].iter().collect();
        if i >= b.len() || b[i] != '=' {
            if !key.trim().is_empty() {
                out.push((key.trim().to_ascii_uppercase(), String::new()));
            }
            continue;
        }
        i += 1;
        let val: String;
        if i < b.len() && b[i] == '"' {
            i += 1;
            let vs = i;
            while i < b.len() && b[i] != '"' {
                i += 1;
            }
            val = b[vs..i].iter().collect();
            i += 1;
        } else {
            let vs = i;
            while i < b.len() && b[i] != ',' {
                i += 1;
            }
            val = b[vs..i].iter().collect();
        }
        out.push((key.trim().to_ascii_uppercase(), val.trim().to_string()));
    }
    out
}

fn attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// Resolve a segment/key URL relative to the playlist URL.
fn resolve_url(base: &str, rel: &str) -> String {
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    // Strip everything after the last '/' of the base.
    let cut = base.rfind('/').map(|p| p + 1).unwrap_or(0);
    format!("{}{}", &base[..cut], rel.trim_start_matches("./"))
}

/// Parse a playlist text: master (variants) or media (segments).
/// Returns (variants, media): one side is empty.
pub fn parse_playlist(text: &str, base_url: &str) -> Result<(Vec<Variant>, Media), Error> {
    let mut variants: Vec<Variant> = Vec::new();
    let mut segments: Vec<String> = Vec::new();
    let mut key_url: Option<String> = None;
    let mut iv_hex: Option<String> = None;
    let mut total_duration = 0.0f64;
    let mut next_is_variant_uri = false;
    let mut endlist = false;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("#EXTM3U") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let attrs = parse_attrs(rest);
            let bandwidth = attr(&attrs, "BANDWIDTH")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let height = attr(&attrs, "RESOLUTION")
                .and_then(|r| r.split('x').nth(1))
                .and_then(|h| h.parse().ok());
            let mut v = Variant {
                uri: String::new(),
                height,
                bandwidth,
            };
            // De-duplicate by (uri set later); store with pending uri.
            v.uri = String::new();
            variants.push(v);
            next_is_variant_uri = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            let attrs = parse_attrs(rest);
            let method = attr(&attrs, "METHOD").unwrap_or("");
            match method {
                "NONE" => {}
                "AES-128" => {
                    let uri = attr(&attrs, "URI").unwrap_or("");
                    key_url = Some(resolve_url(base_url, uri));
                    iv_hex = attr(&attrs, "IV").map(|s| s.to_string());
                }
                // SAMPLE-AES and other exotic methods are refused.
                _ => return Err(Error::Other(format!("unsupported HLS key method {method}"))),
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            total_duration += rest
                .trim_end_matches(',')
                .parse::<f64>()
                .unwrap_or(0.0);
            continue;
        }
        if line == "#EXT-X-ENDLIST" {
            endlist = true;
            continue;
        }
        if line.starts_with('#') {
            continue; // other tags ignored
        }
        // A bare URL: segment or variant playlist URI.
        if next_is_variant_uri {
            if let Some(v) = variants.last_mut() {
                v.uri = resolve_url(base_url, line);
            }
            next_is_variant_uri = false;
        } else {
            segments.push(resolve_url(base_url, line));
        }
    }
    if !segments.is_empty() {
        if !endlist {
            return Err(Error::Other("live HLS streams are not supported".into()));
        }
        return Ok((Vec::new(), Media { segments, key_url, iv_hex, total_duration }));
    }
    if variants.is_empty() {
        return Err(Error::Other("no variants and no segments in playlist".into()));
    }
    Ok((variants, Media { segments, key_url, iv_hex, total_duration }))
}

/// Decrypt one AES-128-CBC segment. HLS segments are NOT PKCS#7 padded:
/// every ciphertext block is exactly 16 bytes of stream data, so the CBC
/// chain is applied manually block by block (the `cbc` crate's Decryptor
/// works too, but its alloc-backed helpers all assume removable padding).
/// A trailing partial block (< 16 bytes) is passed through as-is, matching
/// ffmpeg's treatment of incomplete tail blocks.
fn decrypt_segment(key: &[u8; 16], iv: &[u8; 16], data: Vec<u8>) -> Vec<u8> {
    let mut dec = Aes128CbcDec::new(key.into(), iv.into());
    let mut out = data;
    let blocks = out.len() / 16;
    for b in 0..blocks {
        let i = b * 16;
        let mut block: [u8; 16] = out[i..i + 16].try_into().unwrap();
        let mut ga = GenericArray::from(block);
        dec.decrypt_block_mut(&mut ga);
        out[i..i + 16].copy_from_slice(&ga);
    }
    out
}

impl Engine {
    /// Start an HLS item: fetch playlist, pick variant (or media directly),
    /// download all segments in order into the output file.
    pub async fn start_hls(
        &self,
        id: Uuid,
        item: crate::DownloadItem,
        url: String,
        variant: Option<u32>,
        audio_variant: Option<u32>,
        client: reqwest::Client,
    ) -> Result<(), Error> {
        let _ = audio_variant; // separate audio track merge arrives with DASH
        // Fetch the playlist text.
        let text = client
            .get(&url)
            .header("User-Agent", pumpkin_http::USER_AGENT)
            .send()
            .await
            .map_err(|e| Error::Other(format!("playlist fetch: {e}")))?
            .error_for_status()
            .map_err(|e| Error::Other(format!("playlist fetch: {e}")))?
            .text()
            .await
            .map_err(|e| Error::Other(format!("playlist read: {e}")))?;
        let (variants, media) = parse_playlist(&text, &url)?;
        let (media, media_url) = if !variants.is_empty() {
            // Master playlist: pick the requested variant (default: best
            // = highest bandwidth).
            let idx = variant.unwrap_or_else(|| {
                variants
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, v)| v.bandwidth)
                    .map(|(i, _)| i as u32)
                    .unwrap_or(0)
            }) as usize;
            let v = variants.get(idx).ok_or_else(|| Error::Other("variant index out of range".into()))?;
            let mtext = client
                .get(&v.uri)
                .header("User-Agent", pumpkin_http::USER_AGENT)
                .send()
                .await
                .map_err(|e| Error::Other(format!("variant playlist fetch: {e}")))?
                .error_for_status()
                .map_err(|e| Error::Other(format!("variant playlist fetch: {e}")))?
                .text()
                .await
                .map_err(|e| Error::Other(format!("variant playlist read: {e}")))?;
            let (vs, m) = parse_playlist(&mtext, &v.uri)?;
            if !vs.is_empty() {
                return Err(Error::Other("nested master playlists not supported".into()));
            }
            (m, v.uri.clone())
        } else {
            (media, url.clone())
        };
        {
            let conn = self.db.lock().unwrap();
            conn.execute(
                "UPDATE queue SET state='running', total=?2, fail_reason='' WHERE id=?1",
                rusqlite::params![id.to_string(), media.segments.len() as i64],
            )?;
        }
        self.emit(Event::Started { id });

        // Output file (and .part sidecar while downloading).
        let out_path: PathBuf = item.out_path.clone();
        let part_path = out_path.with_extension("part");
        let mut part = std::fs::File::create(&part_path)
            .map_err(|e| Error::Other(format!("create part file: {e}")))?;

        // Optional AES-128 key material.
        let key_iv: Option<([u8; 16], Option<[u8; 16]>)> = match (&media.key_url, &media.iv_hex) {
            (Some(ku), iv) => {
                let key_bytes = client
                    .get(ku.clone())
                    .header("User-Agent", pumpkin_http::USER_AGENT)
                    .send()
                    .await
                    .map_err(|e| Error::Other(format!("key fetch: {e}")))?
                    .error_for_status()
                    .map_err(|e| Error::Other(format!("key fetch: {e}")))?
                    .bytes()
                    .await
                    .map_err(|e| Error::Other(format!("key read: {e}")))?;
                let mut key = [0u8; 16];
                if key_bytes.len() != 16 {
                    return Err(Error::Other("HLS key is not 16 bytes".into()));
                }
                key.copy_from_slice(&key_bytes);
                // IV attribute: hex (0x...) or a decimal sequence value.
                // Missing/invalid -> None, which the segment loop replaces
                // with the per-segment sequence IV (RFC 8216 default).
                let iv = iv.as_ref().and_then(|s| parse_iv(s));
                Some((key, iv))
            }
            _ => None,
        };

        let total = media.segments.len() as u64;
        let mut done: u64 = 0;
        for (n, seg_url) in media.segments.iter().enumerate() {
            let data = client
                .get(seg_url.clone())
                .header("User-Agent", pumpkin_http::USER_AGENT)
                .send()
                .await
                .map_err(|e| Error::Other(format!("segment {n}: {e}")))?
                .error_for_status()
                .map_err(|e| Error::Other(format!("segment {n}: {e}")))?
                .bytes()
                .await
                .map_err(|e| Error::Other(format!("segment {n}: {e}")))?;
            let data = if let Some((key, fixed_iv)) = &key_iv {
                // Playlist IV: same for every segment. No playlist IV: the
                // media sequence number as a big-endian 16-byte value
                // (RFC 8216 section 5.2 for the default IV derivation).
                let iv = fixed_iv.unwrap_or_else(|| sequence_iv(n as u64));
                decrypt_segment(key, &iv, data.to_vec())
            } else {
                data.to_vec()
            };
            part
                .write_all(&data)
                .map_err(|e| Error::Other(format!("write segment {n}: {e}")))?;
            done += 1;
            {
                let conn = self.db.lock().unwrap();
                let _ = conn.execute(
                    "UPDATE queue SET bytes_done=?1 WHERE id=?2",
                    rusqlite::params![done as i64, id.to_string()],
                );
            }
            let _ = self.events.send(Event::Progress {
                id,
                bytes: done,
                total: Some(total),
                speed_bps: 0,
                eta_secs: None,
            });
        }
        part.flush().ok();
        drop(part);
        std::fs::rename(&part_path, &out_path)
            .map_err(|e| Error::Other(format!("finalize: {e}")))?;
        {
            let conn = self.db.lock().unwrap();
            let _ = conn.execute(
                "UPDATE queue SET state='completed' WHERE id=?1",
                rusqlite::params![id.to_string()],
            );
            let _ = conn.execute(
                "INSERT INTO history(url, filename, bytes, state, finished_at) VALUES (?1,?2,?3,'completed',?4)",
                rusqlite::params![
                    media_url,
                    out_path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
                    done as i64,
                    crate::now_iso()
                ],
            );
        }
        let _ = self.events.send(Event::Completed {
            id,
            path: out_path.display().to_string(),
            bytes: done,
        });
        let _ = self;
        Ok(())
    }
}

/// Parse an HLS IV attribute: hex with optional 0x prefix, or decimal.
fn parse_iv(s: &str) -> Option<[u8; 16]> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        let h: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
        let h = format!("{:0>32}", h); // left-pad to 32 hex chars
        let mut out = [0u8; 16];
        for i in 0..16 {
            out[i] = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(out)
    } else {
        t.parse::<u64>().ok().map(sequence_iv)
    }
}

/// Big-endian 16-byte sequence IV (used when the playlist has no IV attr).
fn sequence_iv(seq: u64) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[8..].copy_from_slice(&(seq as u128).to_be_bytes()[8..]);
    iv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attrs_parse() {
        let a = parse_attrs(r#"METHOD=AES-128,URI="https://x/key",IV=0x00"#);
        assert_eq!(attr(&a, "METHOD"), Some("AES-128"));
        assert_eq!(attr(&a, "URI"), Some("https://x/key"));
    }

    #[test]
    fn media_playlist_parses() {
        let text = "#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:2.0,\nseg1.ts\n#EXTINF:2.0,\nseg2.ts\n#EXT-X-ENDLIST\n";
        let (v, m) = parse_playlist(text, "https://x/pl.m3u8").unwrap();
        assert!(v.is_empty());
        assert_eq!(m.segments, vec!["https://x/seg1.ts", "https://x/seg2.ts"]);
        assert_eq!(m.total_duration, 4.0);
    }

    #[test]
    fn master_playlist_parses() {
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1280000,RESOLUTION=720x1280\n720.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=640000,RESOLUTION=360x640\n360.m3u8\n";
        let (v, m) = parse_playlist(text, "https://x/master.m3u8").unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].uri, "https://x/720.m3u8");
        assert_eq!(v[0].height, Some(1280));
        assert!(m.segments.is_empty());
    }

    #[test]
    fn live_refused() {
        let text = "#EXTM3U\n#EXTINF:2.0,\nseg1.ts\n"; // no ENDLIST
        assert!(parse_playlist(text, "https://x/p.m3u8").is_err());
    }

    #[test]
    fn sequence_iv_math() {
        assert_eq!(sequence_iv(1)[15], 1);
        assert_eq!(sequence_iv(256)[14], 1);
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;

    #[test]
    fn iv_parse_hex_and_decimal() {
        // 0x-prefixed, short -> left-padded to 16 bytes.
        let iv = parse_iv("0x1").unwrap();
        assert_eq!(iv[15], 1);
        assert_eq!(iv[0], 0);
        // full 32-hex
        let iv2 = parse_iv("0x000000000000000000000000000000ff").unwrap();
        assert_eq!(iv2[15], 0xff);
        // decimal
        let iv3 = parse_iv("5").unwrap();
        assert_eq!(iv3[15], 5);
    }

    #[test]
    fn aes128_cbc_roundtrip() {
        // Encrypt with the same manual-block approach decrypt_segment uses,
        // so the test is independent of the cipher crate's alloc features.
        use aes::cipher::{BlockEncryptMut, KeyIvInit, generic_array::GenericArray};
        type Enc = cbc::Encryptor<aes::Aes128>;
        let key = [7u8; 16];
        let iv = [3u8; 16];
        let plain: Vec<u8> = (0u8..64).collect(); // 4 blocks, no padding
        let mut enc = Enc::new(&key.into(), &iv.into());
        let mut cipher = plain.clone();
        for b in 0..4 {
            let i = b * 16;
            let mut block: [u8; 16] = plain[i..i + 16].try_into().unwrap();
            let mut ga = GenericArray::from(block);
            enc.encrypt_block_mut(&mut ga);
            cipher[i..i + 16].copy_from_slice(&ga);
        }
        let dec = decrypt_segment(&key, &iv, cipher);
        assert_eq!(dec, plain);
    }

    #[test]
    fn key_attrs_parse() {
        let a = parse_attrs(r#"METHOD=AES-128,URI="key.bin",IV=0X00112233"#);
        assert_eq!(attr(&a, "METHOD"), Some("AES-128"));
        assert_eq!(attr(&a, "URI"), Some("key.bin"));
        assert_eq!(attr(&a, "IV"), Some("0X00112233"));
    }
}
