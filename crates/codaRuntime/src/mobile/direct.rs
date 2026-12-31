//! 手机协调生活直连。本机或电脑有变化、重新连上、本人点了立即同步时才运行，不做定时全量核对。
use super::{
    MobileHost,
    companion::{Connection, Remote},
    pairing::Checking,
    secure::Secure,
};
use crate::{
    continuity,
    life::{cloud::direct, frame, sync},
    routes::{DirectAction, DirectView},
    turn::TurnError,
};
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
    /// 电脑不认本机的公钥，或拿不出核对过的私钥。重新核对前不再当作已核对。
    refused: AtomicBool,
    changed: extern "C" fn(),
}

impl Direct {
    pub fn new(changed: extern "C" fn()) -> Self {
        Self {
            wake: Arc::default(),
            asked: AtomicBool::new(false),
            running: tokio::sync::Mutex::new(()),
            refused: AtomicBool::new(false),
            changed,
        }
    }

    /// 电脑连上后核对一次进度。
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// 本人刚在手机上确认了电脑的公钥。
    pub fn trusted(&self) {
        self.refused.store(false, Ordering::Release);
        self.wake();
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
        let Remote::Ready { connection, peer } = self.companionState().await else {
            return Err(TurnError::busy("电脑没有连接，连上后会自动同步"));
        };
        let control = self.controlRoutes.control();
        let written = direct::subscribe();
        let mut active = control.lifeActive.subscribe();
        let rules = control.cloudHost(control.lifeActive.subscribe())?;
        let work = self.exchangeLife(&connection, &peer, rules, confirm);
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

    /// 没有互相核对过公钥时不发送任何生活数据，也不退回未加密的请求。
    async fn exchangeLife(
        &self,
        connection: &Connection<'_>,
        peer: &str,
        rules: crate::life::cloud::Host,
        confirm: bool,
    ) -> Result<(), TurnError> {
        if self.checkingWith(connection) {
            // 手机点过一致就离开了核对页面，电脑随后才确认的，在这里接上。
            let _pairing = self.companion.pairing.lock().await;
            let pairing = self.unticketed(connection.account.clone(), connection.device());
            let name = super::platform::companionName;
            self.advanceCheck(&pairing, name, false, false).await?;
        }
        let key = self
            .signer
            .key(&self.remoteClient, &connection.account, connection.device())
            .await?;
        let host = key
            .trusted()
            .await
            .map_err(|_| TurnError::busy("无法读取核对记录，请解锁后重试"))?
            .ok_or_else(|| TurnError::busy("请先核对这台电脑，再同步生活数据"))?;
        let result = match Secure::open(connection, &key, &host).await {
            Ok(link) => {
                self.direct.refused.store(false, Ordering::Release);
                sync::outdated(peer, false);
                continuity::synchronizeLife(peer, &link, rules, confirm).await
            }
            Err(error) => Err(error),
        };
        match result.as_ref().err().and_then(|error| error.code.as_deref()) {
            Some(sync::unverified) => self.direct.refused.store(true, Ordering::Release),
            Some(frame::incompatible) => {
                sync::outdated(peer, true);
                return Err(TurnError::busy("请升级电脑上的 Coda 后继续同步"));
            }
            _ => {}
        }
        result
    }

    /// 生活页面的直连操作。
    pub(super) async fn runDirect(
        self: &Arc<Self>,
        action: DirectAction,
    ) -> Result<DirectView, TurnError> {
        let (account, device) = self
            .primary()
            .await
            .ok_or_else(|| TurnError::bad("请先绑定主工作机"))?;
        let peer = continuity::home::peer(&account, &device);
        let connection = self.unticketed(account, &device);
        let name = super::platform::companionName;
        match action {
            DirectAction::View => {}
            DirectAction::Sync => self.syncLife(true).await?,
            DirectAction::Check { restart } => {
                let _pairing = self.companion.pairing.lock().await;
                // 只是询问进度时，过期的核对不自动重来。
                if restart || self.checkingWith(&connection) {
                    let outcome = self.advanceCheck(&connection, name, false, restart).await?;
                    sync::outdated(&peer, outcome.is_none());
                }
            }
            DirectAction::Accept { code } => {
                let _pairing = self.companion.pairing.lock().await;
                self.acceptCheck(&connection, &code).await?;
            }
            DirectAction::Abandon => {
                let _pairing = self.companion.pairing.lock().await;
                self.abandonCheck(&connection, name).await;
            }
        }
        let key = self.signer.key(&self.remoteClient, &connection.account, &device).await?;
        let verified = !self.direct.refused.load(Ordering::Acquire)
            && key.trusted().await.is_ok_and(|host| host.is_some());
        let checking = self.companion.checking.lock();
        let checking = checking.as_ref().filter(|checking| checking.belongs(&connection));
        Ok(DirectView {
            verified,
            code: checking.and_then(Checking::code).map(str::to_owned),
            waiting: checking.is_some_and(Checking::waiting),
        })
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
