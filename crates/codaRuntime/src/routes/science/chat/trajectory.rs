//! 一条回复由思考、正文与工具块按先后组成。流式事件按块更新，磁盘只额外保存顺序、计时和字节长度。
use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Answer {
    pub(super) thinking: String,
    pub(super) text: String,
    pub(super) tools: Vec<Value>,
    pub(super) layout: Vec<Value>,
}

/// 正在流式写入的一段思考或正文。
struct Prose {
    thinking: bool,
    id: String,
    content: String,
    startedAt: u64,
    /// 后面已经有新的一段，用时算到那时为止。
    endedAt: Option<u64>,
}

impl Prose {
    fn kind(&self) -> &'static str {
        if self.thinking { "thinking" } else { "text" }
    }
}

pub(super) struct Recorder {
    tx: mpsc::UnboundedSender<Bytes>,
    blocks: usize,
    open: Option<Prose>,
    /// 已经显示、内核还没定稿的几段，按内核给的块号认。
    drafts: Vec<(u64, Prose)>,
    /// 工具 ID → 它在 `answer.tools` 与 `answer.layout` 里的位置。
    slots: HashMap<String, (usize, usize)>,
    answer: Answer,
}

impl Recorder {
    pub(super) fn new(tx: mpsc::UnboundedSender<Bytes>) -> Self {
        Self {
            tx,
            blocks: 0,
            open: None,
            drafts: Vec::new(),
            slots: HashMap::new(),
            answer: Answer::default(),
        }
    }

    pub(super) fn text(&mut self, delta: &str) {
        self.push(false, delta);
    }

    pub(super) fn thinking(&mut self, delta: &str) {
        self.push(true, delta);
    }

    fn push(&mut self, thinking: bool, delta: &str) {
        if delta.is_empty() {
            return;
        }
        if self.open.as_ref().is_some_and(|open| open.thinking != thinking) {
            self.close(true);
        }
        let mut open = self.open.take().unwrap_or_else(|| self.begin(thinking));
        self.extend(&mut open, delta);
        self.open = Some(open);
    }

    fn begin(&mut self, thinking: bool) -> Prose {
        self.blocks += 1;
        let kind = if thinking { "thinking" } else { "text" };
        Prose {
            thinking,
            id: format!("t:{}:{kind}", self.blocks),
            content: String::new(),
            startedAt: crate::events::nowEpochMs(),
            endedAt: None,
        }
    }

    fn extend(&self, prose: &mut Prose, delta: &str) {
        prose.content.push_str(delta);
        let mut event = json!({"type": prose.kind(), "blockId": prose.id, "delta": delta});
        if prose.thinking {
            event["startedAt"] = json!(prose.startedAt);
        }
        sendNdjsonEvent(&self.tx, &event);
    }

    /// 内核还没定稿的一段，先显示出来。
    pub(super) fn draft(&mut self, block: u64, thinking: bool, delta: &str) {
        let index = self.drafts.iter().position(|(key, _)| *key == block).unwrap_or_else(|| {
            self.close(true);
            if let Some((_, last)) = self.drafts.last_mut() {
                last.endedAt.get_or_insert_with(crate::events::nowEpochMs);
            }
            let prose = self.begin(thinking);
            self.drafts.push((block, prose));
            self.drafts.len() - 1
        });
        let (key, mut prose) = self.drafts.remove(index);
        self.extend(&mut prose, delta);
        self.drafts.insert(index, (key, prose));
    }

    /// 草稿定稿后接进回复，作废时从页面上撤下。
    pub(super) fn settle(&mut self, block: u64, kept: bool) {
        let Some(index) = self.drafts.iter().position(|(key, _)| *key == block) else {
            return;
        };
        let (_, prose) = self.drafts.remove(index);
        if kept {
            self.adopt(prose);
        } else {
            sendNdjsonEvent(&self.tx, &json!({"type": "retract", "blockId": prose.id}));
        }
    }

    /// 接在已有内容后面。先不收尾，定稿比草稿多出的几个字还会补进来。
    fn adopt(&mut self, mut prose: Prose) {
        self.close(true);
        prose.endedAt.get_or_insert_with(crate::events::nowEpochMs);
        self.open = Some(prose);
    }

    /// 结束当前的思考或正文段。中途停下时 `done` 为假，不把它标成完成。
    fn close(&mut self, done: bool) {
        let Some(open) = self.open.take() else {
            return;
        };
        if open.content.trim().is_empty() {
            return;
        }
        let kind = open.kind();
        let mut layout = json!({"id": open.id, "type": kind, "byteLength": open.content.len()});
        let mut event = json!({"type": kind, "blockId": open.id, "content": open.content, "done": true});
        if open.thinking {
            let endedAt = open.endedAt.unwrap_or_else(crate::events::nowEpochMs);
            let durationMs = endedAt.saturating_sub(open.startedAt);
            for value in [&mut layout, &mut event] {
                value["startedAt"] = json!(open.startedAt);
                value["durationMs"] = json!(durationMs);
            }
            layout["collapsed"] = json!(true);
        }
        if done {
            sendNdjsonEvent(&self.tx, &event);
        }
        self.answer.layout.push(layout);
        let out = if open.thinking {
            &mut self.answer.thinking
        } else {
            &mut self.answer.text
        };
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&open.content);
    }

    /// 新增或更新一条工具记录，字段缺省时沿用上一次的值。
    pub(super) fn tool(&mut self, entry: Value) {
        let Value::Object(entry) = entry else {
            return;
        };
        let Some(id) = entry.get("id").and_then(Value::as_str).map(str::to_owned) else {
            return;
        };
        let now = crate::events::nowEpochMs();
        let (tool, layout) = match self.slots.get(&id) {
            Some(slot) => *slot,
            None => {
                self.close(true);
                self.blocks += 1;
                let slot = (self.answer.tools.len(), self.answer.layout.len());
                self.answer.tools.push(json!({"startedAt": now}));
                self.answer
                    .layout
                    .push(json!({"id": format!("t:{}:tool:{id}", self.blocks), "type": "tool"}));
                self.slots.insert(id, slot);
                slot
            }
        };
        let tool = &mut self.answer.tools[tool];
        for (key, value) in entry {
            if !value.is_null() {
                tool[key] = value;
            }
        }
        if tool["status"] != "running" && tool["durationMs"].is_null() {
            tool["durationMs"] = json!(now.saturating_sub(tool["startedAt"].as_u64().unwrap_or(now)));
        }
        let layout = &mut self.answer.layout[layout];
        for key in ["startedAt", "durationMs"] {
            if !tool[key].is_null() {
                layout[key] = tool[key].clone();
            }
        }
        sendNdjsonEvent(&self.tx, &json!({"type": "tool", "blockId": layout["id"], "tool": tool}));
    }

    pub(super) fn send(&self, event: &Value) {
        sendNdjsonEvent(&self.tx, event);
    }

    /// 回合结束。没有等到结果的工具记为中断。
    pub(super) fn finish(mut self, done: bool) -> Answer {
        for (_, prose) in std::mem::take(&mut self.drafts) {
            self.adopt(prose);
        }
        self.close(done);
        let open: Vec<Value> = self
            .answer
            .tools
            .iter()
            .filter(|tool| tool["status"] == "running")
            .map(|tool| tool["id"].clone())
            .collect();
        for id in open {
            self.tool(json!({"id": id, "status": "interrupted"}));
        }
        self.answer
    }
}
