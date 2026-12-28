//! 会话属于哪个产品界面，以及宿主替它定死或临时降低的权限。
//! Harness 与 Science 共用同一个内核中枢、设置与登录状态，注入的工具包、权限预设和事件流按会话分开。

use crate::acp::AcpError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 会话的权限档位，由低到高。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccessLevel {
    /// 逐项确认：改文件要主人同意，或被只读沙箱拦下。
    Ask,
    /// 在工作区里改文件、跑命令不逐次询问，越界才问或直接拦下。
    Auto,
    /// 完全访问。
    Full,
}

/// 会话所属的产品。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KernelSurface {
    #[default]
    Harness,
    Science,
}

/// 工作流代开的子会话能做什么。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepAccess {
    /// 只能读：越权的申请直接拒绝，不问主人。
    ReadOnly,
    /// 按主人的权限档位改文件、跑命令。
    Write,
}

/// 新建或打开会话时由宿主给出，页面请求不能设置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionScope {
    pub surface: KernelSurface,
    /// Science 研讨会话的固定标识，论文工具包据此找到进行中的回合。Harness 会话为空。
    pub owner: Option<Uuid>,
    /// Science 会话是否由主人开启了完全访问。Harness 会话沿用各内核自己的设置，不看这一项。
    pub full: bool,
    /// 工作流代开的子会话能做什么，其他会话为空。
    pub step: Option<StepAccess>,
}

impl SessionScope {
    pub fn science(owner: Uuid, full: bool) -> Self {
        Self {
            surface: KernelSurface::Science,
            owner: Some(owner),
            full,
            step: None,
        }
    }

    pub fn step(access: StepAccess) -> Self {
        Self { step: Some(access), ..Self::default() }
    }

    /// 同一个内核会话只能归同一个产品界面，Science 里还要是同一个研讨会话。
    pub(crate) fn sameSession(self, other: Self) -> bool {
        (self.surface, self.owner) == (other.surface, other.owner)
    }

    pub fn isScience(self) -> bool {
        self.surface == KernelSurface::Science
    }

    /// 工作流设为只读的子会话。
    pub(crate) fn readOnly(self) -> bool {
        self.step == Some(StepAccess::ReadOnly)
    }

    /// 打开会话时按名单补回子会话的标记：页面、手机和来信都只知道默认归属。
    pub(crate) fn restored(self, step: Option<StepAccess>) -> Result<Self, AcpError> {
        if step.is_some() && self.isScience() {
            return Err(elsewhere());
        }
        Ok(Self { step: step.or(self.step), ..self })
    }

    /// 由宿主定死的权限；Harness 会话平时为空，由各内核按主人记住的选择处理。
    pub(crate) fn fixed(self, held: Option<&AskHold>) -> Option<Confirm> {
        // 换成逐项确认反而是放宽，所以先于临时锁定判断。
        if self.readOnly() {
            return Some(Confirm::ReadOnly);
        }
        match (held, self.surface, self.full) {
            (Some(hold), ..) => Some(hold.confirm),
            (_, KernelSurface::Harness, _) => None,
            (_, KernelSurface::Science, false) => Some(Confirm::Ask),
            (_, KernelSurface::Science, true) => Some(Confirm::Full),
        }
    }

    /// 主人要在会话里调整权限；由宿主定死时拒绝并说明原因。`held` 只给还没处理完的那次锁定。
    pub(crate) fn requireOwnerChoice(self, held: Option<&AskHold>) -> Result<(), AcpError> {
        let reason = match self.fixed(held) {
            None => return Ok(()),
            Some(Confirm::Letter) => "正在处理远端来信，结束后才能调整权限",
            Some(Confirm::Peer(_)) => "正在处理其他会话发来的消息，结束后才能调整权限",
            Some(Confirm::ReadOnly) => "这个会话由工作流设为只读",
            Some(_) => "这个会话的权限在 Science 里调整",
        };
        Err(AcpError::conflict("ACP_PERMISSION_FIXED", reason))
    }
}

/// 会话归另一个产品界面，这边不能打开。
pub(crate) fn elsewhere() -> AcpError {
    AcpError::conflict("ACP_SESSION_INVALID", "这个会话正在另一个产品里使用，请新建会话")
}

/// 宿主定死的会话权限。没有生效就不能开始回合。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Confirm {
    /// 改文件和跑命令先问，Codex 认定只是读取的命令除外（Science 默认）。
    Ask,
    /// 处理远端来信：能多严就多严。
    Letter,
    /// 处理其他会话发来的消息：不高于发起方的这一档。
    Peer(AccessLevel),
    /// 工作流的只读步骤：越权的申请直接拒绝。
    ReadOnly,
    /// 主人在 Science 里开了完全访问。
    Full,
}

/// 处理远端来信或其他会话的消息期间，权限锁在 `confirm`。引出的活动都停下后，由最后一封恢复原来的取值。
#[derive(Clone)]
pub(crate) struct AskHold {
    pub previous: String,
    /// `Letter` 或 `Peer`。
    pub confirm: Confirm,
    pub letter: Uuid,
    /// 来信的回合还没开始：这时主人发的消息要先等等，否则来信会被挤掉。
    pub arriving: bool,
}

impl AskHold {
    /// 收下一封。前一封还没恢复权限时接过来：原来的取值不变，档位取两封里较严的。
    pub fn next(earlier: Option<&Self>, current: &str, confirm: Confirm) -> Self {
        let confirm = match (earlier.map(|hold| hold.confirm), confirm) {
            (Some(Confirm::Letter), _) => Confirm::Letter,
            (Some(Confirm::Peer(before)), Confirm::Peer(level)) => Confirm::Peer(before.min(level)),
            _ => confirm,
        };
        Self {
            previous: earlier.map_or(current, |hold| &hold.previous).to_owned(),
            confirm,
            letter: Uuid::new_v4(),
            arriving: true,
        }
    }

    /// 来信的回合还没开始，或还在跑时返回这次锁定：这时主人不能改权限。
    pub fn engaged(held: Option<&Self>, working: bool) -> Option<&Self> {
        held.filter(|hold| hold.arriving || working)
    }

    /// 来信的回合还没开始，主人这时发的消息先等等。
    pub fn busy(&self) -> AcpError {
        let reason = match self.confirm {
            Confirm::Letter => "会话正在接收远端来信，请稍后再发送",
            _ => "会话正在接收其他会话的消息，请稍后再发送",
        };
        AcpError::conflict("ACP_TURN_RUNNING", reason)
    }

    /// 这封来信处理完了，返回能不能由它恢复权限。之后又来了一封信时不能：由后一封恢复，这封的护栏也留到那时。
    pub fn settle(&mut self, letter: Uuid) -> bool {
        let own = self.letter == letter;
        self.arriving &= !own;
        own
    }
}

/// 注入 Science 会话的 MCP 服务名。它们的每次调用都由 Coda 审查，内核不必再问一遍。
pub const scienceServers: &[&str] = &["coda-science", "coda-memory", "coda-browser"];

/// `agy` 逐项确认的会话模式。
pub const agyAskMode: &str = "default";
