//! 工具包注入（设计 harnessRemoteToolkitDesign §6、workWorkspaceToolkitDesign §6、harnessSessionToolkitDesign、harnessAcpDesign `A-D11`）：`AcpHub` 在
//! `session/new` / `session/load` / `session/resume` 的 `mcpServers` 里注入 stdio MCP 条目（Coda 自身可执行文件的 stdio 桥，
//! 凭本会话授权令牌连回本机 `/mcp`）。Harness 会话按各自开关注入远程工具包 `coda-remote`、协作空间工具包
//! `coda-workspace`、受控浏览器工具包 `coda-browser`、工程记忆 `coda-memory` 与会话工具包 `coda-sessions`；Science 会话注入
//! 论文工具包 `coda-science`、浏览器与本论文工作区的记忆，不注入其余几个。
//! 实现由 `crates/codaRuntime` 提供，本 crate 不反向依赖它。
//! `mcpServers` 是 ACP v1 公开字段：不改 `agy` 启动参数、不读其凭据，`C-1`～`C-6` 不受影响。

use super::api::AcpSettings;
use super::vendor::{BoxFuture, SessionFeatures};
use crate::scope::{KernelSurface, SessionScope};
use serde_json::Value;
use std::sync::{Arc, Weak};
use uuid::Uuid;

/// 浏览器工具包会话活动通知：`grantId`（对应会话的 `toolkitGrant`）+ 当前活跃的受控浏览器会话 ID（关闭时为 `None`）。
/// 即便 `agy` 把 `coda-browser` 委派给 Flash 子代理执行，父 ACP 会话也能借此立即联动内嵌画面与右侧边栏浏览器标签页。
pub type BrowserActivitySink = Arc<dyn Fn(&str, Option<String>) + Send + Sync>;

/// 一次已签发的注入：`grantId` 用于之后吊销与查询污点（一个会话一个），`entries` 原样放进 `mcpServers`
/// （含令牌，只经 agy 子进程环境变量传递，不落盘、不广播）。
pub struct InjectedServer {
    pub grantId: String,
    pub entries: Vec<Value>,
}

/// 本次注入哪些工具包：会话所属的产品，加上内核设置里的开关（只作用于 Harness 会话）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InjectOptions {
    pub surface: KernelSurface,
    /// Science 研讨会话的固定标识。
    pub owner: Option<Uuid>,
    pub remoteToolkit: bool,
    pub workspaceToolkit: bool,
    pub browserToolkit: bool,
    /// 随内核模型通道选择的静态委派指引，只给本次注入的浏览器工具。
    pub browserDelegation: Option<&'static str>,
    pub memoryToolkit: bool,
    pub sessionToolkit: bool,
    /// 内核能接受的工具说明总量（字节），空为不限制。
    pub toolBytes: Option<u32>,
    /// 会话已经读过不可信内容。重新载入或分叉后换了授权也要沿用。
    pub tainted: bool,
}

impl InjectOptions {
    pub(crate) fn new(settings: &AcpSettings, sessions: SessionFeatures, scope: SessionScope, tainted: bool) -> Self {
        // 工作流的只读步骤什么工具包都不带。
        let harness = !scope.isScience() && !scope.readOnly();
        Self {
            surface: scope.surface,
            owner: scope.owner,
            remoteToolkit: harness && settings.remoteToolkit,
            workspaceToolkit: harness && settings.workspaceToolkit,
            // 论文工具包自带浏览器与工作区记忆。再加一份会重名，`dsh` 因此拒绝建会话。
            browserToolkit: harness && settings.browserToolkit,
            browserDelegation: None,
            memoryToolkit: harness && settings.memoryToolkit,
            // 子会话由主会话指挥，自己不再指挥别人。
            sessionToolkit: harness && scope.step.is_none() && settings.sessionToolkit,
            toolBytes: sessions.toolBytes,
            tainted,
        }
    }

    /// 全部关闭：Harness 会话不必签发。Science 会话始终带论文工具包。
    pub(crate) fn isEmpty(&self) -> bool {
        self.surface == KernelSurface::Harness
            && !(self.remoteToolkit
                || self.workspaceToolkit
                || self.browserToolkit
                || self.memoryToolkit
                || self.sessionToolkit)
    }
}

/// 处理远端来信期间，宿主对这个会话的工具包调用的约束（harnessRemoteLinkDesign §9.2）。
pub trait LetterGuard: Send + Sync {
    /// 来信所在的主机，远程工具只能作用于它。
    fn host(&self) -> &str;
    /// 这些文字里疑似来自本机的内容，返回来源标签。
    fn localHits(&self, texts: &[&str]) -> Vec<String>;
    /// 问主人能不能把疑似含本机内容的调用发往 `target`，卡片上附完整参数。
    fn confirm<'a>(&'a self, target: &'a str, hits: &'a [String], arguments: Value) -> BoxFuture<'a, bool>;
}

pub trait McpInjector: Send + Sync {
    /// 建会话或载入会话前为该会话签发授权；远程功能不可用时返回 `None`（照常传空 `mcpServers`）。
    /// `cwd` 是会话目录，也是该授权的本机路径范围。
    fn issue(&self, cwd: &str, options: InjectOptions) -> Option<InjectedServer>;
    /// 会话关闭、建会话失败、重新载入或 agy 断开时吊销：取消在途调用、撤下待批卡片、交还接管。
    fn revoke(&self, grantId: &str);
    /// 该授权下是否调用过读取远端不可信内容的工具（之后该会话的 agy 授权卡标出提示并去掉「总是允许」）。
    fn tainted(&self, grantId: &str) -> bool;
    /// 会话收到了远端来信：授权从此按读过不可信内容处理，工具包的调用在护栏失效前都要过它。
    fn guardLetter(&self, _grantId: &str, _guard: Weak<dyn LetterGuard>) {}
    /// 会话收下了读过不可信内容的会话发来的消息：授权从此按读过不可信内容处理。
    fn taint(&self, _grantId: &str) {}
    /// 远程工具包在这个会话里的租约键，联调接管按它认。
    fn remoteLease(&self, _grantId: &str) -> Option<String> { None }
    /// 只有实际签发本轮 Bot 工具的宿主可以确认这一身份。Harness 及用户同名服务保持独立。
    fn hasBotGrant(&self, _grantId: &str) -> bool { false }
    /// 注册受控浏览器会话活动回调（由 `AcpHub::setMcpInjector` 调用），缺省忽略。
    fn setBrowserSink(&self, _sink: BrowserActivitySink) {}
}
