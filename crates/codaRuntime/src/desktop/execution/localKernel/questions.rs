//! 原生内核的澄清问题在 Bot 单聊里走普通提问卡。
use super::{native::Session, *};
use crate::{approval::Asker, kernelTurn::questions::{Ask, collect}};
use async_trait::async_trait;

pub(super) struct NativeAsk<'a> {
    pub turn: &'a LocalTurn<'a>,
    pub question: Option<&'a QuestionChannel>,
}

#[async_trait]
impl Ask for NativeAsk<'_> {
    async fn ask(&self, title: &str, prompt: &str, choices: &[String]) -> Result<Option<String>> {
        self.turn.askNative(self.question, title, prompt, choices).await
    }
}

impl LocalTurn<'_> {
    pub(super) async fn askNative(
        &self,
        question: Option<&QuestionChannel>,
        title: &str,
        prompt: &str,
        choices: &[String],
    ) -> Result<Option<String>> {
        let channel = question.context("此回合没有可用的提问通道")?;
        let id = Uuid::new_v4().to_string();
        let frame = |status: &str| json!({"type":"tool","blockId":id,"tool":{"id":id,"name":"localKernel","args":{"operation":title},"status":status}});
        self.tx.send(frame("running")).await?;
        let mut request = json!({"title":title,"question":prompt});
        if !choices.is_empty() {
            request["options"] = json!(choices);
        }
        let answer = channel.ask(&id, request, &self.signals.cancelled).await;
        self.tx
            .send(frame(if answer.is_ok() {
                "success"
            } else {
                "interrupted"
            }))
            .await?;
        let answer = answer.map_err(|e| anyhow!(e))?;
        if answer["skipped"] == true {
            return Ok(None);
        }
        Ok(answer["answer"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 16384)
            .map(str::to_owned))
    }

    pub(super) async fn elicit(
        &self,
        native: &Session<'_>,
        request: AcpElicitRequest,
    ) -> Result<AcpElicitReplyRequest> {
        let source = if self.kernel == "agy" {
            "Antigravity"
        } else {
            "Codex"
        };
        let ask = NativeAsk {
            turn: self,
            question: native.question,
        };
        let content = collect(&request, source, &ask).await?;
        Ok(AcpElicitReplyRequest {
            requestId: request.requestId,
            action: if content.is_some() { "accept" } else { "cancel" }.to_owned(),
            content,
        })
    }
}
