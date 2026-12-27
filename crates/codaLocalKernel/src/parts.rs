//! 两个中枢共用的展示片段：一句话标题、失败提示、计划模式选项、提问表单、子代理与后台任务的动作和结局。

use crate::acp::api::{
    AcpConfigChoice, AcpConfigOption, AcpMessage, AcpMessagePart, AcpNotice, AcpNoticeKind, AcpTask, AcpTaskStatus,
    AcpToolCall,
};
use crate::acp::timestamp::nowMs;
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// 计划模式开关所用配置项的编号。
pub(crate) const planOptionId: &str = "collaborationMode";
/// 子代理交回的内容最多留这么多字。
const resultLimit: usize = 8000;

/// 首个非空行，去掉 Markdown 标记，过长时截断；用作子代理与任务的标题。
pub(crate) fn headline(text: &str) -> String {
    let line = text
        .lines()
        .map(|line| line.trim().trim_start_matches(['#', '-', '*', '>', ' ']).trim_end_matches(['。', '：', ':', '.']))
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut short: String = line.chars().take(60).collect();
    if line.chars().nth(60).is_some() {
        short.push('…');
    }
    short
}

pub(crate) fn clip(text: &str) -> String {
    match text.char_indices().nth(resultLimit) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

/// 回合失败的原因，作为一条提示留在消息流里，重新打开会话也看得到。
pub(crate) fn errorNotice(id: String, text: &str, detail: Option<String>) -> AcpMessagePart {
    AcpMessagePart::Notice(AcpNotice {
        id,
        kind: AcpNoticeKind::Error,
        text: text.to_owned(),
        detail,
        running: false,
        failed: true,
    })
}

/// 内核接着做目标、没有新提问的一轮，提示里这样交代缘由。
pub(crate) const goalAgain: &str = "继续完成目标";

/// 内核停下时丢掉了还没轮到的消息：页面上它已经显示为发出，要让主人知道模型没有收到。
pub(crate) fn unsentNotice(text: &str) -> AcpNotice {
    AcpNotice {
        id: format!("unsent-{}", Uuid::new_v4().simple()),
        kind: AcpNoticeKind::Warning,
        text: "这条消息没有送达，需要时请重新发送".to_owned(),
        // 主人要拿它重发，不截断。
        detail: Some(text.to_owned()).filter(|text| !text.trim().is_empty()),
        running: false,
        failed: false,
    }
}

pub(crate) fn collaborationOption(mode: Option<&str>) -> AcpConfigOption {
    AcpConfigOption {
        id: planOptionId.to_owned(),
        name: "协作模式".to_owned(),
        category: None,
        currentValue: mode.unwrap_or("default").to_owned(),
        options: [
            ("default", "默认模式", "按任务需要直接执行"),
            (
                "plan",
                "计划模式",
                "先探索和提问，确认方案后切回默认模式执行",
            ),
        ]
        .into_iter()
        .map(|(value, name, description)| AcpConfigChoice {
            value: value.to_owned(),
            name: name.to_owned(),
            description: Some(description.to_owned()),
            group: None,
            groupName: None,
        })
        .collect(),
    }
}

/// 接着写正文。中间隔了步骤就另起一段，全文 `text` 里也空一行。
pub(crate) fn writeText(msg: &mut AcpMessage, delta: &str) {
    if let Some(AcpMessagePart::Text { text }) = msg.parts.last_mut() {
        text.push_str(delta);
        msg.text.push_str(delta);
    } else {
        addText(msg, delta.to_owned());
    }
}

/// 添上完整的一段正文。
pub(crate) fn addText(msg: &mut AcpMessage, text: String) {
    if !msg.text.is_empty() {
        msg.text.push_str("\n\n");
    }
    msg.text.push_str(&text);
    msg.parts.push(AcpMessagePart::Text { text });
}

/// 正在写的那条助手消息；最后一条不是助手消息时新起一条。
pub(crate) fn ensureAssistantMessage(messages: &mut Vec<AcpMessage>) -> &mut AcpMessage {
    let needNew = messages
        .last()
        .is_none_or(|m| m.role != "assistant");
    if needNew {
        messages.push(AcpMessage {
            id: format!("a-{}", Uuid::new_v4().simple()),
            role: "assistant".to_owned(),
            text: String::new(),
            parts: Vec::new(),
            attachments: Vec::new(),
            createdAt: nowMs(),
        });
    }
    messages.last_mut().expect("assistant message inserted")
}

/// 编号相同的片段原地替换，否则接在最后一条助手消息后面。
pub(crate) fn placePart(messages: &mut Vec<AcpMessage>, part: AcpMessagePart) {
    let known = part.id().and_then(|id| {
        messages.iter_mut().rev().flat_map(|msg| msg.parts.iter_mut()).find(|old| old.id() == Some(id))
    });
    match known {
        Some(old) => *old = part,
        None => ensureAssistantMessage(messages).parts.push(part),
    }
}

/// 压缩上下文的提示：进行中、完成，或带着原因的失败。
pub(crate) fn compactNotice(id: String, running: bool, failure: Option<String>) -> AcpNotice {
    let text = match (running, &failure) {
        (true, _) => "正在压缩上下文",
        (false, None) => "已压缩上下文",
        (false, Some(_)) => "没有完成压缩",
    };
    AcpNotice {
        id,
        kind: AcpNoticeKind::Compact,
        text: text.to_owned(),
        failed: failure.is_some(),
        detail: failure.filter(|reason| !reason.is_empty()),
        running,
    }
}

/// 结束消息里还在进行的过程提示（审查、压缩），返回改动过的片段。
pub(crate) fn settleNotices(parts: &mut [AcpMessagePart], ok: bool) -> Vec<AcpMessagePart> {
    let mut changed = Vec::new();
    for part in parts {
        let AcpMessagePart::Notice(notice) = part else { continue };
        if !notice.running {
            continue;
        }
        notice.running = false;
        notice.failed = !ok;
        notice.text = match (notice.kind, ok) {
            (AcpNoticeKind::Review, true) => notice.text.replacen("正在审查", "审查完成", 1),
            (AcpNoticeKind::Review, false) => notice.text.replacen("正在审查", "审查没有完成", 1),
            (AcpNoticeKind::Compact, _) => compactNotice(String::new(), false, (!ok).then(String::new)).text,
            _ => std::mem::take(&mut notice.text),
        };
        changed.push(part.clone());
    }
    changed
}

/// 子代理正在做的事，一句话。
pub(crate) fn activityOf(tool: &AcpToolCall) -> String {
    let verb = match tool.lane.as_deref() {
        Some("explore") => "查看",
        Some("search") => "搜索",
        Some("edit") => "修改",
        Some("delegate") => "分派子代理",
        Some("execute") if tool.kind == "execute" => "执行",
        _ => "调用",
    };
    format!("{verb} {}", headline(&tool.title)).trim().to_owned()
}

/// 给任务收尾；有结果或失败原因时一并记下。
pub(crate) fn finishTask(task: &mut AcpTask, status: AcpTaskStatus, result: Option<&str>) {
    task.status = status;
    task.endedAt = Some(nowMs());
    task.activity = None;
    if let Some(text) = result.map(str::trim).filter(|text| !text.is_empty()) {
        task.result = Some(clip(text));
    }
}

/// 表单字段与内核问题的对应关系。
#[derive(Clone, Debug)]
pub(crate) struct QuestionMeta {
    pub fieldKey: String,
    pub otherKey: Option<String>,
    pub questionId: String,
    /// 没有选项，直接填写。
    pub open: bool,
}

/// 内核的提问列表转成表单：一题一个字段，能自己填的另带一个「其他回答」。`multiSelect` 的题答复为数组。
pub(crate) fn questionForm(questions: &[Value]) -> Option<(Value, Vec<QuestionMeta>)> {
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut metas = Vec::new();
    for (idx, q) in questions.iter().enumerate() {
        let qId = q["id"].as_str().unwrap_or("").trim();
        if qId.is_empty() {
            continue;
        }
        let fieldKey = format!("q{}", idx + 1);
        let questionText = q["question"].as_str().unwrap_or(qId).trim();
        let mut field = Map::new();
        field.insert("title".to_owned(), json!(questionText));
        // `header` 只是短标签，和题目重复；`detail` 才是要看清的说明。
        if let Some(note) = q["detail"].as_str().map(str::trim).filter(|text| !text.is_empty() && *text != questionText) {
            field.insert("description".to_owned(), json!(note));
        }
        let choices: Vec<Value> = q["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|opt| {
                let label = opt["label"].as_str()?.trim();
                if label.is_empty() {
                    return None;
                }
                let desc = opt["description"].as_str().unwrap_or("").trim();
                let title = if desc.is_empty() { label.to_owned() } else { format!("{label} — {desc}") };
                Some(json!({ "const": label, "title": title }))
            })
            .collect();
        let mut otherKey = None;
        let open = choices.is_empty();
        if open {
            field.insert("type".to_owned(), json!("string"));
        } else {
            if q["multiSelect"] == true {
                field.insert("type".to_owned(), json!("array"));
                field.insert("items".to_owned(), json!({ "anyOf": choices }));
            } else {
                field.insert("type".to_owned(), json!("string"));
                field.insert("oneOf".to_owned(), Value::Array(choices));
            }
            if q["isOther"] != false {
                let key = format!("{fieldKey}_other");
                properties.insert(key.clone(), json!({ "type": "string", "title": "其他回答（可选）" }));
                otherKey = Some(key);
            }
        }
        properties.insert(fieldKey.clone(), Value::Object(field));
        if otherKey.is_none() {
            required.push(json!(fieldKey));
        }
        metas.push(QuestionMeta { fieldKey, otherKey, questionId: qId.to_owned(), open });
    }
    (!metas.is_empty()).then(|| (json!({ "type": "object", "properties": properties, "required": required }), metas))
}

/// 主人对一道题的答复。
pub(crate) struct Answer<'a> {
    pub questionId: &'a str,
    pub selected: Vec<String>,
    /// 自己写的内容。
    pub written: Option<String>,
}

pub(crate) fn readAnswers<'a>(metas: &'a [QuestionMeta], content: Option<&Value>) -> Vec<Answer<'a>> {
    let word = |value: &Value| match value {
        Value::String(text) => Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    };
    let field = |key: &str| content.and_then(|content| content.get(key)).unwrap_or(&Value::Null);
    metas
        .iter()
        .map(|meta| {
            let value = field(&meta.fieldKey);
            let mut selected: Vec<String> = match value {
                Value::Array(list) => list.iter().filter_map(word).collect(),
                one => word(one).into_iter().collect(),
            };
            let written = match &meta.otherKey {
                Some(key) => word(field(key)),
                None if meta.open => selected.pop(),
                None => None,
            };
            Answer { questionId: &meta.questionId, selected, written }
        })
        .collect()
}
