//! 把 `dsh` 的内容换成页面看的样子，实时会话与读日志得到的历史共用：它的 ACP 与日志里工具调用只有名字和参数，
//! 标题、类型、涉及的文件和改动按参数补上；命令结果、被叫醒的缘由与失败原因换成主人看得懂的话。

use super::api::{AcpDiffBlock, AcpLocation, AcpMessagePart, AcpNotice, AcpNoticeKind, AcpTask, AcpToolCall, AcpUsage};
use super::mapper::acpToolLane;
use crate::parts::{clip, goalAgain, headline};
use serde_json::Value;
use std::path::Path;
use uuid::Uuid;

/// 提交计划的工具：参数里就是整份计划，按计划展示，不算一次工具调用。
pub(super) const planTool: &str = "exit_plan_mode";

/// 分派子代理的工具。
pub(super) fn spawnsAgent(name: &str) -> bool {
    matches!(name, "subagent" | "subagent_fork")
}

/// `dsh` 按会话目录解析相对路径，这里换成绝对路径，页面才点得开。
pub(super) fn absolute(directory: &str, path: &str) -> String {
    if directory.is_empty() || Path::new(path).is_absolute() {
        path.to_owned()
    } else {
        Path::new(directory).join(path).to_string_lossy().into_owned()
    }
}

/// 补丁里每个文件的路径。
fn patchedFiles(input: &str) -> Vec<&str> {
    let heads = ["*** Update File: ", "*** Add File: ", "*** Delete File: "];
    input.lines().filter_map(|line| heads.iter().find_map(|head| line.strip_prefix(head))).map(str::trim).collect()
}

/// 只知道名字与参数的一次调用。
pub(super) fn call(name: &str, args: Value, directory: &str) -> AcpToolCall {
    let mut tool = AcpToolCall {
        toolCallId: String::new(),
        name: name.to_owned(),
        title: name.to_owned(),
        kind: String::new(),
        status: "in_progress".to_owned(),
        args,
        output: None,
        outputLength: None,
        diffs: Vec::new(),
        locations: Vec::new(),
        locationDetails: Vec::new(),
        media: Vec::new(),
        resourceLinks: Vec::new(),
        terminalIds: Vec::new(),
        lane: None,
        startedAt: None,
        endedAt: None,
    };
    describe(&mut tool, directory);
    tool
}

/// 按工具名与参数补全。结果里带了真正的改动时（`diffs` 已有）不再推算。
pub(super) fn describe(tool: &mut AcpToolCall, directory: &str) {
    let args = &tool.args;
    let word = |key: &str| args[key].as_str().map(str::trim).filter(|text| !text.is_empty());
    let mut files: Vec<String> = Vec::new();
    let mut line = None;
    let mut change = None;
    let (kind, title) = match tool.name.as_str() {
        "bash" => ("execute", word("command").map(str::to_owned)),
        "read" | "read_image" => {
            line = args["offset"].as_u64().filter(|line| *line > 0);
            files.extend(word("file_path").map(|path| absolute(directory, path)));
            ("read", None)
        }
        "write" => {
            files.extend(word("file_path").map(|path| absolute(directory, path)));
            change = args["content"].as_str().map(|text| (None, text));
            ("edit", None)
        }
        "edit" => {
            files.extend(word("file_path").map(|path| absolute(directory, path)));
            change = args["new_string"].as_str().map(|text| (args["old_string"].as_str(), text));
            ("edit", None)
        }
        "apply_patch" => {
            let input = args["input"].as_str().unwrap_or_default();
            files.extend(patchedFiles(input).into_iter().map(|path| absolute(directory, path)));
            ("edit", (files.len() > 1).then(|| format!("修改 {} 个文件", files.len())))
        }
        "glob" | "grep" => ("search", word("pattern").map(str::to_owned)),
        "web_search" => {
            let queries = args["queries"].as_array().into_iter().flatten();
            let queries: Vec<&str> = queries.filter_map(|query| query.as_str().or_else(|| query["query"].as_str())).collect();
            ("search", Some(queries.join("、")).filter(|text| !text.is_empty()))
        }
        "web_fetch" => ("fetch", word("url").map(str::to_owned)),
        "send_message" => ("other", word("message").map(headline)),
        "workflow" => {
            let meta = &args["meta"];
            ("other", meta["description"].as_str().or_else(|| meta["name"].as_str()).map(headline))
        }
        "read_mcp_resource" => ("read", word("uri").map(str::to_owned)),
        name => {
            let mcp = name.strip_prefix("mcp__").and_then(|rest| rest.split_once("__"));
            let title = match mcp {
                Some((server, tool)) => Some(format!("{server} · {tool}")),
                None => ["description", "objective", "job_id", "name", "skill"].into_iter().find_map(word).map(headline),
            };
            ("other", title)
        }
    };
    let title = title.or_else(|| files.first().cloned());
    if let Some(title) = title {
        tool.title = title;
    }
    tool.kind = kind.to_owned();
    if !files.is_empty() {
        tool.locationDetails = files.iter().map(|path| AcpLocation { path: path.clone(), line }).collect();
        tool.locations = files;
    }
    if tool.status == "failed" {
        // 没有改成：推算出来的改动不能留着。
        tool.diffs.clear();
    } else if tool.diffs.is_empty()
        && let (Some((oldText, newText)), Some(path)) = (change, tool.locations.first())
    {
        tool.diffs = vec![AcpDiffBlock {
            path: path.clone(),
            oldText: oldText.map(str::to_owned),
            newText: newText.to_owned(),
        }];
    }
    tool.lane = Some(acpToolLane(kind, &tool.name, &tool.args, !tool.diffs.is_empty()).to_owned());
}

pub(super) fn notice(id: String, kind: AcpNoticeKind, text: String, detail: Option<&str>) -> AcpNotice {
    AcpNotice { id, kind, text, detail: detail.map(clip), running: false, failed: false }
}

/// 内核自己接着做的缘由，实时上报与日志里的字段名相同。`name` 按编号取子代理的名字。
pub(super) fn wakeNotice(id: String, source: &Value, name: impl Fn(&str) -> Option<String>) -> Option<AcpNotice> {
    let agent = word(&source["agent"]).or_else(|| word(&source["senderSessionId"])).and_then(name);
    let agent = agent.map(|name| format!("「{name}」")).unwrap_or_default();
    let text = match source["kind"].as_str()? {
        "goal" => match source["round"].as_u64() {
            Some(round) => format!("目标第 {round} 轮"),
            None => goalAgain.to_owned(),
        },
        "tool-jobs" => "后台任务有了结果，接着处理".to_owned(),
        "subagent-settled" => format!("子代理{agent}交回了结果"),
        "agent-message" => format!("子代理{agent}发来消息"),
        _ => return None,
    };
    // 子代理的结果在它自己那一块里，目标的内容在面板里。
    let detail = word(&source["summary"]).filter(|_| source["kind"] == "tool-jobs");
    Some(notice(id, AcpNoticeKind::Resume, text, detail))
}

/// 子代理的称呼：名字，没有名字时用任务标题。
pub(super) fn agentLabel(tasks: &[AcpTask], id: &str) -> Option<String> {
    let task = tasks.iter().find(|task| task.id == id)?;
    task.name.clone().or_else(|| Some(task.title.clone())).filter(|name| !name.is_empty())
}

/// `dsh` 的 ACP 与日志把失败原因包在固定的前缀里。
pub(super) fn plainFailure(message: &str) -> String {
    let text = message.trim();
    let text = text.strip_prefix("Internal error: ").unwrap_or(text);
    let text = text.strip_prefix("turn failed: ").unwrap_or(text);
    if text.is_empty() { "dsh 没有说明原因".to_owned() } else { text.to_owned() }
}

/// Coda 有自己入口的内置命令：不列进命令菜单，结果由提示与面板交代。
pub(super) const ownCommands: [&str; 3] = ["compact", "goal", "plan"];

/// 内置命令的几句固定英文，换成主人看得懂的话。
pub(super) fn compactFailure(text: &str) -> String {
    let known = [
        ("No compactable history", "还没有可以压缩的内容"),
        ("Compaction is unavailable", "会话正忙，等它停下再压缩"),
        ("Compaction cancelled", "已取消"),
        ("The history selected for compaction changed", "压缩期间对话有变化"),
        ("Compaction could not produce", "没有得到可用的摘要，对话保持原样"),
        ("Compaction did not finish cleanly", "压缩中途出错，部分历史可能已经改变"),
        ("Compaction finished, but", "已经压缩，但会话没能保存"),
    ];
    known.iter().find(|(head, _)| text.starts_with(head)).map_or(text, |(_, plain)| plain).to_owned()
}

/// 斜线命令的结果；内置命令成功时由各自的提示与面板交代。
/// 主人选「继续规划」时写的意见。`dsh` 只把它放进工具结果交给模型，这里取出来显示。
pub(super) fn planFeedback(callId: &str, output: &str) -> Option<AcpMessagePart> {
    let said = output.split_once("keep planning; their feedback: ")?.1.trim();
    let short = headline(said);
    let detail = (short != said).then_some(said);
    Some(AcpMessagePart::Notice(notice(format!("feedback-{callId}"), AcpNoticeKind::Resume, format!("你的意见：{short}"), detail)))
}

pub(super) fn commandNotice(name: &str, result: &Result<Value, String>) -> Option<AcpNotice> {
    let (text, failed) = match result {
        Ok(found) => (word(&found["text"]).unwrap_or_default(), found["kind"] == "error"),
        Err(reason) => (reason.as_str(), true),
    };
    let own = ownCommands.contains(&name);
    if own && !failed && !text.starts_with("No compactable history") {
        return None;
    }
    let text = if own { compactFailure(text) } else { text.to_owned() };
    let short = headline(&text);
    let shown = if short.is_empty() { format!("/{name} 已执行") } else { format!("/{name}：{short}") };
    let detail = (short != text.trim()).then_some(text.as_str());
    Some(AcpNotice { failed, ..notice(format!("command-{}", Uuid::new_v4()), AcpNoticeKind::Command, shown, detail) })
}

/// 一次模型请求的用量；`dsh` 的输入用量不含缓存命中的部分。
pub(super) fn usage(usage: &Value) -> Option<AcpUsage> {
    usage.as_object()?;
    let count = |value: &Value| value.as_u64().unwrap_or(0);
    let mut spent = AcpUsage {
        inputTokens: count(&usage["inputTokens"]),
        outputTokens: count(&usage["outputTokens"]),
        cachedReadTokens: count(&usage["cacheReadTokens"]),
        cachedWriteTokens: count(&usage["cacheWriteTokens"]),
        thoughtTokens: count(&usage["reasoningTokens"]),
        totalTokens: 0,
    };
    spent.totalTokens = spent.inputTokens + spent.outputTokens + spent.cachedReadTokens + spent.cachedWriteTokens;
    Some(spent)
}

/// 授权理由。`dsh` 自己写的英文开头换成中文，后面是模型说的缘由。
pub(super) fn approvalReason(text: &str) -> String {
    match text.strip_prefix("escalate sandbox to ").and_then(|rest| rest.split_once(": ")) {
        Some((mode, why)) => format!("允许本次操作使用 {mode} 权限：{why}"),
        None => text.to_owned(),
    }
}

/// 回合结束的缘由换成 ACP 的说法。
pub(super) fn stopReason(kind: &str) -> &'static str {
    match kind {
        "aborted" | "blocked" | "interrupted" => "cancelled",
        "max-tokens" => "max_tokens",
        _ => "end_turn",
    }
}

pub(super) fn word(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|text| !text.is_empty())
}
