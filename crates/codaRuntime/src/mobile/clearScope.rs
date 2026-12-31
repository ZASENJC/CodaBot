//! 清理目标只从手机宿主的固定目录取得。预览和提交共用同一份清单及版本计算。
use super::{Progress, Ticket, stale};
use crate::{
    bot::registry::{BotRegistry, BotRegistryStore, isBotStoreId, isValidBotFile},
    continuity::{self, Binding},
    desktop::DesktopHost,
    life,
    memory::BotMemoryClear,
    turn::TurnError,
    turnError::turnError,
};
use coda_contracts::ClientClearScope;
use coda_core::{
    desktopAccount::DesktopAccountSnapshot,
    storage::{FileKind, LockKind, ScopedFiles, WriteGuard, WriteQueue},
};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(super) struct Inventory {
    pub scope: ClientClearScope,
    pub version: [u8; 32],
    lifeStamp: String,
    memories: BotMemoryClear,
    home: ScopedFiles,
    data: ScopedFiles,
    stores: Vec<String>,
    _guard: WriteGuard,
}

fn remove(files: &ScopedFiles, name: &str) -> Result<(), TurnError> {
    match files.remove(name, true) {
        Ok(()) => Ok(()),
        Err(error) if error.code() == "ENOENT" => Ok(()),
        Err(error) => Err(turnError(error)),
    }
}

// 同一文件被覆盖时，数量、文件大小和毫秒时间戳都可能没变。
fn scan(
    files: &ScopedFiles,
    root: &str,
    digest: &mut Sha256,
    mut count: impl FnMut(&str),
) -> Result<(), TurnError> {
    match files.stat(root) {
        Err(e) if e.code() == "ENOENT" => return Ok(()),
        Err(e) => return Err(turnError(e)),
        Ok(meta) if meta.kind != FileKind::Directory => return Err(stale()),
        Ok(_) => {}
    }
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        digest.update([0]);
        digest.update(dir.as_bytes());
        let mut entries = files.list(&dir).map_err(turnError)?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in entries {
            let path = format!("{dir}/{}", entry.name);
            if entry.kind == FileKind::Directory {
                dirs.push(path);
            } else {
                count(&path);
                digest.update([1]);
                digest.update(path.as_bytes());
                digest.update([0]);
                digest.update(files.sha256(&path).map_err(turnError)?);
            }
        }
    }
    Ok(())
}

/// 只读本机已有的设备确认基线，不询问电脑，也不把缺失的基线算成已同步。
fn unsynced(data: &Path, peer: &str, records: i64) -> Option<i64> {
    let bytes = life::sync::exchange(
        data,
        peer,
        life::sync::Request::Index,
        &CancellationToken::new(),
        |_| Err(stale()),
    )
    .ok()?;
    let snapshot: life::sync::Snapshot = serde_json::from_slice(&bytes).ok()?;
    let active = snapshot.records.values().filter(|row| !row.deleted);
    if i64::try_from(active.clone().count()).ok()? != records {
        return None;
    }
    let pending = active
        .filter(|row| row.confirmed.as_ref() != Some(&row.revision))
        .count();
    i64::try_from(pending).ok()
}

fn readLife(
    root: &Path,
    account: &DesktopAccountSnapshot,
    deviceId: &str,
) -> Result<life::ClearSummary, TurnError> {
    let _changes = life::sync::changes.blocking_lock();
    life::clearSummary(root, account, deviceId)
}

impl Inventory {
    pub fn read(
        host: &DesktopHost,
        account: &DesktopAccountSnapshot,
        label: String,
        device: String,
        deviceId: &str,
        lock: LockKind,
    ) -> Result<Self, TurnError> {
        let root = host.dataDir();
        let summary = readLife(root, account, deviceId)?;
        let primary = Binding::preview(root, account)?;
        let peer = primary
            .as_ref()
            .map(|id| continuity::home::peer(account, id));
        let enabled = peer.filter(|id| life::sync::allowed(root, id));
        let unsyncedRecords = match (summary.records, summary.attachments, enabled.as_deref()) {
            (Some(0), _, _) => Some(0),
            (Some(records), Some(_), Some(id)) => unsynced(root, id, records),
            _ => None,
        };
        let scopeId = Uuid::new_v4().to_string();
        let home = ScopedFiles::openUnleasedScoped(host.botsDir(), &scopeId).map_err(turnError)?;
        let data = ScopedFiles::openUnleasedScoped(root, &scopeId).map_err(turnError)?;
        // 空闲群聊也可能长期持有 Owner。预览只读，提交前释放空闲写者并阻止旧任务重开。
        if lock == LockKind::Write
            && let Some(hub) = host.existingGroupRooms()
        {
            for (file, meta) in host.botRegistry().read()?.bots {
                if meta.members.is_some() {
                    hub.evictIfIdle(&file)?;
                }
            }
        }
        // 数据目录只锁接力子树。生活快照和原件的锁由 clearSummary / clearChecked 取得。
        let guard = WriteQueue::global()
            .acquireLocal(
                &[
                    home.rootKey().clone(),
                    data.rootKey().joinParts(&["botContinuity"]),
                ],
                lock,
                true,
                Some(&scopeId),
                None,
            )
            .map_err(turnError)?;
        let registry = BotRegistryStore::load(&home)?;
        if host.hasAnyActiveRuns()
            || registry.bots.keys().any(|file| {
                host.isSessionActive(host.botsDir(), file)
                    || host.hasActiveBotThreads(host.botsDir(), file)
            })
        {
            return Err(TurnError::busy("请先结束进行中的 Coda 回合"));
        }
        let mut stores: Vec<_> = home
            .list("")
            .map_err(turnError)?
            .into_iter()
            .filter(|entry| entry.kind == FileKind::Directory && isBotStoreId(&entry.name))
            .map(|entry| entry.name)
            .collect();
        stores.sort();
        let mut scope = ClientClearScope {
            account: label,
            device,
            primary,
            life_sync: enabled.is_some(),
            cloud_settings: summary.cloud.settings,
            unsynced_cloud_items: summary.cloud.pending,
            records: summary.records,
            ledger_records: summary.ledger,
            attachments: summary.attachments,
            categories: summary.categories,
            preferences: summary.preferences,
            feedback: summary.feedback,
            undo_records: summary.undo,
            wallets: summary.wallets,
            wallet_versions: summary.walletVersions,
            wallet_links: summary.walletLinks,
            unsynced_records: unsyncedRecords,
            private_stores: stores.len() as i64,
            private_memories: 0,
            roles: registry.bots.len() as i64,
            sessions: 0,
            chat_attachments: 0,
            bindings: 0,
            cursors: 0,
        };
        let mut digest = Sha256::new();
        digest.update(serde_json::to_vec(&registry).map_err(turnError)?);
        let mut targets: Vec<_> = registry.bots.keys().cloned().collect();
        scan(&home, ".agent", &mut digest, |path| {
            if path.starts_with(".agent/sessions/") && path.ends_with(".jsonl") {
                scope.sessions += 1;
                if let Some(file) = path
                    .strip_prefix(".agent/sessions/")
                    .filter(|file| isValidBotFile(file))
                {
                    targets.push(file.to_owned());
                }
            } else if path.starts_with(".agent/attachments/") {
                scope.chat_attachments += 1;
            }
        })?;
        for dir in &stores {
            scan(&home, dir, &mut digest, |_| {})?;
        }
        scan(&home, "assets/chat", &mut digest, |_| {
            scope.chat_attachments += 1
        })?;
        scan(&data, "botContinuity", &mut digest, |path| {
            if path.starts_with("botContinuity/primary") {
                scope.bindings += 1;
            }
            if path.starts_with("botContinuity/sync") && path.ends_with(".json") {
                scope.cursors += 1;
            }
        })?;
        let lifeStamp = summary.stamp;
        let memories = host
            .memory()
            .previewBotMemoryClear(&targets, &stores)
            .map_err(turnError)?;
        scope.private_memories = memories.count;
        digest.update(memories.version);
        digest.update(serde_json::to_vec(&(&scope, &lifeStamp)).map_err(turnError)?);
        Ok(Self {
            home,
            data,
            stores,
            scope,
            lifeStamp,
            memories,
            version: digest.finalize().into(),
            _guard: guard,
        })
    }

    pub fn clear(
        self,
        host: &DesktopHost,
        ticket: &Ticket,
        authorize: impl Fn() -> Result<(), TurnError>,
    ) -> Result<(), TurnError> {
        // 第一项删除由生活库在自己的写锁内复核。随后先撤掉绑定，再移除会话，绝不写远端删除标记。
        let root = host.dataDir();
        let memories = host
            .memory()
            .lockBotMemoryClear(&self.memories)
            .map_err(turnError)?;
        life::clearChecked(
            root,
            &self.lifeStamp,
            &ticket.account,
            &ticket.device,
            |db| Progress::Records.record(db, &ticket.id),
            &authorize,
        )?;
        Progress::Life.save(root)?;
        authorize()?;
        host.continuityIndex.clear();
        remove(&self.data, "botContinuity")?;
        Progress::Relay.save(root)?;
        authorize()?;
        memories.clear(|| authorize().is_ok()).map_err(turnError)?;
        Progress::Memories.save(root)?;
        authorize()?;
        remove(&self.home, ".agent")?;
        for dir in &self.stores {
            authorize()?;
            remove(&self.home, dir)?;
        }
        authorize()?;
        BotRegistryStore::save(host.botsDir(), &self.home, &BotRegistry::default())?;
        Progress::Chats.save(root)?;
        authorize()?;
        remove(&self.home, "assets/chat")?;
        Progress::Attachments.save(root)
    }
}
