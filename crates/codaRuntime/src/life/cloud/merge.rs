//! 每轮重扫远端有序索引。只交换修订变化的记录，缺项不推导为删除。
use super::{
    Item, LifeCloudScope, Result, TurnError,
    channel::Channel,
    cloudData,
    database::error,
    enabled, hash, invalidated, serviceError,
    storage::{self, State, transaction},
};
use axum::http::StatusCode;
use coda_core::storage::ScopedFiles;
use rusqlite::{Connection, params};
use std::collections::{BTreeMap, BTreeSet};

type Index = BTreeMap<String, Item>;

struct Baseline {
    local: String,
    remote: String,
    conflict: bool,
}

struct Inventory {
    local: Index,
    remote: Index,
    versions: BTreeMap<String, Baseline>,
    serial: i64,
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Skip,
    Put,
    Apply,
    Compare,
}

impl Inventory {
    async fn load(channel: &Channel, scope: &'static str, preview: bool) -> Result<Self> {
        let remote = channel.list(scope).await?;
        let current = channel.clone();
        transaction(channel, move |db, files| {
            current.expect(db)?;
            current.check()?;
            let local = cloudData::list(db, files, &current.settings, scope, preview)?;
            let mut versions = BTreeMap::new();
            let mut stmt = db.prepare(
                "select id,localRevision,remoteRevision,0 from lifeCloudVersions where owner=?1 and scope=?2
                 union all select id,localRevision,remoteRevision,1 from lifeCloudConflicts where owner=?1 and scope=?2",
            ).map_err(error)?;
            let mut rows = stmt.query(params![current.owner, scope]).map_err(error)?;
            while let Some(row) = rows.next().map_err(error)? {
                let id: String = row.get(0).map_err(error)?;
                if !cloudData::accepts(&current.settings, scope, &id) {
                    continue;
                }
                versions.insert(id, Baseline {
                    local: row.get(1).map_err(error)?,
                    remote: row.get(2).map_err(error)?,
                    conflict: row.get(3).map_err(error)?,
                });
            }
            Ok(Self { local, remote, versions, serial: storage::serial(db)? })
        }).await
    }

    fn action(&self, id: &str) -> Action {
        let base = self.versions.get(id);
        let (Some(local), Some(remote)) = (self.local.get(id), self.remote.get(id)) else {
            if base.is_some_and(|v| v.conflict) {
                return Action::Skip;
            }
            return if self.local.contains_key(id) {
                Action::Put
            } else {
                Action::Apply
            };
        };
        let Some(base) = base else {
            return Action::Compare;
        };
        let sameLocal = local.revision == base.local;
        let sameRemote = remote.revision == base.remote;
        if sameLocal && sameRemote {
            return Action::Skip;
        }
        if base.conflict || local.revision == remote.revision {
            return Action::Compare;
        }
        if sameRemote {
            Action::Put
        } else if sameLocal {
            Action::Apply
        } else {
            Action::Compare
        }
    }

    fn summary(&self, scope: &str) -> LifeCloudScope {
        let mut details = BTreeSet::new();
        let mut pending = 0;
        let mut downloads = 0;
        let mut bytes = 0;
        for item in self.local.values() {
            if scope != "attachments" {
                details.extend(item.details.iter().cloned());
            }
            if self.action(&item.id) == Action::Put {
                pending += 1;
                bytes += item.size;
            }
        }
        for item in self.remote.values() {
            if matches!(self.action(&item.id), Action::Apply | Action::Compare) {
                downloads += 1;
                bytes += item.size;
            }
        }
        let localDeleted = self.local.values().filter(|i| i.deleted).count();
        let remoteDeleted = self.remote.values().filter(|i| i.deleted).count();
        let mut lines = vec![format!("待上传 {pending} 项，待下载或核对 {downloads} 项")];
        if scope == "attachments" {
            let localBytes: i64 = self.local.values().map(|item| item.size).sum();
            let remoteBytes: i64 = self.remote.values().map(|item| item.size).sum();
            lines.push(format!(
                "原件合计本机 {localBytes} 字节、云端 {remoteBytes} 字节"
            ));
        }
        if localDeleted + remoteDeleted > 0 {
            lines.push(format!(
                "删除标记另有本机 {localDeleted} 项、云端 {remoteDeleted} 项"
            ));
        }
        lines.extend(details);
        LifeCloudScope {
            scope: scope.to_owned(),
            local_count: (self.local.len() - localDeleted) as i64,
            remote_count: (self.remote.len() - remoteDeleted) as i64,
            bytes,
            details: lines,
        }
    }
}

pub(super) struct Review {
    pub scopes: Vec<LifeCloudScope>,
    pub serial: i64,
    pub digest: String,
}

pub(super) async fn review(channel: &Channel) -> Result<Review> {
    let mut scopes = Vec::new();
    let mut revisions = Vec::new();
    let mut serial = None;
    for scope in enabled(&channel.settings) {
        let inventory = Inventory::load(channel, scope, true).await?;
        if serial
            .replace(inventory.serial)
            .is_some_and(|s| s != inventory.serial)
        {
            return Err(invalidated());
        }
        revisions.push(hash(&(&inventory.local, &inventory.remote))?);
        scopes.push(inventory.summary(scope));
    }
    channel.confirm().await?;
    let digest = hash(&(
        &channel.owner,
        &channel.account.session,
        &channel.settings,
        &channel.generation,
        serial,
        revisions,
        &scopes,
    ))?;
    Ok(Review {
        scopes,
        serial: serial.ok_or_else(invalidated)?,
        digest,
    })
}

/// 切换前只查看旧渠道已有的本机基线，不再请求旧渠道。
pub(super) fn pending(db: &Connection, files: &ScopedFiles, state: &State) -> Result<usize> {
    let mut count = 0;
    let mut stmt = db
        .prepare("SELECT id,localRevision FROM lifeCloudVersions WHERE owner=? AND scope=?")
        .map_err(error)?;
    for scope in enabled(&state.settings) {
        let mut local = cloudData::list(db, files, &state.settings, scope, false)?;
        let mut rows = stmt.query(params![state.owner, scope]).map_err(error)?;
        while let Some(row) = rows.next().map_err(error)? {
            let id: String = row.get(0).map_err(error)?;
            let revision: String = row.get(1).map_err(error)?;
            if local.get(&id).is_some_and(|item| item.revision == revision) {
                local.remove(&id);
            }
        }
        count += local.len();
    }
    Ok(count)
}

pub(super) fn verify(db: &Connection, channel: &Channel, serial: i64) -> Result<()> {
    channel.expect(db)?;
    if storage::serial(db)? != serial {
        return Err(TurnError::busy("本机生活记录已变化，请重新同步"));
    }
    channel.check()
}

async fn readLocal(
    channel: &Channel,
    scope: &'static str,
    item: &Item,
    serial: i64,
) -> Result<Option<Vec<u8>>> {
    let current = channel.clone();
    let item = item.clone();
    transaction(channel, move |db, files| {
        verify(db, &current, serial)?;
        cloudData::read(db, files, &current.settings, scope, &item)
    })
    .await
}

pub(super) fn confirm(
    db: &Connection,
    channel: &str,
    owner: &str,
    scope: &str,
    local: &Item,
    remote: &Item,
) -> Result<()> {
    db.execute(
        "insert or replace into lifeCloudVersions values(?,?,?,?,?)",
        params![owner, scope, local.id, local.revision, remote.revision],
    )
    .map_err(error)?;
    let resolved = db
        .execute(
            "delete from lifeCloudConflicts where owner=? and scope=? and id=?",
            params![owner, scope, local.id],
        )
        .map_err(error)?;
    if resolved != 0 {
        cloudData::conflict(db, owner, scope, &local.id, false)?;
        storage::touch(db, Some(channel))?;
    }
    Ok(())
}

async fn upload(
    channel: &Channel,
    scope: &'static str,
    local: &Item,
    remote: Option<&Item>,
    serial: i64,
) -> Result<()> {
    let bytes = readLocal(channel, scope, local, serial).await?;
    let accepted = channel.put(scope, local, remote, bytes.as_deref()).await?;
    channel.confirm().await?;
    let sent = local.clone();
    storage::write(channel, move |db, _, current| {
        // 网络等待期间的新编辑保留为下一轮差量，只确认实际送达的旧修订。
        current.expect(db)?;
        current.check()?;
        confirm(db, &current.slot, &current.owner, scope, &sent, &accepted)
    })
    .await
}

/// 返回空表示这项依赖的内容还没到位，不登记基线，留待以后再取。
async fn download(
    channel: &Channel,
    scope: &'static str,
    remote: &Item,
    serial: i64,
) -> Result<Option<i64>> {
    let bytes = channel.read(scope, remote).await?;
    channel.confirm().await?;
    let item = remote.clone();
    let serial = storage::write(channel, move |db, files, current| {
        verify(db, current, serial)?;
        if !cloudData::ready(db, &item, bytes.as_deref())? {
            return Ok(None);
        }
        let derived =
            cloudData::apply(db, files, &current.settings, scope, &item, bytes.as_deref())?;
        storage::touch(db, (!derived).then_some(current.slot.as_str()))?;
        confirm(db, &current.slot, &current.owner, scope, &item, &item)?;
        current.check()?;
        storage::serial(db).map(Some)
    })
    .await?;
    if serial.is_some() {
        super::super::remindersChanged.notify_one();
    }
    Ok(serial)
}

/// 两端均修改或首次遇到相同 ID 时按实际字节核对。保留两个版本，直到双方内容一致。
async fn compare(
    channel: &Channel,
    scope: &'static str,
    local: &Item,
    remote: &Item,
    serial: i64,
) -> Result<i64> {
    let localBytes = readLocal(channel, scope, local, serial).await?;
    let remoteBytes = channel.read(scope, remote).await?;
    channel.confirm().await?;
    let local = local.clone();
    let remote = remote.clone();
    storage::write(channel, move |db, _, current| {
        verify(db, current, serial)?;
        if localBytes == remoteBytes {
            confirm(db, &current.slot, &current.owner, scope, &local, &remote)?;
            current.check()?;
            return storage::serial(db);
        }
        db.execute(
            "delete from lifeCloudVersions where owner=? and scope=? and id=?",
            params![current.owner, scope, local.id],
        )
        .map_err(error)?;
        db.execute(
            "insert or replace into lifeCloudConflicts values(?,?,?,?,?,?,?)",
            params![
                current.owner,
                scope,
                local.id,
                local.revision,
                remote.revision,
                localBytes,
                remoteBytes
            ],
        )
        .map_err(error)?;
        cloudData::conflict(db, &current.owner, scope, &local.id, true)?;
        storage::touch(db, Some(&current.slot))?;
        current.check()?;
        storage::serial(db)
    })
    .await
}

/// 首次直连时两端多数内容相同。修订即正文摘要的直接登记基线，不逐项取回正文。
async fn settle(channel: &Channel, scope: &'static str, index: &mut Inventory) -> Result<()> {
    let same: Vec<_> = index
        .local
        .values()
        .filter_map(|local| {
            let remote = index.remote.get(&local.id)?;
            (index.action(&local.id) == Action::Compare
                && (local.deleted && remote.deleted
                    || local.sameVersion(remote) && cloudData::hex(&local.revision)))
            .then(|| (local.clone(), remote.clone()))
        })
        .collect();
    if same.is_empty() {
        return Ok(());
    }
    for (local, remote) in &same {
        index.versions.insert(
            local.id.clone(),
            Baseline {
                local: local.revision.clone(),
                remote: remote.revision.clone(),
                conflict: false,
            },
        );
    }
    let serial = index.serial;
    index.serial = storage::write(channel, move |db, _, current| {
        verify(db, current, serial)?;
        for (local, remote) in &same {
            confirm(db, &current.slot, &current.owner, scope, local, remote)?;
        }
        storage::serial(db)
    })
    .await?;
    Ok(())
}

async fn merge(
    channel: &Channel,
    scope: &'static str,
    afterConflict: bool,
) -> Result<LifeCloudScope> {
    let mut index = Inventory::load(channel, scope, false).await?;
    if channel.trusted() {
        settle(channel, scope, &mut index).await?;
    }
    let mut serial = index.serial;
    let mut summary = index.summary(scope);
    summary.details.clear();
    for (id, local) in &index.local {
        if cloudData::isFile(id) {
            continue;
        }
        let remote = index.remote.get(id);
        match index.action(id) {
            Action::Put => {
                let result = upload(channel, scope, local, remote, serial).await;
                if afterConflict
                    && result
                        .as_ref()
                        .is_err_and(|e| e.status == StatusCode::CONFLICT)
                    && let Some(remote) = remote
                {
                    serial = compare(channel, scope, local, remote, serial).await?;
                } else {
                    result?;
                    if let Some(old) = remote {
                        summary.remote_count -= i64::from(!old.deleted);
                    }
                    summary.remote_count += i64::from(!local.deleted);
                }
            }
            Action::Compare => {
                serial = compare(
                    channel,
                    scope,
                    local,
                    remote.ok_or_else(serviceError)?,
                    serial,
                )
                .await?;
            }
            Action::Apply | Action::Skip => {}
        }
    }
    for (id, remote) in &index.remote {
        if !cloudData::isFile(id) && index.action(id) == Action::Apply {
            let Some(next) = download(channel, scope, remote, serial).await? else {
                continue;
            };
            serial = next;
            if let Some(old) = index.local.get(id) {
                summary.local_count -= i64::from(!old.deleted);
            }
            summary.local_count += i64::from(!remote.deleted);
        }
    }
    if scope == "attachments" {
        mergeFiles(channel, &index, serial, &mut summary).await?;
    }
    Ok(summary)
}

// 原件由关联决定。先合并关联，再按已确认的关联重新取一次本机索引。
// 关联冲突时双方原件各自保留，等本人选定版本后再补传对应字节。
async fn mergeFiles(
    channel: &Channel,
    index: &Inventory,
    mut serial: i64,
    summary: &mut LifeCloudScope,
) -> Result<()> {
    let scope = "attachments";
    let current = channel.clone();
    let refresh = serial != index.serial;
    let (updated, sources) = transaction(channel, move |db, files| {
        verify(db, &current, serial)?;
        let sources = cloudData::fileSources(db, &current.owner)?;
        let updated = refresh
            .then(|| cloudData::list(db, files, &current.settings, scope, false))
            .transpose()?;
        Ok((updated, sources))
    })
    .await?;
    let local = updated.as_ref().unwrap_or(&index.local);
    summary.local_count = local.values().filter(|item| !item.deleted).count() as i64;
    let mut waiting = false;
    for (id, source) in sources {
        let remote = index.remote.get(&id);
        if let Some(item) = local.get(&id) {
            if let Some(remote) = remote {
                if index.versions.get(&id).is_some_and(|base| {
                    !base.conflict && base.local == item.revision && base.remote == remote.revision
                }) {
                    continue;
                }
                if item.sameVersion(remote) || item.deleted && remote.deleted {
                    serial = compare(channel, scope, item, remote, serial).await?;
                    continue;
                }
                // 旧渠道的覆盖写入留有随机修订。另一端已有同一原件时只对齐版本基线。
                if !cloudData::hex(&remote.revision) && remote.size == item.size
                    && let Some(hash) = source.digest.as_ref()
                    && let Some(bytes) = channel.read(scope, remote).await?
                    && cloudData::digest(&bytes) == *hash
                {
                    channel.confirm().await?;
                    let item = item.clone();
                    let remote = remote.clone();
                    storage::write(channel, move |db, _, current| {
                        verify(db, current, serial)?;
                        confirm(db, &current.slot, &current.owner, scope, &item, &remote)
                    }).await?;
                    continue;
                }
            }
            // 分页期间关联和文件可能已由其他设备一起换新。先核对关联，再按文件版本条件写入。
            channel.ensureRevision(scope, &source.reference).await?;
            upload(channel, scope, item, remote, serial).await?;
            summary.remote_count += i64::from(!item.deleted)
                - i64::from(remote.is_some_and(|old| !old.deleted));
        } else if let Some(remote) = remote.filter(|item| !item.deleted)
            && source.digest.as_ref().is_some_and(|hash| {
                !cloudData::hex(&remote.revision) || *hash == remote.revision
            })
        {
            serial = download(channel, scope, remote, serial).await?.ok_or_else(invalidated)?;
            summary.local_count += 1;
        } else {
            waiting = true;
        }
    }
    if waiting {
        return Err(TurnError::busy("附件原件尚未到达，请稍后重新同步"));
    }
    Ok(())
}

pub(super) async fn synchronize(channel: &Channel) -> Result<Vec<LifeCloudScope>> {
    let mut scopes = Vec::new();
    let mut failure = None;
    for scope in enabled(&channel.settings) {
        let mut result = merge(channel, scope, false).await;
        if result
            .as_ref()
            .is_err_and(|e| e.status == StatusCode::CONFLICT)
        {
            channel.confirm().await?;
            result = merge(channel, scope, true).await;
        }
        match result {
            Ok(summary) => scopes.push(summary),
            Err(err)
                if matches!(err.status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) =>
            {
                return Err(err);
            }
            Err(err) => failure = Some(err),
        }
    }
    channel.confirm().await?;
    match failure {
        Some(error) => Err(error),
        None => Ok(scopes),
    }
}
