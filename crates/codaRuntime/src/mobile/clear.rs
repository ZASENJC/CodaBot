//! iOS 本机退出清理。只持久化已完成的步骤，授权随前台会话失效。
#[path = "clearScope.rs"]
mod scope;

use super::MobileHost;
use crate::{
    continuity, life,
    routes::{Fail, unavailable},
    turn::TurnError,
    turnError::turnError,
};
use coda_contracts::{ClientClearRequest, ClientClearResult};
use coda_core::{desktopAccount::DesktopAccountSnapshot, storage::LockKind};
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{OwnedRwLockReadGuard, OwnedRwLockWriteGuard};
use uuid::Uuid;

const lifetime: Duration = Duration::from_secs(120);
const steps: [&str; 9] = [
    "生活记录与偏好",
    "旧快照与生活原件",
    "接力绑定与同步游标",
    "角色私有记忆与提取游标",
    "会话与 Bot 私有数据",
    "聊天附件",
    "共享队列与组件汇总",
    "生活通知",
    "退出登录",
];

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Progress {
    Records,
    Life,
    Relay,
    Memories,
    Chats,
    Attachments,
    Queue,
    Notifications,
}

impl Progress {
    fn read(root: &Path, operation: Option<&str>) -> Result<Option<Self>, TurnError> {
        let (db, _access) = crate::memory::personalConnection(root).map_err(turnError)?;
        let present: bool = db.query_row(
            "select exists(select 1 from sqlite_master where type='table' and name='localHistoryClear')",
            [], |row| row.get(0),
        ).map_err(turnError)?;
        if !present {
            return Ok(None);
        }
        let step: Option<String> = db
            .query_row(
                "select progress from localHistoryClear where singleton=1 and (?1 is null or operation=?1)",
                [operation],
                |row| row.get(0),
            )
            .optional()
            .map_err(turnError)?;
        step.map(|value| serde_json::from_str(&value).map_err(turnError))
            .transpose()
    }

    // 首步与账本删除同步提交，失败或中断时不会凭空留下暂停标记。
    fn record(self, db: &Connection, operation: &str) -> Result<(), TurnError> {
        db.execute_batch(
            "create table if not exists localHistoryClear (
            singleton integer primary key check(singleton=1), progress text not null, operation text not null
        )",
        )
        .map_err(turnError)?;
        db.execute(
            "insert or replace into localHistoryClear values(1,?,?)",
            [
                serde_json::to_string(&self).map_err(turnError)?.as_str(),
                operation,
            ],
        )
        .map_err(turnError)?;
        Ok(())
    }

    fn save(self, root: &Path) -> Result<(), TurnError> {
        let (db, _access) = crate::memory::personalConnection(root).map_err(turnError)?;
        db.execute(
            "update localHistoryClear set progress=? where singleton=1",
            [serde_json::to_string(&self).map_err(turnError)?],
        )
        .map_err(turnError)?;
        Ok(())
    }

    fn result(progress: Option<Self>) -> ClientClearResult {
        let (completed, pending) = match progress {
            Some(step) => steps.split_at(step as usize + 1),
            None => (&steps[..0], &steps[..0]),
        };
        ClientClearResult {
            completed: completed.iter().map(|s| s.to_string()).collect(),
            pending: pending.iter().map(|s| s.to_string()).collect(),
            scope: None,
            ticket: None,
        }
    }
}

fn stale() -> TurnError {
    TurnError::busy("确认已失效或范围有变化，请重新预览本机清理范围")
}

struct Ticket {
    id: String,
    next: &'static str,
    issued: Instant,
    revision: i64,
    account: DesktopAccountSnapshot,
    label: String,
    device: String,
    version: [u8; 32],
    nativeStamp: String,
    // 保持写侧直到 UIKit 完成共享目录、系统通知并请求退出。
    exclusive: Option<OwnedRwLockWriteGuard<()>>,
}

impl Ticket {
    fn check(&self, host: &MobileHost) -> Result<(), TurnError> {
        if self.issued.elapsed() >= lifetime
            || *host.lifecycle.state.lock() != (self.revision, true)
            || self.device != host.remoteClient.localDeviceId
            || host.remoteClient.isSwitching()
        {
            return Err(stale());
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct HistoryClear {
    serial: tokio::sync::Mutex<()>,
    ticket: Mutex<Option<Ticket>>,
    paused: AtomicBool,
}

impl HistoryClear {
    pub fn interrupt(&self) {
        self.ticket.lock().take();
    }

    pub fn expire(&self) {
        let mut ticket = self.ticket.lock();
        if ticket
            .as_ref()
            .is_some_and(|t| t.issued.elapsed() >= lifetime)
        {
            ticket.take();
        }
    }

    pub fn restore(&self, data: &Path) {
        let pending = matches!(
            Progress::read(data, None),
            Ok(Some(Progress::Records | Progress::Life)) | Err(_)
        );
        self.paused.store(pending, Ordering::Release);
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn take(&self, id: &str) -> Result<Ticket, TurnError> {
        self.ticket.lock().take_if(|t| t.id == id).ok_or_else(stale)
    }
}

impl MobileHost {
    pub(super) fn admitLifeSync(&self) -> Option<OwnedRwLockReadGuard<()>> {
        let _serial = self.historyClear.serial.try_lock().ok()?;
        self.historyClear.expire();
        if !self.lifecycle.acceptingWork()
            || self.historyClear.paused()
            || self.historyClear.ticket.lock().is_some()
        {
            return None;
        }
        self.historyGate.clone().try_read_owned().ok()
    }

    fn issue(
        &self,
        mut ticket: Ticket,
        next: &'static str,
        mut response: ClientClearResult,
    ) -> Result<ClientClearResult, Fail> {
        let mut slot = self.historyClear.ticket.lock();
        if ticket.exclusive.is_some() {
            // 最终确认已经消费。后续回执从签发起单独计时。
            ticket.issued = Instant::now();
        }
        ticket.check(self)?;
        ticket.id = Uuid::new_v4().to_string();
        ticket.next = next;
        response.ticket = Some(ticket.id.clone());
        *slot = Some(ticket);
        Ok(response)
    }

    async fn inventory(
        &self,
        account: DesktopAccountSnapshot,
        label: String,
        lock: LockKind,
    ) -> Result<scope::Inventory, Fail> {
        let host = self.controlRoutes.control().botHost();
        let deviceId = self.remoteClient.localDeviceId.clone();
        let device = format!(
            "{} · {}",
            self.remoteClient.deviceName.as_deref().unwrap_or("iOS"),
            &deviceId[..8],
        );
        tokio::task::spawn_blocking(move || {
            scope::Inventory::read(&host, &account, label, device, &deviceId, lock)
        })
        .await
        .map_err(|_| unavailable())?
        .map_err(Fail::from)
    }

    async fn commitHistory(
        self: &Arc<Self>,
        mut ticket: Ticket,
    ) -> Result<ClientClearResult, Fail> {
        ticket.exclusive = Some(
            self.historyGate
                .clone()
                .try_write_owned()
                .map_err(|_| TurnError::busy("本机写入或接力尚未结束，请稍后重新预览"))?,
        );
        // 排队中的云同步尚未占用读侧，清理开始即丢弃这批唤醒。
        self.controlRoutes.control().lifeActive.send_modify(|_| {});
        let _sync = continuity::syncLock().lock().await;
        // 被取消的同步可能已释放协调锁，但最后一次分片写入仍在阻塞线程上。
        let _transfer = continuity::transferWrites.lock().await;
        let account = ticket.account.clone();
        let inventory = self
            .inventory(account.clone(), ticket.label.clone(), LockKind::Write)
            .await?;
        if inventory.version != ticket.version {
            return Err(stale().into());
        }
        let _changes = life::sync::changes.lock().await;
        let mobile = Arc::clone(self);
        let result = tokio::task::spawn_blocking(move || {
            let _locks = (_sync, _transfer, _changes);
            let authority = mobile.remoteClient.account.as_ref().ok_or_else(stale)?;
            let _account = tokio::runtime::Handle::current()
                .block_on(authority.lockAccountSnapshot(&account))
                .map_err(|_| stale())?;
            let host = mobile.controlRoutes.control().botHost();
            if mobile.dispatch.turns().activeCount() != 0 || host.hasAnyActiveRuns() {
                return Err(TurnError::busy("请先结束进行中的 Coda 回合"));
            }
            ticket.check(&mobile)?;
            let cleared = inventory.clear(&host, &ticket, || ticket.check(&mobile));
            mobile.historyClear.restore(host.dataDir());
            mobile.refreshLifeActivity();
            cleared?;
            mobile.companion.clear();
            mobile.companion.cache.clear();
            mobile.signer.clear();
            Ok(ticket)
        })
        .await;
        let ticket = result.map_err(|_| unavailable())??;
        self.issue(
            ticket,
            "queue",
            Progress::result(Some(Progress::Attachments)),
        )
    }

    pub(crate) async fn clearLocalHistory(
        self: &Arc<Self>,
        request: ClientClearRequest,
    ) -> Result<ClientClearResult, Fail> {
        let _serial = self.historyClear.serial.lock().await;
        self.historyClear.expire();
        let control = self.controlRoutes.control();
        let data = control.dataDir();
        let action = request.action.as_str();
        if action == "cancel" {
            let id = request.ticket.as_deref().ok_or_else(stale)?;
            self.historyClear.take(id)?;
            self.direct.wake();
            return Ok(Progress::result(None));
        }
        if request.ticket.is_none()
            && (!self.lifecycle.acceptingWork() || self.remoteClient.isSwitching())
        {
            return Err(stale().into());
        }
        if action == "status" && request.native_stamp.is_none() {
            // 只有已消费的最终确认票据能查到对应进度。迟到的旧回执不能清空新草稿。
            if let Some(id) = request.ticket.as_deref()
                && Progress::read(data, Some(id))?.is_some()
            {
                self.historyClear
                    .ticket
                    .lock()
                    .take_if(|t| t.next == "queue");
            }
            let _admission = self.historyGate.try_read().map_err(|_| stale())?;
            return Ok(Progress::result(Progress::read(
                data,
                request.ticket.as_deref(),
            )?));
        }

        let authority = self.remoteClient.account.as_ref().ok_or_else(unavailable)?;
        if action == "preview" && request.ticket.is_none() {
            let nativeStamp = request
                .native_stamp
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| TurnError::bad("无法核对本机待清理内容"))?;
            let _admission = self.historyGate.try_read().map_err(|_| stale())?;
            self.historyClear.interrupt();
            // 预览期间让已启动的自动同步收尾，避免长传输占住最终确认的读侧。
            control.lifeActive.send_modify(|_| {});
            let revision = self.lifecycle.state.lock().0;
            let current = authority
                .currentAccount()
                .await
                .map_err(|_| unavailable())?;
            let account = current.snapshot.ok_or_else(stale)?;
            let user = current.user.ok_or_else(stale)?;
            let label = format!(
                "{} · {} · {}",
                user.displayName,
                user.username,
                account.tenant.asStr()
            );
            let _sync = continuity::syncLock().lock().await;
            let _transfer = continuity::transferWrites.lock().await;
            let inventory = self
                .inventory(account.clone(), label.clone(), LockKind::Read)
                .await?;
            let mut result = Progress::result(Progress::read(data, None)?);
            // 读取清单和原件可能耗时，返回授权范围前再次核对本机登录。
            if !authority.lifeSessionCurrent(&account) {
                return Err(stale().into());
            }
            result.scope = Some(inventory.scope);
            let ticket = Ticket {
                id: String::new(),
                next: "confirm",
                issued: Instant::now(),
                revision,
                account,
                label,
                device: self.remoteClient.localDeviceId.clone(),
                version: inventory.version,
                nativeStamp,
                exclusive: None,
            };
            return self.issue(ticket, "confirm", result);
        }

        // 先消费，再核对状态。任何失败都必须重新预览，旧请求不能驱动下一步。
        let ticket = self
            .historyClear
            .take(request.ticket.as_deref().ok_or_else(stale)?)?;
        ticket.check(self)?;
        if action != ticket.next || request.native_stamp.as_ref() != Some(&ticket.nativeStamp) {
            return Err(stale().into());
        }
        authority
            .assertAccountSnapshot(&ticket.account)
            .await
            .map_err(|_| stale())?;
        match action {
            "confirm" => self.issue(ticket, "commit", Progress::result(None)),
            "commit" => self.commitHistory(ticket).await,
            "queue" => {
                Progress::Queue.save(data)?;
                self.issue(ticket, "finish", Progress::result(Some(Progress::Queue)))
            }
            "finish" => {
                Progress::Notifications.save(data)?;
                control.logoutAccount(Some(&ticket.account)).await?;
                let (db, _access) = crate::memory::personalConnection(data).map_err(turnError)?;
                db.execute("delete from localHistoryClear", [])
                    .map_err(turnError)?;
                Ok(Progress::result(None))
            }
            _ => Err(stale().into()),
        }
    }
}
