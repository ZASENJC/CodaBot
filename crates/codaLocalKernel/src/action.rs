//! 内核操作：斜杠命令面板、菜单与列表按钮共用的一套参数与结果，与 `packages/contracts/src/harnessAcp.ts` 的
//! `KernelAction` 逐项对应。会话目录、连接与权限只从宿主会话取用，不在参数里。

use crate::acp::AcpError;
use crate::acp::api::{AcpGoal, AcpMessage};
use serde::{Deserialize, Serialize};

/// 操作用到的编号、名字与检索词的长度上限。
pub(crate) const nameLimit: usize = 512;
/// 目标与审查要求的长度上限。
pub(crate) const proseLimit: usize = 16_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum KernelAction {
    Review { target: ReviewTarget },
    Compact,
    /// 主人自己在工程里跑一条命令，输出进会话。
    Shell { command: String },
    /// 内核插件带来的斜杠命令，原样执行。
    Command { line: String },
    Plan { active: bool },
    Goal,
    ClearGoal,
    SetGoal { objective: String, #[serde(default)] budget: Option<u64> },
    ChangeGoal { status: GoalStatus },
    Turns,
    Revert { before: String, latest: String },
    /// 从某个已完成的回合分出新会话。
    Branch { at: String },
    Rename { name: String },
    Threads { list: ThreadList, #[serde(default)] query: Option<String>, #[serde(default)] cursor: Option<String> },
    Archive,
    Restore { threadId: String },
    Remove { threadId: String },
    /// 子代理自己的会话记录。
    AgentMessages { id: String },
    Jobs { #[serde(default)] cursor: Option<String> },
    JobOutput { id: String },
    StopJob { id: String },
    Skills,
    SetSkill { id: String, enabled: bool },
    Plugins,
    InstallPlugin { id: String },
    RemovePlugin { id: String },
    AddMarketplace { source: String },
    RemoveMarketplace { name: String },
    UpdateMarketplace { name: String },
    Hooks,
    SetHook { id: String, #[serde(default)] trusted: Option<bool>, #[serde(default)] enabled: Option<bool> },
    Mcp { #[serde(default)] cursor: Option<String> },
    ReloadMcp,
    McpLogin { name: String },
    /// 放行一条被自动审核拦下的操作；`id` 是那条提示的编号。
    Overrule { id: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ReviewTarget {
    UncommittedChanges,
    BaseBranch { branch: String },
    Commit { sha: String },
    Custom { instructions: String },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ThreadList {
    History,
    Archived,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum GoalStatus {
    Paused,
    Active,
    Complete,
}

impl KernelAction {
    /// 会让内核开始执行的操作：发送消息前的检查对它们同样适用。
    pub fn startsWork(&self) -> bool {
        matches!(
            self,
            Self::Review { .. }
                | Self::Shell { .. }
                | Self::Command { .. }
                | Self::SetGoal { .. }
                | Self::ChangeGoal { status: GoalStatus::Active }
                | Self::Overrule { .. }
        )
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KernelButton {
    pub label: String,
    pub action: KernelAction,
    /// 执行前要主人确认的一句话。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub danger: bool,
}

impl KernelButton {
    pub fn new(label: &str, action: KernelAction) -> Self {
        Self { label: label.to_owned(), action, confirm: None, danger: false }
    }

    pub fn asking(mut self, confirm: impl Into<String>) -> Self {
        self.confirm = Some(confirm.into());
        self
    }

    pub fn dangerous(mut self) -> Self {
        self.danger = true;
        self
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KernelTone {
    Active,
    Danger,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KernelItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// 最近更新时间（毫秒）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    /// 状态短语。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tone: Option<KernelTone>,
    /// 可以打开的会话（历史列表）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<KernelButton>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KernelActionResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<KernelItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nextCursor: Option<String>,
    /// 执行结果的一句话，前端直接显示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<AcpGoal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
    /// 新分出的会话。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessionId: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub messages: Option<Vec<AcpMessage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// 要在浏览器里打开的登录页。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authUrl: Option<String>,
}

impl KernelItem {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), ..Self::default() }
    }
}

impl KernelActionResult {
    pub fn items(items: Vec<KernelItem>) -> Self {
        Self { items: Some(items), ..Self::default() }
    }

    pub fn note(text: impl Into<String>) -> Self {
        Self { note: Some(text.into()), ..Self::default() }
    }
}

/// 去掉首尾空白并检查长度；空的、过长的和带 NUL 的一律拒绝。
pub(crate) fn actionText<'a>(value: &'a str, limit: usize, message: &str) -> Result<&'a str, AcpError> {
    let value = value.trim();
    if value.is_empty() || value.len() > limit || value.contains('\0') {
        return Err(AcpError::bad("KERNEL_ACTION_INVALID", message));
    }
    Ok(value)
}
