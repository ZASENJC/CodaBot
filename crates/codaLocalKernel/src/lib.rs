//! 本机外部内核接入：官方 `agy acp`、DeepSeek Harness（`dsh`）与本机 Codex 的进程、会话、额度和安装管理，
//! 由 Harness、Science 与 Bot 单聊共用。不依赖 SSH 与同步代码，也不反向依赖 `coda-runtime`。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod acp;
pub mod action;
pub mod codex;
pub mod compatibility;
pub mod history;
pub mod kernels;
pub mod manifest;
mod parts;
pub mod quota;
pub mod scope;
mod steps;

pub use scope::{AccessLevel, SessionScope, StepAccess};
use std::path::{Path, PathBuf};

/// 旧会话换内核继续时，宿主附在首条消息末尾的旧对话的开头（externalKernelDesign §4.1）。
pub const historyTag: &str = "<conversation_history";

/// 内核按首条消息自动起的标题不含附带的旧对话。长标题会被内核截断，标签可能只剩开头几个字。
pub(crate) fn titleText(text: &str) -> &str {
    let cut = text.find(historyTag).or_else(|| {
        let at = text.rfind('<')?;
        historyTag.starts_with(text[at..].trim_end_matches(['…', '.', ' '])).then_some(at)
    });
    cut.map_or(text, |at| text[..at].trim_end())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceDirError {
    NotAbsolute,
    WindowsPosixPath,
    NotFound,
    NotDirectory,
}

/// 校验工作区路径为存在的绝对目录，并返回规范化路径。
pub fn validateCodingDirectory(path: &str) -> Result<PathBuf, WorkspaceDirError> {
    let cleaned = coda_core::path::normalizeDirectoryInput(path);
    if coda_core::path::isWindowsPosixPath(&cleaned) {
        return Err(WorkspaceDirError::WindowsPosixPath);
    }
    let raw = Path::new(&cleaned);
    if !raw.is_absolute() {
        return Err(WorkspaceDirError::NotAbsolute);
    }
    let dir = coda_core::path::canonicalizePath(raw).map_err(|_| WorkspaceDirError::NotFound)?;
    if !dir.is_dir() {
        return Err(WorkspaceDirError::NotDirectory);
    }
    Ok(dir)
}
