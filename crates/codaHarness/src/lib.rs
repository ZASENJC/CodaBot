//! Coda Harness 专属后端定义与逻辑：Harness 模块包规格、路由判定辅助与远程 VPS 中枢（`remote`）。
//! 本机外部内核在 `coda-local-kernel`，这里只用它解析远端内核的额度。
#![allow(non_snake_case, non_upper_case_globals)]

pub mod remote;

use coda_core::update::ModuleSpec;

/// Coda Harness 前端模块包规格（与 `@coda/contracts/desktop` 的 `harnessHostVersion` 同步）。
pub const harnessSpec: ModuleSpec<'static> = ModuleSpec {
    kind: "harness",
    expectedHostVersion: 10,
    jsName: "harness.js",
    cssName: "harness.css",
};

/// 判定请求路径是否属于 Coda Harness 专属模块包路由。
pub fn isHarnessRoutePath(path: &str) -> bool {
    let normalized = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
    normalized == "/api/harness" || normalized.starts_with("/api/harness/")
}
