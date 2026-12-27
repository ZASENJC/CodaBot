//! 一次生成的重试与提示，`dsh` 与 Codex 两个入口共用。
//! 模型传输对限流和服务暂不可用自己会重试，这里只把每次重试告诉主人；还没走到模型服务就失败的（取令牌、读账号模型目录、
//! 核对权益）传输不管，由这里补试，绑定模型与生成合用一份次数。
//! 已经写出内容的失败一律交给内核处理，不在桥里重放，避免重复输出。

use super::failure::Failure;
use crate::model::{BoundModel, notifyingRetries};
use axum::http::StatusCode;
use coda_kernel::{
    embedded::{ModelDelta, ModelReply, ModelRequest, ModelTransport},
    transport::proxyFailureDetail,
};
use coda_local_kernel::acp::api::AcpRetry;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;

const maxRetries: u32 = 2;

type Tell = dyn Fn(u32, Option<u32>, String) + Send + Sync;

pub(super) struct Retries<'a> {
    cancel: &'a CancellationToken,
    tell: Arc<Tell>,
    attempt: u32,
}

impl<'a> Retries<'a> {
    pub fn new(cancel: &'a CancellationToken, tell: impl Fn(AcpRetry) + Send + Sync + 'static) -> Self {
        let tell = Arc::new(move |attempt, max, message| {
            tracing::info!(attempt, max, "模型桥重试上游请求");
            tell(AcpRetry { attempt, max, message });
        });
        Self { cancel, tell, attempt: 0 }
    }

    /// 绑定模型：这一步还没走到模型服务，暂时失败的都可以再试。
    pub async fn bind<F>(&mut self, bind: impl Fn() -> F) -> Result<Arc<BoundModel>, Failure>
    where
        F: Future<Output = Result<Arc<BoundModel>, Failure>>,
    {
        loop {
            match bind().await {
                Ok(bound) => return Ok(bound),
                Err(failure) => self.again(failure).await?,
            }
        }
    }

    pub async fn complete(
        &mut self,
        bound: &BoundModel,
        request: &ModelRequest,
        emit: impl Fn(ModelDelta) -> anyhow::Result<()> + Send + Sync,
    ) -> Result<ModelReply, Failure> {
        // 已经写出内容，或模型服务已经答过：不再由这里重试。
        let settled = Arc::new(AtomicBool::new(false));
        let notice = {
            let (settled, tell) = (settled.clone(), self.tell.clone());
            Arc::new(move |attempt, status: StatusCode| {
                settled.store(true, Ordering::Release);
                let reason = match status.as_u16() {
                    200..=299 => "模型服务中途断开".to_owned(),
                    429 => "模型请求过于频繁".to_owned(),
                    code => format!("模型服务返回 HTTP {code}"),
                };
                tell(attempt, None, reason);
            })
        };
        let emit = |delta| {
            settled.store(true, Ordering::Release);
            emit(delta)
        };
        loop {
            let error = match notifyingRetries(notice.clone(), bound.complete(request, &emit, self.cancel.clone())).await {
                Ok(reply) => return Ok(reply),
                Err(error) => error,
            };
            let failure = Failure::from(&error);
            if settled.load(Ordering::Acquire) || proxyFailureDetail(&error).is_some() {
                return Err(failure);
            }
            self.again(failure).await?;
        }
    }

    /// 暂时失败且还有次数：告诉主人，稍等后再试；否则原样交回。
    async fn again(&mut self, failure: Failure) -> Result<(), Failure> {
        if !failure.passing() || self.attempt >= maxRetries || self.cancel.is_cancelled() {
            return Err(failure);
        }
        self.attempt += 1;
        (self.tell)(self.attempt, Some(maxRetries), failure.message);
        tokio::select! {
            _ = self.cancel.cancelled() => Err(Failure::cancelled()),
            _ = tokio::time::sleep(Duration::from_secs(self.attempt.into())) => Ok(()),
        }
    }
}
