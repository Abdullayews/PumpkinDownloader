//! pumpkin-ffi - JNI bridge: exposes the Pumpkin engine to the Android app.
//!
//! Design: the Rust side starts a tokio runtime once at init; Java calls
//! `nativeAdd/nativeStart/...`; events flow back to Java through
//! `NativeCallbacks.onEvent(String json)`.
//! JSON contract: http/engine structures are serialized with serde.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use jni::objects::{JClass, JObject, JString, JValue};
use jni::sys::{jint, jboolean};
use jni::{JNIEnv, JavaVM};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use pumpkin_engine::{Engine, ItemOptions, NetworkConfig, Source};
use uuid::Uuid;

struct Global {
    rt: Runtime,
    engine: Engine,
}

static GLOBAL: OnceLock<Global> = OnceLock::new();

/// Apply the global network configuration (User-Agent / proxy / SSL).
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeSetConfig(
    mut env: JNIEnv,
    _class: JClass,
    user_agent: JString,
    proxy: JString,
    verify_ssl: jboolean,
) {
    let ua = env.get_string(&user_agent).map(String::from).unwrap_or_default();
    let proxy = env.get_string(&proxy).map(String::from).unwrap_or_default();
    let cfg = NetworkConfig {
        user_agent: (!ua.is_empty()).then(|| ua),
        proxy: (!proxy.is_empty()).then(|| proxy),
        verify_ssl: verify_ssl != 0,
    };
    with_global(|g| g.engine.set_network(cfg));
}

fn java_vm(env: &mut JNIEnv) -> JavaVM {
    unsafe { env.get_java_vm().expect("get_java_vm") }
}

/// Emit one event: attach the current thread to the JVM and invoke the
/// callback's `onEvent(String)` method with the JSON payload.
fn emit_to_java(vm: &JavaVM, cb: &jni::objects::GlobalRef, json: &str) {
    if let Ok(mut env) = vm.attach_current_thread() {
        let jstr = match env.new_string(json) {
            Ok(s) => s,
            Err(_) => return,
        };
        let class = match env.find_class("com/pumpkin/core/NativeCallbacks") {
            Ok(c) => c,
            Err(_) => return,
        };
        let _ = env.call_method(
            cb.as_obj(),
            "onEvent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&jstr)],
        );
        let _ = unsafe { class };
    }
}

/// Pump thread: converts every event to JSON and forwards it to the Java callback.
fn spawn_event_pump(vm: JavaVM, cb: jni::objects::GlobalRef, mut rx: tokio::sync::broadcast::Receiver<pumpkin_engine::Event>) {
    std::thread::spawn(move || {
        let _ = vm.attach_current_thread();
        while let Ok(ev) = rx.blocking_recv() {
            let json = serde_json::to_string(&ev).unwrap_or_default();
            emit_to_java(&vm, &cb, &json);
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeInit(
    mut env: JNIEnv,
    _class: JClass,
    db_path: JString,
    download_dir: JString,
    cb: JObject,
) -> jint {
    let vm = java_vm(&mut env);
    let db_path: String = env.get_string(&db_path).unwrap().into();
    let download_dir: String = env.get_string(&download_dir).unwrap().into();

    let rt = tokio::runtime::Builder::new_multi_thread()
.worker_threads(2)
.enable_all()
.build()
.expect("tokio runtime");

    let engine = match Engine::open(std::path::Path::new(&db_path), PathBuf::from(&download_dir)) {
        Ok(e) => e,
        Err(_) => return -1,
    };

    // Register the callback that pumps events to Java.
    let rx = engine.subscribe();
    let cb_ref = env.new_global_ref(cb).expect("global ref");
    spawn_event_pump(vm, cb_ref, rx);

    if GLOBAL.set(Global { rt, engine }).is_err() {
        // Second call: keep the first instance.
    }
    0
}

fn with_global<R>(f: impl FnOnce(&Global) -> R) -> R {
    let g = GLOBAL.get().expect("nativeInit not called");
    f(g)
}

/// Add a URL to the queue; returns the item id as a Java string.
/// `mirrors_json` = JSON array of strings, `headers_json` = JSON array of
/// [name, value] pairs; empty strings mean "not set".
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeAdd(
    mut env: JNIEnv,
    _class: JClass,
    url: JString,
    filename: JString,
    parts: jint,
    mirrors_json: JString,
    headers_json: JString,
    md5: JString,
    sha256: JString,
    cookie_jar: JString,
) -> jni::sys::jstring {
    let url: String = env.get_string(&url).unwrap().into();
    let filename: Option<String> = if filename.is_null() {
        None
    } else {
        Some(env.get_string(&filename).unwrap().into())
    };
    let mirrors: Vec<String> = serde_json::from_str(
        &env.get_string(&mirrors_json).map(String::from).unwrap_or_default(),
    )
    .unwrap_or_default();
    let headers: Vec<(String, String)> = serde_json::from_str(
        &env.get_string(&headers_json).map(String::from).unwrap_or_default(),
    )
    .unwrap_or_default();
    let md5: Option<String> = env.get_string(&md5).map(String::from).ok().filter(|s| !s.is_empty());
    let sha256: Option<String> = env.get_string(&sha256).map(String::from).ok().filter(|s| !s.is_empty());
    let jar: Option<String> = env.get_string(&cookie_jar).map(String::from).ok().filter(|s| !s.is_empty());
    let opts = ItemOptions {
        parts: parts as u32,
        mirrors,
        headers,
        expected_md5: md5,
        expected_sha256: sha256,
        cookies_jar: jar,
        ..Default::default()
    };
    let res = with_global(|g| g.engine.add(Source::Http { url }, filename, opts));
    match res {
        Ok(id) => env.new_string(id.to_string()).unwrap().into_raw(),
        Err(_) => env.new_string("").unwrap().into_raw(),
    }
}

/// Extract the first URL from arbitrary text (clipboard/prose); empty string if none.
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeExtractUrl(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
) -> jni::sys::jstring {
    let text: String = env.get_string(&text).unwrap().into();
    let url = pumpkin_http::extract_url(&text).unwrap_or_default();
    env.new_string(url).unwrap().into_raw()
}

/// Start the download for an id (async; does not block the Java thread).
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    id: JString,
) -> jboolean {
    let id: String = env.get_string(&id).unwrap().into();
    let id = match Uuid::parse_str(&id) {
        Ok(u) => u,
        Err(_) => return 0,
    };
    let client = with_global(|g| {
        let cfg = g.engine.network();
        pumpkin_engine::build_client(&cfg).unwrap_or_else(|_| reqwest::Client::new())
    });
    // The engine lives in a static; move a reference into the spawned task.
    let g = GLOBAL.get().unwrap();
    let engine: &'static Engine = unsafe { std::mem::transmute(&g.engine) };
    g.rt.spawn(async move {
        let _ = engine.start(id, client).await;
    });
    1
}

#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativePause(
    mut env: JNIEnv,
    _class: JClass,
    id: JString,
) -> jboolean {
    let id: String = env.get_string(&id).unwrap().into();
    let id = match Uuid::parse_str(&id) {
        Ok(u) => u,
        Err(_) => return 0,
    };
    with_global(|g| g.engine.pause(id).is_ok()) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeResume(
    mut env: JNIEnv,
    _class: JClass,
    id: JString,
) -> jboolean {
    let id: String = env.get_string(&id).unwrap().into();
    let id = match Uuid::parse_str(&id) {
        Ok(u) => u,
        Err(_) => return 0,
    };
    with_global(|g| g.engine.resume(id).is_ok()) as jboolean
}

/// Pause every active item at once.
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativePauseAll(_env: JNIEnv, _class: JClass) {
    with_global(|g| g.engine.pause_all());
}

/// Resume every paused item at once.
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeResumeAll(_env: JNIEnv, _class: JClass) {
    with_global(|g| {
        for it in g.engine.list() {
            if it.state == "paused" || it.state == "queued" {
                let _ = g.engine.resume(it.id);
            }
        }
    });
}

/// Remove every item in the given state list ("running,paused,queued,..." or "" = all).
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeRemoveAll(
    mut env: JNIEnv,
    _class: JClass,
    states: JString,
) {
    let states: String = env.get_string(&states).map(String::from).unwrap_or_default();
    let want: Vec<String> = states.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    with_global(|g| {
        for it in g.engine.list() {
            if want.is_empty() || want.contains(&it.state) {
                let _ = g.engine.remove(it.id, false);
            }
        }
    });
}

/// Finished-download history as a JSON array, newest first.
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeHistory(
    mut env: JNIEnv,
    _class: JClass,
) -> jni::sys::jstring {
    let items = with_global(|g| g.engine.history());
    let json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
    env.new_string(json).unwrap().into_raw()
}

/// Delete every history row.
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeClearHistory(_env: JNIEnv, _class: JClass) {
    with_global(|g| {
        let _ = g.engine.clear_history();
    });
}

#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeRemove(
    mut env: JNIEnv,
    _class: JClass,
    id: JString,
    delete_file: jboolean,
) -> jboolean {
    let id: String = env.get_string(&id).unwrap().into();
    let id = match Uuid::parse_str(&id) {
        Ok(u) => u,
        Err(_) => return 0,
    };
    with_global(|g| g.engine.remove(id, delete_file != 0).is_ok()) as jboolean
}

/// Queue snapshot: returns a JSON array (one object per item).
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeList(
    mut env: JNIEnv,
    _class: JClass,
) -> jni::sys::jstring {
    let items = with_global(|g| g.engine.list());
    let json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
    env.new_string(json).unwrap().into_raw()
}

#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeProbe(
    mut env: JNIEnv,
    _class: JClass,
    url: JString,
) -> jni::sys::jstring {
    let url: String = env.get_string(&url).unwrap().into();
    let client = with_global(|g| {
        let cfg = g.engine.network();
        pumpkin_engine::build_client(&cfg).unwrap_or_else(|_| reqwest::Client::new())
    });
    let out = with_global(|g| {
        g.rt.block_on(async {
            match pumpkin_http::probe_url(&url, &client).await {
                Ok(info) => serde_json::to_string(&info).unwrap_or_default(),
                Err(e) => format!("{{\"error\":\"{}\"}}", e).replace('\n', " "),
            }
        })
    });
    env.new_string(out).unwrap().into_raw()
}
