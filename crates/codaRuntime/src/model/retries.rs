//! 模型传输对限流和服务暂不可用会自己重试，期间什么也不报。这里数一次调用里发往模型的请求，从第二次起告诉调用方，
//! 等待期间好有个交代。代理只在进程内调用，与调用方在同一个任务里，用任务内变量就够。

use axum::{extract::Request, http::StatusCode, middleware::Next, response::Response};
use std::{cell::Cell, sync::Arc};

/// 第几次重试，以及上一次请求的状态码；流中途断开的那次是 200。
pub(crate) type RetryNotice = dyn Fn(u32, StatusCode) + Send + Sync;

struct Attempts {
    sent: Cell<u32>,
    last: Cell<StatusCode>,
    notice: Arc<RetryNotice>,
}

tokio::task_local! {
    static attempts: Attempts;
}

pub(crate) async fn notifyingRetries<F: Future>(notice: Arc<RetryNotice>, call: F) -> F::Output {
    attempts.scope(Attempts { sent: Cell::new(0), last: Cell::new(StatusCode::OK), notice }, call).await
}

/// 挂在进程内模型代理上；只数模型请求，不数准入检查。
pub(super) async fn watch(request: Request, next: Next) -> Response {
    let counted = request.uri().path().starts_with("/m/");
    if counted {
        let _ = attempts.try_with(|seen| {
            if seen.sent.get() > 0 {
                (seen.notice)(seen.sent.get(), seen.last.get());
            }
            seen.sent.set(seen.sent.get() + 1);
        });
    }
    let response = next.run(request).await;
    if counted {
        let _ = attempts.try_with(|seen| seen.last.set(response.status()));
    }
    response
}
