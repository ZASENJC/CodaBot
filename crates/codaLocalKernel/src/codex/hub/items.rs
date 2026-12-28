//! 回合里的内容：正文、思考、计划、工具、过程提示与失败原因。

use super::super::mapper::{
    guardPrefix, mcpFailure, noticeFromItem, planPart, reasoningTextFromItem, readableError, retryFrom,
    searchRequest, stripAnsi,
};
use super::*;
use crate::acp::api::{AcpNotice, AcpRetry};
use crate::parts::{ensureAssistantMessage, errorNotice, headline, placePart, settleNotices, unsentNotice, writeText};

/// 计划边生成边显示的最小间隔。
const planGap: Duration = Duration::from_millis(200);
/// 会话空闲时最多攒下的提示数。
const heldLimit: usize = 8;
/// 代搜等主人点头的最长时间。Codex 五分钟收不到内容会断开重来，要赶在那之前答复它。
const searchAnswerWait: Duration = Duration::from_secs(240);

/// 正在生成的计划。
pub(super) struct PlanDraft {
    id: String,
    text: String,
    sentAt: Instant,
}

/// 上一段正文没有别的内容隔开时，新的一段另起段落。
fn paragraph(messages: &[AcpMessage], text: &str) -> String {
    let glued = messages.last().is_some_and(|msg| {
        msg.role == "assistant" && matches!(msg.parts.last(), Some(AcpMessagePart::Text { text }) if !text.is_empty())
    });
    if glued { format!("\n\n{text}") } else { text.to_owned() }
}

impl CodexHub {
    pub(super) fn onText(&self, sessionId: &str, itemId: &str, delta: &str) {
        let delta = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            let fresh = !itemId.is_empty() && sess.streamedTextItems.insert(itemId.to_owned());
            let delta = if fresh { paragraph(&sess.messages, delta) } else { delta.to_owned() };
            writeText(ensureAssistantMessage(&mut sess.messages), &delta);
            delta
        };
        self.broadcast(AcpStreamEvent::TurnText { sessionId: sessionId.to_owned(), delta });
    }

    pub(super) fn onThinking(&self, sessionId: &str, itemId: &str, delta: &str) {
        {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            if !itemId.is_empty() {
                sess.streamedReasoningItems.insert(itemId.to_owned());
            }
            appendAssistantThinking(&mut sess.messages, delta);
        }
        self.broadcast(AcpStreamEvent::TurnThinking { sessionId: sessionId.to_owned(), delta: delta.to_owned() });
    }

    pub(super) fn onPlanDelta(&self, sessionId: &str, itemId: &str, delta: &str) {
        let part = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            if sess.planDraft.as_ref().is_none_or(|draft| draft.id != itemId) {
                let sentAt = Instant::now().checked_sub(planGap).unwrap_or_else(Instant::now);
                sess.planDraft = Some(PlanDraft { id: itemId.to_owned(), text: String::new(), sentAt });
            }
            let Some(draft) = sess.planDraft.as_mut() else { return };
            draft.text.push_str(delta);
            if draft.sentAt.elapsed() < planGap || draft.text.trim().is_empty() {
                return;
            }
            draft.sentAt = Instant::now();
            AcpMessagePart::Plan { id: draft.id.clone(), text: draft.text.clone() }
        };
        self.pushPart(sessionId, part);
    }

    pub(super) fn onItem(self: &Arc<Self>, conn: &Arc<AcpConnection>, sessionId: &str, item: &Value, finished: bool) {
        let itemId = item["id"].as_str().unwrap_or_default();
        match item["type"].as_str().unwrap_or_default() {
            "agentMessage" => {
                let Some(text) = assistantText(item).filter(|_| finished) else { return };
                let fresh = {
                    let mut sessions = self.sessions.lock();
                    let Some(sess) = sessions.get_mut(sessionId) else { return };
                    sess.verdict = sess.verdict.take().filter(|verdict| verdict.trim() != text.trim());
                    itemId.is_empty() || !sess.streamedTextItems.contains(itemId)
                };
                if fresh {
                    self.onText(sessionId, itemId, text);
                }
            }
            "reasoning" => {
                let fresh = finished
                    && self
                        .sessions
                        .lock()
                        .get(sessionId)
                        .is_some_and(|sess| itemId.is_empty() || !sess.streamedReasoningItems.contains(itemId));
                let text = if fresh { reasoningTextFromItem(item) } else { String::new() };
                if !text.is_empty() {
                    self.onThinking(sessionId, itemId, &text);
                }
            }
            "plan" => {
                let Some(part) = planPart(item).filter(|_| finished) else { return };
                if let Some(sess) = self.sessions.lock().get_mut(sessionId) {
                    sess.planDraft = None;
                }
                self.pushPart(sessionId, part);
            }
            // Codex 按先后取走追加的消息，取走时才记成条目。
            "userMessage" => {
                if let Some(sess) = self.sessions.lock().get_mut(sessionId).filter(|sess| finished && !sess.steers.is_empty()) {
                    sess.steers.remove(0);
                }
            }
            "exitedReviewMode" => {
                if finished {
                    self.settleNotices(sessionId, true);
                    if let Some(sess) = self.sessions.lock().get_mut(sessionId) {
                        sess.verdict = item["review"].as_str().filter(|text| !text.trim().is_empty()).map(str::to_owned);
                    }
                }
            }
            _ => {
                if let Some(notice) = noticeFromItem(item, finished) {
                    self.notify(sessionId, notice);
                } else if let Some(mut tool) = mapItemToToolCall(item, finished) {
                    if let Some(sess) = self.sessions.lock().get_mut(sessionId) {
                        tool = upsertToolCall(&mut sess.messages, tool);
                    }
                    self.broadcast(AcpStreamEvent::TurnTool { sessionId: sessionId.to_owned(), tool });
                }
                self.trackAgents(conn, sessionId, item, None);
                self.trackCommand(sessionId, item, finished);
            }
        }
    }

    /// 接在工具输出后面；整理过（省略了中间部分）时整体替换。
    pub(super) fn onToolOutput(&self, sessionId: &str, itemId: &str, delta: &str) {
        let updated = {
            let mut sessions = self.sessions.lock();
            sessions.get_mut(sessionId).and_then(|sess| appendToolOutput(&mut sess.messages, itemId, delta))
        };
        let sessionId = sessionId.to_owned();
        match updated {
            Some((_, Some(tool))) => self.broadcast(AcpStreamEvent::TurnTool { sessionId, tool }),
            Some((offset, None)) => self.broadcast(AcpStreamEvent::TurnToolOutput {
                sessionId,
                toolCallId: itemId.to_owned(),
                offset,
                delta: delta.to_owned(),
            }),
            None => {}
        }
    }

    /// 补丁还在生成时先更新已有的改动。
    pub(super) fn onPatch(&self, sessionId: &str, itemId: &str, changes: &Value) {
        let item = json!({ "type": "fileChange", "id": itemId, "changes": changes, "status": "inProgress" });
        let Some(incoming) = mapItemToToolCall(&item, false) else { return };
        let tool = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            if findToolCall(&sess.messages, itemId).is_none_or(|tool| tool.status != "in_progress") {
                return;
            }
            upsertToolCall(&mut sess.messages, incoming)
        };
        self.broadcast(AcpStreamEvent::TurnTool { sessionId: sessionId.to_owned(), tool });
    }

    pub(super) fn pushPart(&self, sessionId: &str, part: AcpMessagePart) {
        {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            placePart(&mut sess.messages, part.clone());
        }
        self.broadcast(AcpStreamEvent::TurnPart { sessionId: sessionId.to_owned(), part });
    }

    /// 放一条过程提示。会话空闲时到的先攒着，免得排在主人的下一条消息前面。
    pub(super) fn notify(&self, sessionId: &str, notice: AcpNotice) {
        {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            if !sess.running {
                if sess.heldNotices.len() < heldLimit {
                    sess.heldNotices.push(notice);
                }
                return;
            }
        }
        self.pushPart(sessionId, AcpMessagePart::Notice(notice));
    }

    /// 同一句话在一个会话里只提示一次。
    pub(super) fn notifyOnce(&self, sessionId: &str, notice: AcpNotice) {
        let fresh = self
            .sessions
            .lock()
            .get_mut(sessionId)
            .is_some_and(|sess| sess.warned.len() < 64 && sess.warned.insert(notice.text.clone()));
        if fresh {
            self.notify(sessionId, notice);
        }
    }

    /// 回合开始后放出空闲时攒下的提示。
    pub(super) fn releaseNotices(&self, sessionId: &str) {
        let held = self.sessions.lock().get_mut(sessionId).map(|sess| std::mem::take(&mut sess.heldNotices));
        for notice in held.unwrap_or_default() {
            self.pushPart(sessionId, AcpMessagePart::Notice(notice));
        }
    }

    /// 主人放行了自动审核拦下的一步：那条提示改成已放行。
    pub(super) fn overruled(&self, sessionId: &str, review: &str) {
        let id = format!("{guardPrefix}{review}");
        let part = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            sess.denied.remove(review);
            let known = sess.messages.iter_mut().rev().flat_map(|msg| &mut msg.parts).find(|part| part.id() == Some(&id));
            let Some(AcpMessagePart::Notice(notice)) = known else { return };
            notice.text = notice.text.replacen("自动审核没有放行", "已放行", 1);
            notice.failed = false;
            AcpMessagePart::Notice(notice.clone())
        };
        self.broadcast(AcpStreamEvent::TurnPart { sessionId: sessionId.to_owned(), part });
    }

    fn settleNotices(&self, sessionId: &str, ok: bool) {
        let changed: Vec<AcpMessagePart> = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            sess.messages.iter_mut().rev().take(8).flat_map(|msg| settleNotices(&mut msg.parts, ok)).collect()
        };
        for part in changed {
            self.broadcast(AcpStreamEvent::TurnPart { sessionId: sessionId.to_owned(), part });
        }
    }

    /// 回合结束前收尾：结束还在进行的提示，审查结论没有另发正文时补上，没轮到的追加告诉主人。
    pub(super) fn closeTurn(&self, sessionId: &str, ok: bool) {
        self.settleNotices(sessionId, ok);
        let (verdict, unsent) = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            sess.planDraft = None;
            (sess.verdict.take().filter(|_| ok), std::mem::take(&mut sess.steers))
        };
        if let Some(text) = verdict {
            self.onText(sessionId, "verdict", &text);
        }
        for text in unsent {
            self.pushPart(sessionId, AcpMessagePart::Notice(unsentNotice(&text)));
        }
    }

    /// 回合失败：原因留在消息流里，重新打开会话也看得到。
    pub(super) fn failTurn(&self, sessionId: &str, message: String, detail: Option<String>, code: &str) {
        let id = format!("error-{}", Uuid::new_v4().simple());
        self.pushPart(sessionId, errorNotice(id, &message, detail));
        self.broadcast(AcpStreamEvent::TurnError {
            sessionId: sessionId.to_owned(),
            message,
            code: Some(code.to_owned()),
        });
    }

    /// 会话要关了，内核还没报回合结束：替它报一次。等结束的一方（联调来信、手机接力）才知道已经停了。
    pub(super) fn abandonTurn(&self, sessionId: &str) {
        let usage = {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId).filter(|sess| sess.running) else { return };
            sess.running = false;
            sess.usage.clone()
        };
        self.broadcast(AcpStreamEvent::TurnDone { sessionId: sessionId.to_owned(), stopReason: "cancelled".to_owned(), usage });
    }

    /// 正在重试模型请求；`None` 表示已恢复。
    pub(super) fn setRetry(&self, sessionId: &str, retry: Option<AcpRetry>) {
        {
            let mut sessions = self.sessions.lock();
            let Some(sess) = sessions.get_mut(sessionId) else { return };
            if sess.retry == retry || (retry.is_some() && !sess.running) {
                return;
            }
            sess.retry.clone_from(&retry);
        }
        self.broadcast(AcpStreamEvent::Retry {
            sessionId: sessionId.to_owned(),
            retry: retry.unwrap_or_default(),
        });
    }

    pub(super) fn onWillRetry(&self, sessionId: &str, error: &Value) {
        if let Some(retry) = retryFrom(error) {
            self.setRetry(sessionId, Some(retry));
        }
    }

    /// 模型桥在重试上游请求。子代理的请求写到它自己的任务上。
    pub(super) fn onBridgeRetry(&self, threadId: &str, retry: AcpRetry) {
        if let Some(sessionId) = self.resolveSessionId(threadId) {
            self.setRetry(&sessionId, (retry.attempt > 0).then_some(retry));
        } else if let Some(sessionId) = self.agentOwner(threadId)
            && retry.attempt > 0
        {
            self.touchTask(&sessionId, threadId, |task| {
                task.activity = Some(format!("{}，正在第 {} 次重试", retry.message, retry.attempt));
            });
        }
    }

    /// 来信引出的回合里，关键词发给搜索服务也是外发，要主人点头；平时直接放行。
    pub(super) async fn allowSearch(&self, threadId: &str, query: String) -> Result<(), String> {
        let sessionId = self.resolveSessionId(threadId).or_else(|| self.agentOwner(threadId));
        let letter = |sess: &SessionState| sess.held.as_ref().is_some_and(|hold| hold.confirm == Confirm::Letter);
        let held = {
            let sessions = self.sessions.lock();
            match &sessionId {
                Some(id) => sessions.get(id).is_some_and(letter),
                // 认不出是哪个会话时，只要有来信在处理就不放行。
                None => sessions.values().any(letter),
            }
        };
        if !held {
            return Ok(());
        }
        let Some(sessionId) = sessionId else {
            return Err("正在处理联调来信，这次搜索没有主人确认，没有执行".to_owned());
        };
        let request = AcpPermissionRequest {
            requestId: Uuid::new_v4().to_string(),
            agent: self.agentName(&sessionId, threadId),
            sessionId,
            reason: Some("联调来信引出的搜索，关键词会发给你选的搜索服务".to_owned()),
            ..searchRequest(query)
        };
        let requestId = request.requestId.clone();
        let (asker, answer) = oneshot::channel();
        let pending = PendingApproval { request: request.clone(), threadId: threadId.to_owned(), asker: Asker::Search(asker) };
        self.pendingPermissions.lock().insert(requestId.clone(), pending);
        self.broadcast(AcpStreamEvent::PermissionRequested { permission: request });
        match tokio::time::timeout(searchAnswerWait, answer).await {
            Ok(Ok(true)) => Ok(()),
            Ok(_) => Err("主人没有同意这次搜索".to_owned()),
            Err(_) => {
                self.withdrawApproval(&requestId);
                Err("主人没有回应，这次没有搜索".to_owned())
            }
        }
    }

    fn withdrawApproval(&self, requestId: &str) {
        let Some(gone) = self.pendingPermissions.lock().remove(requestId) else { return };
        self.broadcast(AcpStreamEvent::PermissionResolved {
            sessionId: gone.request.sessionId,
            requestId: requestId.to_owned(),
            optionId: None,
            cancelled: true,
        });
    }

    pub(super) fn onServerStatus(&self, sessionId: &str, params: &Value) {
        if params["status"] != "failed" {
            return;
        }
        let name = params["name"].as_str().unwrap_or("MCP");
        let detail = params["error"].as_str().map(readableError).filter(|text| !text.is_empty());
        self.notifyOnce(sessionId, mcpFailure(name, params["failureReason"].as_str(), detail));
    }
}

/// 进程退出时的说明：取错误输出最后一行有内容的，整段留给「详情」。
pub(super) fn exitReason(stderr: &str) -> (String, Option<String>) {
    let clean = stripAnsi(stderr);
    let clean = clean.trim();
    let last = clean.lines().rev().map(headline).find(|line| !line.is_empty());
    match last {
        Some(line) => (format!("Codex 进程意外退出：{line}"), Some(clean.to_owned())),
        None => ("Codex 进程意外退出".to_owned(), None),
    }
}
