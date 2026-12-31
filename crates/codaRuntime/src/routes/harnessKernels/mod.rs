//! 本机内核管理路由（`/api/harness/kernels*`，Harness 与 Science 共用）：安装、更新、`dsh` 来源切换与插件管理。
//! 设计见 `docs/harnessKernelManagerDesign.md`。
//!
//! 仅限本机桌面窗口（`relayLocalOnly` + `pairedLocalOnly` + `guard::strictLocal`）。页面只能传内核、动作与插件名；
//! 程序、参数与下载地址全部由后端决定。每次安装、更新都由主人点击确认后发起，没有自动更新。

mod jobs;
mod registry;
mod releases;
pub(super) mod policy;
pub(in crate::routes) use registry::{Registry, requireHarness, validKey};
pub(super) use jobs::{Manager, critical};

use super::{
    Caller, Control, Fail, Out, guard,
    harnessAcp::{acpFail, jsonBody},
};
use crate::turn::TurnError;
use axum::{
    body::Body,
    http::{Method, request::Parts},
};
use coda_local_kernel::acp::{AcpError, AcpVendorId, KernelHub};
use serde::Deserialize;
use serde_json::json;

const maxBodyBytes: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    List,
    Candidates,
    Register,
    Install,
    Cancel,
    Select,
    Remove,
    Restart,
    Plugins,
    PluginAction,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let path = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
        let rest = path.strip_prefix("/api/harness/kernels")?;
        Some(match (method.as_str(), rest) {
            ("GET", "") => Self::List,
            ("GET", "/registry") => Self::Candidates,
            ("POST", "/registry") => Self::Register,
            ("POST", "/install") => Self::Install,
            ("POST", "/cancel") => Self::Cancel,
            ("POST", "/select") => Self::Select,
            ("POST", "/remove") => Self::Remove,
            ("POST", "/restart") => Self::Restart,
            ("GET", "/plugins") => Self::Plugins,
            ("POST", "/plugins") => Self::PluginAction,
            _ => return None,
        })
    }
}

/// 安装目标。`official` 为官方安装器全新安装，`update` 按现有来源更新；后两项只用于 `dsh`：
/// `managed` 装到 Coda 目录，`existing` 把用户原有的换成受支持版本。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Target {
    Official,
    Update,
    Managed,
    Existing,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KernelRequest {
    kernel: AcpVendorId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectRequest {
    /// Coda 自装的版本；缺省为使用原有的。
    #[serde(default)]
    version: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoveRequest {
    version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum PluginVerb {
    Import,
    Update,
    Remove,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PluginRequest {
    pub action: PluginVerb,
    pub name: String,
    /// 导入来源 profile，只用于 `import`。
    #[serde(default)]
    pub profile: Option<String>,
    /// 主人已单独确认放行的安装脚本；只接受上一次任务报告被拦下的包名。
    #[serde(default)]
    pub allowBuilds: Vec<String>,
}

fn hub(control: &Control, vendor: AcpVendorId) -> KernelHub {
    control
        .kernels
        .hub(vendor, &control.data, control.model.as_ref(), &control.toolkits)
        .clone()
}

fn ok() -> Result<Out, Fail> {
    Ok(Out::Data(json!({ "ok": true })))
}

pub(super) async fn handle(
    op: Op,
    control: &std::sync::Arc<Control>,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "请在电脑本机上管理内核")?;
    let manager = &control.kernelManager;
    let root = jobs::managedRoot(&control.data);
    match op {
        Op::List => {
            let query = parts.uri.query().unwrap_or("");
            // `check=1` 用缓存，`check=force` 重新查；不带时不联网。
            let check = query.split('&').find_map(|pair| pair.strip_prefix("check="));
            if !matches!(check, None | Some("1" | "auto" | "force" | "local")) {
                return Err(acpFail(AcpError::bad("KERNEL_CHECK_INVALID", "未知的版本检查方式")));
            }
            let hubs = AcpVendorId::BUILTINS.into_iter()
                .filter(|id| !matches!(*id, AcpVendorId::Claude | AcpVendorId::Grok) || requireHarness(control).is_ok())
                .map(|vendor| hub(control, vendor))
                .collect::<Vec<_>>();
            Ok(Out::Data(manager.list(control, &hubs, &root, check).await))
        }
        Op::Candidates => {
            let official = parts.uri.query() == Some("source=official");
            registry::candidates(control, official).await.map(Out::Data).map_err(acpFail)
        }
        Op::Register => {
            let change = jsonBody(parts, body, maxBodyBytes).await?;
            manager.changeRegistry(control.clone(), change).await.map(Out::Data).map_err(acpFail)
        }
        Op::Install => {
            let req: coda_contracts::ClientKernelInstall = jsonBody(parts, body, maxBodyBytes).await?;
            let vendor = AcpVendorId::parseHarness(&req.kernel)
                .ok_or_else(|| acpFail(AcpError::bad("ACP_VENDOR_INVALID", "未知内核")))?;
            if matches!(vendor, AcpVendorId::Claude | AcpVendorId::Grok) {
                requireHarness(control).map_err(acpFail)?;
            }
            let target = serde_json::from_value(json!(req.target))
                .map_err(|_| acpFail(AcpError::bad("KERNEL_TARGET_INVALID", "未知的安装方式")))?;
            manager
                .install(hub(control, vendor), root, vendor, target, req.mirror, req.revision)
                .await
                .map_err(acpFail)?;
            ok()
        }
        Op::Cancel => {
            let req: KernelRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager.cancel(req.kernel).map_err(acpFail)?;
            ok()
        }
        Op::Select => {
            let req: SelectRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager
                .select(&hub(control, AcpVendorId::Dsh), &root, req.version.as_deref())
                .await
                .map_err(acpFail)?;
            ok()
        }
        Op::Remove => {
            let req: RemoveRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager.remove(&hub(control, AcpVendorId::Dsh), &root, &req.version).await.map_err(acpFail)?;
            ok()
        }
        Op::Restart => {
            let req: KernelRequest = jsonBody(parts, body, maxBodyBytes).await?;
            if matches!(req.kernel, AcpVendorId::Claude | AcpVendorId::Grok) {
                requireHarness(control).map_err(acpFail)?;
            }
            let hub = hub(control, req.kernel);
            hub.releaseIdle().await.map_err(acpFail)?;
            hub.reprobe().await;
            ok()
        }
        Op::Plugins => Ok(Out::Data(jobs::pluginList().await.map_err(|message| -> Fail {
            TurnError::bad(&message).into()
        })?)),
        Op::PluginAction => {
            let req: PluginRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager.plugin(hub(control, AcpVendorId::Dsh), root, req).await.map_err(acpFail)?;
            ok()
        }
    }
}
