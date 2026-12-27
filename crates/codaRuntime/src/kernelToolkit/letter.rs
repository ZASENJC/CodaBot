//! 会话授权上留给来信护栏的位置（harnessRemoteLinkDesign §9.2）。护栏由投递来信的任务持有：
//! 来信引出的活动都停下后任务结束，这里随之失效，不用另外清理。
#![allow(non_snake_case, non_upper_case_globals)]

use coda_local_kernel::acp::LetterGuard;
use parking_lot::Mutex;
use serde_json::{Map, Value};
use std::sync::{Arc, Weak};
use tokio_util::sync::CancellationToken;

/// 主人不同意外发时给内核的说明。
pub(crate) const deniedText: &str =
    "这次调用疑似要把本机内容发出去，主人没有同意，已取消。不要换别的方式绕过，先问主人想怎么做。";

#[derive(Default)]
pub(crate) struct LetterSlot(Mutex<Option<Weak<dyn LetterGuard>>>);

impl LetterSlot {
    pub fn set(&self, guard: Weak<dyn LetterGuard>) {
        *self.0.lock() = Some(guard);
    }

    fn current(&self) -> Option<Arc<dyn LetterGuard>> {
        self.0.lock().as_ref()?.upgrade()
    }

    /// 正在处理的来信来自哪台主机；没有来信时为空。
    pub fn host(&self) -> Option<String> {
        self.current().map(|guard| guard.host().to_owned())
    }

    /// 这些文字里疑似来自本机的内容；没有来信时不比对。
    pub fn localHits(&self, texts: &[&str]) -> Vec<String> {
        self.current().map(|guard| guard.localHits(texts)).unwrap_or_default()
    }

    /// 调用参数疑似带着本机内容时先问主人，返回能不能执行。没有来信时直接放行。
    pub async fn review(&self, target: &str, arguments: &Map<String, Value>, cancel: &CancellationToken) -> bool {
        let Some(guard) = self.current() else {
            return true;
        };
        let mut texts = Vec::new();
        arguments.values().for_each(|value| collectTexts(value, &mut texts));
        let hits = guard.localHits(&texts);
        if hits.is_empty() {
            return true;
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => false,
            allowed = guard.confirm(target, &hits, Value::Object(arguments.clone())) => allowed,
        }
    }
}

fn collectTexts<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => out.push(text),
        Value::Array(items) => items.iter().for_each(|item| collectTexts(item, out)),
        Value::Object(map) => map.values().for_each(|item| collectTexts(item, out)),
        _ => {}
    }
}
