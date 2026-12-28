//! 会话记录 → 一问一答：最后一段正文算结论，之前的正文和工具算过程。
//! 本机内核与远端终端的记录格式不同，差别到这里为止。
use super::book::Reply;
use crate::routes::{harnessAcp, harnessRelay, harnessRemote::toolLabel};
use coda_harness::remote::convApi::{ConvBody, ConvEntry};
use coda_local_kernel::acp::{api::*, mapper::acpToolLane};
use serde_json::Value;
use std::collections::HashMap;

/// 一问一答。
#[derive(Clone, Debug, Default)]
pub(super) struct Round {
    /// 位置，往前翻用：本机是第几轮，远端是提问在记录文件里的偏移。
    pub at: u64,
    pub question: String,
    pub answer: String,
    /// 改动的文件。
    pub files: Vec<String>,
    /// 过程：中间的正文和调用过的工具，按先后。
    pub trail: Vec<String>,
    pub interrupted: bool,
    /// 斜杠命令。只改设置、没有回答的不算一轮。
    command: bool,
    /// 正文之后又用了工具：再来的正文是新的一段。
    broken: bool,
}

impl Round {
    fn say(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        if std::mem::take(&mut self.broken) && !self.answer.is_empty() {
            self.trail.push(std::mem::take(&mut self.answer));
        }
        if !self.answer.is_empty() {
            self.answer.push_str("\n\n");
        }
        self.answer.push_str(text);
    }

    fn work(&mut self, label: String) {
        self.broken = true;
        self.trail.push(label);
    }

    fn changed(&mut self, files: Vec<String>) {
        for file in files {
            if !self.files.contains(&file) {
                self.files.push(file);
            }
        }
    }

    fn idle(&self) -> bool {
        self.command && self.answer.is_empty() && self.trail.is_empty()
    }
}

/// 参数里写明的被改文件；`apply_patch` 写在补丁正文里。
fn edited(args: &Value) -> Vec<String> {
    const names: [&str; 5] = ["file_path", "notebook_path", "Path", "TargetFile", "path"];
    const heads: [&str; 3] = ["*** Update File: ", "*** Add File: ", "*** Delete File: "];
    if let Some(path) = names.iter().find_map(|name| args[*name].as_str()) {
        return vec![path.to_owned()];
    }
    let patch = args.as_str().or(args["input"].as_str()).or(args["patch"].as_str()).unwrap_or_default();
    let files = patch.lines().filter_map(|line| heads.iter().find_map(|head| line.strip_prefix(head)));
    files.map(|path| path.trim().to_owned()).collect()
}

/// 一次调用改成了哪些文件。
fn changedBy(tool: &AcpToolCall) -> Vec<String> {
    if tool.lane.as_deref() != Some("edit") || tool.status != "completed" {
        return Vec::new();
    }
    if tool.diffs.is_empty() {
        return tool.locations.clone();
    }
    tool.diffs.iter().map(|diff| diff.path.clone()).collect()
}

fn asked(message: &AcpMessage) -> bool {
    message.role == "user"
}

/// 内核的一条消息记进这一轮。
fn absorb(round: &mut Round, message: &AcpMessage) {
    if message.parts.is_empty() {
        round.say(&message.text);
    }
    for part in &message.parts {
        match part {
            AcpMessagePart::Text { text } | AcpMessagePart::Plan { text, .. } => round.say(text),
            AcpMessagePart::Tool { tool } => {
                round.work(toolLabel(&tool.name, &tool.title, &tool.args));
                round.changed(changedBy(tool));
            }
            _ => {}
        }
    }
}

/// 本机内核的会话记录。
pub(super) fn ofKernel(messages: &[AcpMessage]) -> Vec<Round> {
    let mut rounds: Vec<Round> = Vec::new();
    for message in messages {
        if asked(message) {
            let question = harnessAcp::strip(&message.text).to_owned();
            rounds.push(Round { at: rounds.len() as u64, question, ..Default::default() });
        } else if let Some(round) = rounds.last_mut() {
            absorb(round, message);
        }
    }
    rounds
}

/// 本机会话里由一条消息引起的一轮，`mark` 是消息开头写的编号，同号的取最后一条。`whole` 时途中有人补充也算同一轮，否则只到下一次提问。
pub(super) fn ofRun(messages: &[AcpMessage], mark: &str, whole: bool) -> Round {
    let mut round = Round::default();
    let sent = messages.iter().rposition(|message| asked(message) && message.text.contains(mark));
    let after = sent.map_or(&[][..], |at| &messages[at + 1..]);
    for message in after.iter().take_while(|message| whole || !asked(message)) {
        // 补充可能正好落在一段话中间，跳过它，前后两截都留下。
        if !asked(message) {
            absorb(&mut round, message);
        }
    }
    round
}

/// 远端终端的会话记录。`first` 是开头那几条所属的一轮；没有时丢掉第一次提问之前的内容。
fn fold(entries: &[ConvEntry], first: Option<Round>) -> Vec<Round> {
    let mut rounds: Vec<Round> = first.into_iter().collect();
    // 有了结果才知道文件改成没有。
    let mut edits: HashMap<&str, Vec<String>> = HashMap::new();
    for entry in harnessRelay::kept(entries) {
        let asked = match &entry.body {
            ConvBody::User { text, queued: false, .. } => Some((text.clone(), false)),
            ConvBody::Command { name, args } => Some((format!("{name} {args}").trim().to_owned(), true)),
            _ => None,
        };
        if let Some((question, command)) = asked {
            rounds.push(Round { at: entry.offset, question, command, ..Default::default() });
            continue;
        }
        let Some(round) = rounds.last_mut() else { continue };
        match &entry.body {
            ConvBody::User { text, .. } => round.work(format!("主人补充：{text}")),
            ConvBody::Text { text, .. } => round.say(text),
            ConvBody::ToolUse { toolUseId, name, input, .. } => {
                round.work(toolLabel(name, name, input));
                if acpToolLane("", name, input, false) == "edit" {
                    edits.insert(toolUseId, edited(input));
                }
            }
            ConvBody::ToolResult { toolUseId, isError: false, .. } => {
                round.changed(edits.remove(toolUseId.as_str()).unwrap_or_default());
            }
            ConvBody::TaskNotification { summary, .. } => round.work(summary.clone()),
            ConvBody::AgentMessage { arrival, .. } if arrival != "queued" => round.broken = true,
            ConvBody::Interrupted {} => round.interrupted = true,
            _ => {}
        }
    }
    rounds.retain(|round| !round.idle());
    rounds
}

pub(super) fn ofTerminal(entries: &[ConvEntry]) -> Vec<Round> {
    fold(entries, None)
}

/// 一条消息之后的记录里，这一轮的内容；`mark` 是消息开头写的编号。之后主人自己的提问不算。
pub(super) fn answerAfter(entries: &[ConvEntry], mark: &str) -> Round {
    // 主人在送出的一刻收回终端，或记录太长改从末尾读时，前面会有更早的内容，同一个工作流以前派的活开头也一样。
    let sent = entries.iter().rposition(|entry| matches!(&entry.body, ConvBody::User { text, .. } if text.contains(mark)));
    let entries = &entries[sent.map_or(0, |at| at + 1)..];
    let end = entries.iter().position(|entry| matches!(entry.body, ConvBody::TurnEnd { .. }));
    let entries = &entries[..end.unwrap_or(entries.len())];
    fold(entries, Some(Round::default())).into_iter().next().unwrap_or_default()
}

impl Round {
    /// 交回给发起方的结论。
    pub fn reply(self, stopped: bool, tainted: bool) -> Reply {
        let error = stopped.then(|| "这一轮中途被停止了".to_owned());
        Reply { text: self.answer, files: self.files, error, tainted, ..Default::default() }
    }
}
