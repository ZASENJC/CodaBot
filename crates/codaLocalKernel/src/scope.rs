//! 会话属于哪个产品界面。Harness 与 Science 共用同一个内核中枢、设置与登录状态，注入的工具包、权限预设和事件流按会话分开。

use crate::acp::AcpError;
use uuid::Uuid;

/// 会话所属的产品。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KernelSurface {
    #[default]
    Harness,
    Science,
}

/// 新建或打开会话时由宿主给出，页面请求不能设置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionScope {
    pub surface: KernelSurface,
    /// Science 研讨会话的固定标识，论文工具包据此找到进行中的回合。Harness 会话为空。
    pub owner: Option<Uuid>,
    /// Science 会话是否由主人开启了完全访问。Harness 会话沿用各内核自己的设置，不看这一项。
    pub full: bool,
}

impl SessionScope {
    pub fn science(owner: Uuid, full: bool) -> Self {
        Self {
            surface: KernelSurface::Science,
            owner: Some(owner),
            full,
        }
    }

    /// 同一个内核会话只能归同一个产品界面，Science 里还要是同一个研讨会话。
    pub(crate) fn sameSession(self, other: Self) -> bool {
        (self.surface, self.owner) == (other.surface, other.owner)
    }

    pub fn isScience(self) -> bool {
        self.surface == KernelSurface::Science
    }

    /// 由宿主定死的权限；Harness 会话平时为空，由各内核按主人记住的选择处理。
    pub(crate) fn fixed(self, letter: bool) -> Option<Confirm> {
        match (letter, self.surface, self.full) {
            (true, ..) => Some(Confirm::Letter),
            (_, KernelSurface::Harness, _) => None,
            (_, KernelSurface::Science, false) => Some(Confirm::Ask),
            (_, KernelSurface::Science, true) => Some(Confirm::Full),
        }
    }

    /// 主人要在会话里调整权限；由宿主定死时拒绝并说明原因。
    pub(crate) fn requireOwnerChoice(self, letter: bool) -> Result<(), AcpError> {
        let reason = match self.fixed(letter) {
            None => return Ok(()),
            Some(Confirm::Letter) => "正在处理远端来信，结束后才能调整权限",
            Some(_) => "这个会话的权限在 Science 里调整",
        };
        Err(AcpError::conflict("ACP_PERMISSION_FIXED", reason))
    }
}

pub(crate) fn letterBusy() -> AcpError {
    AcpError::conflict("ACP_TURN_RUNNING", "会话正在接收远端来信，请稍后再发送")
}

/// 宿主定死的会话权限。没有生效就不能开始回合。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Confirm {
    /// 改文件和跑命令先问，Codex 认定只是读取的命令除外（Science 默认）。
    Ask,
    /// 处理远端来信：能多严就多严。
    Letter,
    /// 主人在 Science 里开了完全访问。
    Full,
}

/// 处理远端来信期间权限固定为逐项确认。来信引出的活动都停下后，由最后一封来信恢复原来的取值。
#[derive(Clone)]
pub(crate) struct AskHold {
    pub previous: String,
    pub letter: Uuid,
    /// 来信的回合还没开始：这时主人发的消息要先等等，否则来信会被挤掉。
    pub arriving: bool,
}

impl AskHold {
    /// 收下一封来信。前一封还没恢复权限时接过来，原来的取值不变。
    pub fn next(earlier: Option<&Self>, current: &str) -> Self {
        Self {
            previous: earlier.map_or(current, |hold| &hold.previous).to_owned(),
            letter: Uuid::new_v4(),
            arriving: true,
        }
    }

    /// 来信的回合还没开始，或还在跑：这时主人不能改权限。
    pub fn engaged(held: Option<&Self>, working: bool) -> bool {
        held.is_some_and(|hold| hold.arriving || working)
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
