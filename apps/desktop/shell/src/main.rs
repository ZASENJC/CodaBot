#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[allow(non_upper_case_globals)]
#[global_allocator]
static workerAlloc: coda_docs::extract::BoundedWorkerAlloc =
    coda_docs::extract::BoundedWorkerAlloc::new();

fn main() {
    #[cfg(all(windows, feature = "product-bot"))]
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--coda-life-reminder") {
        use windows::{Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW}, core::w};
        // SAFETY: 提醒进程只显示固定文字，个人记录不进入系统任务参数。
        unsafe { let _ = MessageBoxW(None, w!("有一项生活提醒已到期，请打开 Coda 查看。"), w!("Coda Bot"), MB_OK | MB_ICONINFORMATION); }
        return;
    }
    // worker 子进程（参数均以 `--coda-` 开头）只把日志写到 stderr，由父进程并入主日志。
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg.to_str().is_some_and(|arg| arg.starts_with("--coda-")))
    {
        coda_core::diagnostics::initStderr();
    }
    if let Some(code) = coda_runtime::plugins::tryRunCompilerWorker() {
        std::process::exit(code);
    }
    if let Some(code) = coda_docs::extract::tryRunDocExtractWorker() {
        std::process::exit(code);
    }
    if let Some(code) = coda_docs::sandbox::tryRunDocSessionWorker() {
        std::process::exit(code);
    }
    if let Some(code) = coda_runtime::mcpServer::tryRunStdioWorker() {
        std::process::exit(code);
    }
    #[cfg(feature = "product-bot")]
    if let Some(code) = coda_remote_desktop::tryRunWorker() {
        std::process::exit(code);
    }
    #[cfg(feature = "product-bot")]
    if let Some(code) = coda_device_screen::tryRunWorker() {
        std::process::exit(code);
    }
    coda_desktop_lib::runDesktop(coda_desktop_lib::LaunchOptions::fromCurrentArgs());
}
