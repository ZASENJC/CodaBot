//! UIKit 和手机 Rust 宿主之间的进程内桥。请求和响应只在调用期间借用对方的内存。
#![allow(non_snake_case, non_upper_case_globals)]

use coda_core::storage::{DataRoots, TrustedLayout};
use coda_runtime::mobile::{MobileCall, MobileHost, MobileHostConfig};
use serde::Deserialize;
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::runtime::Runtime;

struct Application {
    runtime: Runtime,
    host: Arc<MobileHost>,
}
static application: OnceLock<Application> = OnceLock::new();
static starting: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Startup {
    directory: PathBuf,
    version: String,
    device: String,
    name: String,
}

fn start(config: Startup, lifeChanged: extern "C" fn()) -> Result<(), String> {
    let _guard = starting.lock().map_err(|_| "初始化已中断")?;
    if application.get().is_some() {
        return Ok(());
    }
    let roots = DataRoots::resolve(TrustedLayout {
        install: &config.directory,
        home: &config.directory,
        dataOverride: None,
        botOverride: None,
        xdgDataHome: None,
        tauriDev: false,
    })
    .map_err(|_| "应用数据目录不可用")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()
        .map_err(|_| "无法初始化异步运行环境")?;
    let host = runtime
        .block_on(MobileHost::startNative(MobileHostConfig {
            dataDir: roots.data,
            botHome: roots.bots,
            webRoot: config.directory.join("static"),
            deviceName: config.name,
            deviceUniqueId: Some(config.device),
            appVersion: config.version,
            initialLifecycleRevision: 0,
            initialAttached: true,
            lifeChanged,
        }))
        .map_err(|e| e.to_string())?;
    application
        .set(Application { runtime, host })
        .map_err(|_| "宿主已启动".to_owned())
}

type Receive = extern "C" fn(*mut c_void, *const u8, usize);

/// # Safety
/// UIKit 提供有效的 UTF-8 JSON 和同步错误接收器，调用方在后台队列等待启动。
/// lifeChanged 是进程期有效、无上下文的函数指针，允许从运行时线程调用。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosStart(
    bytes: *const u8,
    count: usize,
    context: *mut c_void,
    receive: Receive,
    lifeChanged: extern "C" fn(),
) -> bool {
    let result = catch_unwind(|| {
        let config = unsafe { read(bytes, count, 16384) }
            .and_then(|data| serde_json::from_slice(data).ok())
            .ok_or_else(|| "启动配置无效".to_owned())?;
        start(config, lifeChanged)
    })
    .unwrap_or_else(|_| Err("启动本机服务失败".into()));
    if let Err(e) = result {
        receive(context, e.as_ptr(), e.len());
        return false;
    }
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn codaIosLifecycle(revision: i64, active: bool) {
    let _ = catch_unwind(|| {
        if let Some(app) = application.get() {
            let _scope = app.runtime.enter();
            app.host.setLifecycle(revision, active);
        }
    });
}

unsafe fn read<'a>(data: *const u8, size: usize, limit: usize) -> Option<&'a [u8]> {
    if size == 0 {
        return Some(&[]);
    }
    if data.is_null() || size > limit {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(data, size) })
}

/// # Safety
/// 两个输入缓冲区在本次调用期间有效。返回的非空指针必须由调用者交给 codaIosClose 一次。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosOpen(
    meta: *const u8,
    size: usize,
    bytes: *const u8,
    count: usize,
) -> *mut MobileCall {
    catch_unwind(|| {
        let app = application.get()?;
        let metadata = unsafe { read(meta, size, MobileCall::MAX_METADATA) }?;
        let payload = unsafe { read(bytes, count, MobileCall::MAX_PAYLOAD) }?;
        let call = app.host.openCall(app.runtime.handle(), metadata, payload)?;
        Some(Box::into_raw(Box::new(call)))
    })
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// 指针在读操作完成前保持有效。只在后台调用，receive 必须同步复制数据。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosRead(
    call: *const MobileCall,
    context: *mut c_void,
    receive: Receive,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(call) = (unsafe { call.as_ref() }) else {
            return -1;
        };
        call.read(|bytes| receive(context, bytes.as_ptr(), bytes.len()))
    }))
    .unwrap_or(-1)
}

/// # Safety
/// 调用方在取消期间持有有效引用。取消可以与读操作并发。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosCancel(call: *const MobileCall) {
    if let Some(call) = unsafe { call.as_ref() } {
        call.cancel();
    }
}

/// # Safety
/// 只在最后一份 Swift 强引用释放、所有读取和取消调用返回后释放一次。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn codaIosClose(call: *mut MobileCall) {
    if !call.is_null() {
        drop(unsafe { Box::from_raw(call) });
    }
}
