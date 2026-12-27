//! Process group primitives and the long-lived gateway host for the desktop shell.
#![allow(non_snake_case, non_upper_case_globals)]
pub mod processGroup;
pub mod runtime;

/// 抬高本进程能同时打开的文件与连接数。macOS 从访达启动的应用默认只有 256 个，
/// 而每个本机内核会话都要占几条工具包连接，会话开多了会连不上。
#[cfg(unix)]
pub fn raiseFileLimit() {
    // macOS 不接受更大的值。
    const wanted: libc::rlim_t = 10_240;
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
            return;
        }
        let target = wanted.min(limit.rlim_max);
        if limit.rlim_cur < target {
            limit.rlim_cur = target;
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
        }
    }
}
