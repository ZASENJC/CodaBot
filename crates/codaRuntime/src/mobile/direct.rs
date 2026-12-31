//! 手机协调生活直连。本机或电脑有变化、重新连上、本人点了立即同步时才运行，不做定时全量核对。
use super::{MobileHost, companion::Remote};
use crate::{continuity, life::cloud::direct, turn::TurnError};
use axum::{body::Body, response::Response};
use futures_util::StreamExt;
use std::{
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Notify;

pub(super) struct Direct {
    wake: Arc<Notify>,
    /// 本人在电脑上点了立即同步，没有变化也要答复。
    asked: AtomicBool,
    running: tokio::sync::Mutex<()>,
    changed: extern "C" fn(),
}

impl Direct {
    pub fn new(changed: extern "C" fn()) -> Self {
        Self {
            wake: Arc::default(),
            asked: AtomicBool::new(false),
            running: tokio::sync::Mutex::new(()),
            changed,
        }
    }

    /// 电脑连上后核对一次进度。
    pub fn wake(&self) {
        self.wake.notify_one();
    }
}

// 电脑在观看流里插入的两种提醒帧。对话正文里的引号都经过转义，不会拼出同样的内容。
const notice: &[u8] = br#""type":"life""#;
const request: &[u8] = br#""type":"lifeAsked""#;

fn contains(bytes: &[u8], mark: &[u8]) -> bool {
    bytes.windows(mark.len()).any(|part| part == mark)
}

impl MobileHost {
    /// 立即或自动运行一次。没有连上电脑时只在本机标记待同步。
    pub(super) async fn syncLife(self: &Arc<Self>, confirm: bool) -> Result<(), TurnError> {
        let _admission = self
            .admitLifeSync()
            .ok_or_else(|| TurnError::busy("正在清理本机历史，请稍后再试"))?;
        let _running = self.direct.running.lock().await;
        let Remote::Ready { connection, .. } = self.companionState().await else {
            return Err(TurnError::busy("电脑没有连接，连上后会自动同步"));
        };
        let control = self.controlRoutes.control();
        let written = direct::subscribe();
        let mut active = control.lifeActive.subscribe();
        let work = continuity::synchronizeLife(
            control.botHost(),
            &connection.account,
            connection.device(),
            &connection,
            control.cloudHost(control.lifeActive.subscribe())?,
            confirm,
        );
        let result = tokio::select! {
            biased;
            // 退到后台、退出登录或打开本机清理时马上停下，下次从已确认的位置继续。
            _ = active.changed() => Err(TurnError::busy("同步已中断，稍后继续")),
            result = work => result,
        };
        // 中途断开时，已写入的内容同样要刷新到页面。
        if written.has_changed().unwrap_or(false) {
            (self.direct.changed)();
        }
        result
    }

    pub(super) async fn watchDirect(weak: Weak<Self>) {
        let mut news = direct::subscribe();
        let mut failures = 0;
        loop {
            let Some(host) = weak.upgrade() else { return };
            let (stop, wake) = (host.shutdownToken.clone(), host.direct.wake.clone());
            drop(host);
            let delay = tokio::select! {
                () = stop.cancelled() => return,
                changed = news.changed() => {
                    if changed.is_err() { return }
                    1 << failures
                }
                () = wake.notified() => 1,
            };
            // 连续编辑合成一次。接连失败时逐次加倍等待，重新连上或电脑提醒时不再等。
            tokio::select! {
                () = stop.cancelled() => return,
                () = wake.notified() => {}
                () = tokio::time::sleep(Duration::from_secs(delay)) => {}
            }
            news.borrow_and_update();
            let Some(host) = weak.upgrade() else { return };
            let confirm = host.direct.asked.swap(false, Ordering::AcqRel);
            if !confirm && !host.lifePending().await {
                continue;
            }
            failures = match host.syncLife(confirm).await {
                Ok(()) => 0,
                Err(error) => {
                    // 只记类别。断线或未开启时等下一次触发，不排队重试。
                    tracing::info!(status = error.status.as_u16(), "生活直连稍后再试");
                    (failures + 1).min(8)
                }
            };
        }
    }

    /// 未开启、未绑定或未连接时不必发起。电脑一侧的变化由提醒帧和重新连接触发。
    async fn lifePending(&self) -> bool {
        let Remote::Ready { peer, .. } = self.companionState().await else {
            return false;
        };
        crate::life::sync::allowed(self.controlRoutes.control().dataDir(), &peer)
    }

    /// 留意电脑观看流里的提醒帧，原样转交界面。
    pub(super) fn listenLife(self: &Arc<Self>, response: Response) -> Response {
        let host = Arc::downgrade(self);
        let mut tail = Vec::new();
        let (parts, body) = response.into_parts();
        let frames = body.into_data_stream().inspect(move |chunk| {
            let Ok(chunk) = chunk else { return };
            // 提醒帧很短，保留上一块的结尾即可接上被拆开的帧。
            tail.extend_from_slice(chunk);
            let asked = contains(&tail, request);
            if (asked || contains(&tail, notice))
                && let Some(host) = host.upgrade()
            {
                if asked {
                    host.direct.asked.store(true, Ordering::Release);
                }
                host.direct.wake();
                tail.clear();
            }
            let keep = tail.len().saturating_sub(64);
            tail.drain(..keep);
        });
        Response::from_parts(parts, Body::from_stream(frames))
    }
}
