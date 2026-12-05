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

use pumpkin_engine::{Engine, ItemOptions, Source};
use uuid::Uuid;

struct Global {
    rt: Runtime,
    engine: Engine,
}

static GLOBAL: OnceLock<Global> = OnceLock::new();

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
#[no_mangle]
pub extern "system" fn Java_com_pumpkin_core_Native_nativeAdd(
    mut env: JNIEnv,
    _class: JClass,
    url: JString,
    filename: JString,
    parts: jint,
) -> jni::sys::jstring {
    let url: String = env.get_string(&url).unwrap().into();
    let filename: Option<String> = if filename.is_null() {
        None
    } else {
        Some(env.get_string(&filename).unwrap().into())
    };
    let opts = ItemOptions { parts: parts as u32,..Default::default() };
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
    let client = reqwest::Client::builder()
.user_agent("Pumpkin/0.1 (Android)")
.build()
.unwrap();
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
    let vm = java_vm(&mut env);
    let _ = vm;
    let client = reqwest::Client::new();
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
