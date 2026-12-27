//! 手机本机（Android）不提供终端：保留与桌面同名的入口，供共用代码编译。
//! `descriptor()` 在这些平台返回 `None`，`bash` 工具不会登记，下面的入口只在异常调用时返回明确错误。
#![allow(non_snake_case)]

use super::ShellRequest;
use serde_json::Value;
use std::io;

const unsupportedText: &str = "手机本机不提供终端";

pub fn runShell(
    _request: ShellRequest<'_>,
    _cancelled: impl Fn() -> bool,
    _onUpdate: Option<&mut dyn FnMut(Value)>,
) -> io::Result<Value> {
    Err(io::Error::new(io::ErrorKind::Unsupported, unsupportedText))
}
