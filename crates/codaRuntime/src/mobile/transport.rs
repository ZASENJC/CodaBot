//! 移动端进程内传输。平台桥只借用输入字节，后台任务持有请求与目标设备的快照。
use super::MobileHost;
use axum::{
    body::{Body, Bytes},
    http::{Method, Request, Uri, header},
};
use http_body_util::BodyExt;
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use tokio::{runtime::Handle, sync::mpsc};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    method: String,
    path: String,
    device: Option<String>,
    lease: Option<String>,
}

enum Part {
    Headers(u16),
    Data(Bytes),
    End,
}

/// 一个请求只持有一条有界响应通道。取消无需取得读取锁。
pub struct MobileCall {
    cancel: CancellationToken,
    receiver: Mutex<mpsc::Receiver<Part>>,
}

impl MobileCall {
    pub const MAX_METADATA: usize = 64 * 1024;
    pub const MAX_PAYLOAD: usize = 100 * 1024 * 1024;

    /// 后台串行读取。首帧为 HTTP 状态码，数据帧返回 1，正常结束返回 0，中断返回 -1。
    /// 接收者在回调内同步消费字节，锁覆盖回调，保持分块顺序。
    pub fn read(&self, receive: impl FnOnce(&[u8])) -> i32 {
        let Ok(mut receiver) = self.receiver.lock() else {
            return -1;
        };
        match receiver.blocking_recv() {
            Some(Part::Headers(status)) => i32::from(status),
            Some(Part::Data(bytes)) => {
                receive(&bytes);
                1
            }
            Some(Part::End) => 0,
            None => -1,
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl Drop for MobileCall {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl MobileHost {
    /// 接收端只允许相对 API 路径。通道、前台准入与设备签名仍由 requestNative 判定。
    pub fn openCall(
        self: &Arc<Self>,
        runtime: &Handle,
        metadata: &[u8],
        payload: &[u8],
    ) -> Option<MobileCall> {
        if metadata.len() > MobileCall::MAX_METADATA || payload.len() > MobileCall::MAX_PAYLOAD {
            return None;
        }
        let envelope: Envelope = serde_json::from_slice(metadata).ok()?;
        let uri: Uri = envelope.path.parse().ok()?;
        if uri.scheme().is_some() || uri.authority().is_some() || !uri.path().starts_with("/api/") {
            return None;
        }
        let method = Method::from_bytes(envelope.method.as_bytes()).ok()?;
        if !matches!(
            method,
            Method::GET | Method::POST | Method::PATCH | Method::PUT | Method::DELETE
        ) {
            return None;
        }
        let contentType = if uri.path() == "/api/workspaces/files/write" {
            "application/octet-stream"
        } else {
            "application/json"
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-coda-workspace", "1")
            .header("x-coda-desktop", "1")
            .header(header::CONTENT_TYPE, contentType)
            .header(header::CONTENT_LENGTH, payload.len());
        if let Some(lease) = envelope.lease {
            builder = builder.header("x-coda-lease", lease);
        }
        let request = builder.body(Body::from(payload.to_vec())).ok()?;
        let (tx, rx) = mpsc::channel(8);
        let cancel = self.shutdownToken.child_token();
        let stop = cancel.clone();
        let path = request.uri().path();
        let drain = envelope.device.is_none()
            && path != "/api/bot/sessions/location"
            && (path.starts_with("/api/bot")
                || path.starts_with("/api/agent/")
                || path.starts_with("/api/workspaces/files/")
                || matches!(path, "/api/desktop/life" | "/api/desktop/account/logout"));
        let dispatch = self.requestNative(request, envelope.device.as_deref());
        runtime.spawn(async move {
            // Swift 取消接收不代表阻塞写入已经结束。保留准入直到宿主返回响应头；
            // 流式正文仍可立即取消，已启动的本机回合另由活动表保护。
            if stop.is_cancelled() {
                return;
            }
            let response = tokio::select! {
                biased;
                _ = stop.cancelled(), if !drain => return,
                response = dispatch => response,
            };
            let send = async {
                if tx
                    .send(Part::Headers(response.status().as_u16()))
                    .await
                    .is_err()
                {
                    return;
                }
                let mut body = response.into_body();
                while let Some(frame) = body.frame().await {
                    let Ok(frame) = frame else { return };
                    if let Ok(data) = frame.into_data()
                        && !data.is_empty()
                        && tx.send(Part::Data(data)).await.is_err()
                    {
                        return;
                    }
                }
                let _ = tx.send(Part::End).await;
            };
            tokio::select! { biased; _ = stop.cancelled() => (), _ = send => () }
        });
        Some(MobileCall {
            cancel,
            receiver: Mutex::new(rx),
        })
    }
}
