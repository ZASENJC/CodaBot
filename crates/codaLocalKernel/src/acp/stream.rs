//! 中枢向外推送的事件流。Harness 页面订阅整个中枢，看不到 Science 的会话；Science 与宿主代发的回合只订阅自己的那个会话。

use super::api::AcpStreamEvent;
use crate::scope::SessionScope;
use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use tokio::sync::mpsc;
use uuid::Uuid;

// 每条事件流最多排队的行数：流式输出时增量很密，页面忙（切换工程、渲染长对话）的一两秒里容易积压上百条。
const streamChannelCapacity: usize = 4096;

/// 打开事件流后的句柄；读完或页面断开时用 `streamId` 释放。
pub struct AcpEventStream {
    pub streamId: String,
    pub lines: mpsc::Receiver<Bytes>,
}

struct Subscriber {
    /// 只看这个会话；缺省为 Harness 页面。
    session: Option<String>,
    lines: mpsc::Sender<Bytes>,
}

#[derive(Default)]
pub(crate) struct EventStreams {
    subscribers: Mutex<HashMap<String, Subscriber>>,
    /// Science 会话的 ID。广播时会话表可能正被占用，所以单独记一份。
    science: Mutex<HashSet<String>>,
}

impl EventStreams {
    /// 页面的事件流：先收到 `hello` 与当前状态，之后收 Harness 会话的全部事件。
    pub fn openPage(&self, status: Option<AcpStreamEvent>) -> AcpEventStream {
        let streamId = Uuid::new_v4().to_string();
        let hello = AcpStreamEvent::Hello {
            streamId: streamId.clone(),
        };
        self.open(streamId, None, std::iter::once(hello).chain(status))
    }

    /// 只收指定会话事件的流。
    pub fn openSession(&self, sessionId: &str) -> AcpEventStream {
        self.open(Uuid::new_v4().to_string(), Some(sessionId.to_owned()), None)
    }

    fn open(
        &self,
        streamId: String,
        session: Option<String>,
        first: impl IntoIterator<Item = AcpStreamEvent>,
    ) -> AcpEventStream {
        let (tx, rx) = mpsc::channel(streamChannelCapacity);
        for line in first.into_iter().filter_map(|event| encodeEvent(&event)) {
            let _ = tx.try_send(line);
        }
        self.subscribers
            .lock()
            .insert(streamId.clone(), Subscriber { session, lines: tx });
        AcpEventStream {
            streamId,
            lines: rx,
        }
    }

    pub fn close(&self, streamId: &str) {
        self.subscribers.lock().remove(streamId);
    }

    pub fn clear(&self) {
        self.subscribers.lock().clear();
    }

    /// 是否还有 Harness 页面连着（只订阅单个会话的流不算有人看着）。
    pub fn hasPage(&self) -> bool {
        self.subscribers.lock().values().any(|s| s.session.is_none())
    }

    /// 登记会话归属。要在这个会话的第一条事件广播之前调用。
    pub fn setScope(&self, sessionId: &str, scope: SessionScope) {
        let mut science = self.science.lock();
        if scope.isScience() {
            science.insert(sessionId.to_owned());
        } else {
            science.remove(sessionId);
        }
    }

    pub fn send(&self, event: &AcpStreamEvent) {
        let Some(line) = encodeEvent(event) else {
            return;
        };
        let target = event.sessionId();
        let science = target.is_some_and(|id| self.science.lock().contains(id));
        // 通道已关闭或排满都摘掉这条流。排满时不能悄悄丢掉这一行：丢了「回合结束」会话会一直停在运行中，
        // 丢了增量回复会缺字。摘掉后页面先读完已排队的行、流随即结束，页面重连并按 `hello` 重新同步会话。
        self.subscribers.lock().retain(|_, subscriber| {
            let wanted = match &subscriber.session {
                Some(session) => target == Some(session.as_str()),
                None => !science,
            };
            !wanted || subscriber.lines.try_send(line.clone()).is_ok()
        });
    }
}

fn encodeEvent(event: &AcpStreamEvent) -> Option<Bytes> {
    let mut text = serde_json::to_string(event).ok()?;
    text.push('\n');
    Some(Bytes::from(text))
}
