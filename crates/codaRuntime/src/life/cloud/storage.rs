//! 与生活业务共用事务和写队列。授权按登录会话隔离，已合并的版本按 iCloud 账户隔离。
use super::{
    Account, Activity, Channel, Host, LifeCloudScope, LifeCloudSettings, Result, TurnError,
    cloudData, database, disabled, enabled, hash, invalidated, newId, revoked, serviceError, wake,
};
use coda_core::{desktopAccount::DesktopAccountSnapshot, storage::ScopedFiles};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio_util::sync::CancellationToken;

use database::error;

// 已移除的渠道。只用于识别旧库里的授权行。
const retired: &str = "coda";

const schema: &str = "
create table lifeCloudState (
    singleton integer primary key check(singleton=1), serial integer not null, state text not null
);
create table lifeCloudVersions (
    owner text not null, scope text not null, id text not null,
    localRevision text not null, remoteRevision text not null,
    primary key(owner,scope,id)
) without rowid;
create table lifeCloudConflicts (
    owner text not null, scope text not null, id text not null,
    localRevision text not null, remoteRevision text not null, localContent blob, remoteContent blob,
    primary key(owner,scope,id)
) without rowid;
create table lifeCloudRequests (id text primary key, digest text not null);
";

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Preview {
    pub tokenHash: String,
    pub owner: String,
    pub session: String,
    pub digest: String,
    pub expires: i64,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct State {
    pub generation: String,
    pub owner: String,
    pub session: String,
    pub settings: LifeCloudSettings,
    pub preview: Option<Preview>,
    pub pausedUntil: i64,
    pub lastSync: Option<i64>,
    pub warning: Option<String>,
    pub scopes: Vec<LifeCloudScope>,
}

fn installed(db: &Connection) -> Result<bool> {
    db.query_row(
        "select exists(select 1 from sqlite_master where type='table' and name='lifeCloudState')",
        [],
        |row| row.get(0),
    )
    .map_err(error)
}

impl State {
    pub fn off() -> Self {
        Self {
            generation: String::new(),
            owner: String::new(),
            session: String::new(),
            settings: disabled(),
            preview: None,
            pausedUntil: 0,
            lastSync: None,
            warning: None,
            scopes: Vec::new(),
        }
    }

    pub fn load(db: &Connection) -> Result<Self> {
        if !installed(db)? {
            return Ok(Self::off());
        }
        let raw: Option<String> = db
            .query_row(
                "select state from lifeCloudState where singleton=1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(error)?;
        let Some(value) = raw else {
            return Ok(Self::off());
        };
        let state: Self = serde_json::from_str(&value).map_err(|_| serviceError())?;
        // 只读查询可能早于生活库升级，此时也把已移除的渠道视作关闭。
        Ok(if state.settings.provider == retired {
            state.stop()
        } else {
            state
        })
    }

    /// 与 Account::open 一样绑定完整登录快照和设备。iCloud 只认该会话保存的目标摘要。
    pub(super) fn belongsTo(&self, account: &DesktopAccountSnapshot, deviceId: &str) -> Result<bool> {
        if !cloudData::uuid(&self.generation)
            || enabled(&self.settings).next().is_none()
            || self.session != hash(&serde_json::json!([account, deviceId]))?
        {
            return Ok(false);
        }
        Ok(cloudData::hex(&self.owner))
    }

    /// 仅保留本机暂停规则所需的归属摘要，关闭传输时仍需等待本人的版本选择。
    pub fn stop(self) -> Self {
        Self {
            owner: self.owner,
            ..Self::off()
        }
    }

    pub fn expect(db: &Connection, generation: &str) -> Result<Self> {
        let state = Self::load(db)?;
        if state.generation != generation {
            return Err(invalidated());
        }
        Ok(state)
    }

    pub fn store(&self, db: &Connection) -> Result<()> {
        if !installed(db)? {
            db.execute_batch(schema).map_err(error)?;
        }
        let value = serde_json::to_string(self).map_err(|_| serviceError())?;
        db.execute(
            "insert into lifeCloudState values(1,0,?) on conflict(singleton) do update set state=excluded.state",
            [value],
        ).map_err(error)?;
        Ok(())
    }

    pub fn rotate(&mut self, db: &Connection, pausedUntil: i64) -> Result<()> {
        self.generation = newId();
        self.preview = None;
        self.pausedUntil = pausedUntil;
        self.store(db)?;
        revoked.send_replace(());
        Ok(())
    }

    pub fn conflicts(&self, db: &Connection) -> Result<i64> {
        super::conflicts::count(db, self)
    }
}

/// 仅检查已有的授权行。首次启动和未开启同步的设备无需迁移账本、扫描原件或刷新投影。
pub(super) async fn inspect<T: Send + 'static>(
    host: &Host,
    operation: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
) -> Result<T> {
    let data = host.data.clone();
    let activity = host.activity.clone();
    activity.check()?;
    tokio::task::spawn_blocking(move || {
        activity.check()?;
        let (mut db, _access) =
            crate::memory::personalConnection(&data).map_err(|_| serviceError())?;
        let tx = db.transaction().map_err(error)?;
        let output = operation(&tx)?;
        activity.check()?;
        Ok(output)
    })
    .await
    .map_err(|_| serviceError())?
}

pub(super) async fn transaction<T: Send + 'static>(
    channel: &Channel,
    operation: impl FnOnce(&Connection, &ScopedFiles) -> Result<T> + Send + 'static,
) -> Result<T> {
    transact(&channel.data, false, &channel.account.activity, None, operation).await
}

pub(super) async fn update<T: Send + 'static>(
    host: &Host,
    account: Option<Account>,
    operation: impl FnOnce(&Connection, &ScopedFiles) -> Result<T> + Send + 'static,
) -> Result<T> {
    transact(&host.data, true, &host.activity, account, operation).await
}

pub(super) async fn write<T: Send + 'static>(
    channel: &Channel,
    operation: impl FnOnce(&Connection, &ScopedFiles, &Channel) -> Result<T> + Send + 'static,
) -> Result<T> {
    let current = channel.clone();
    let account = current.account.clone();
    transact(
        &channel.data,
        true,
        &channel.account.activity,
        Some(account),
        move |db, files| {
            current.check()?;
            operation(db, files, &current)
        },
    )
    .await
}

async fn transact<T: Send + 'static>(
    data: &Path,
    writing: bool,
    activity: &Activity,
    account: Option<Account>,
    operation: impl FnOnce(&Connection, &ScopedFiles) -> Result<T> + Send + 'static,
) -> Result<T> {
    let data = data.to_owned();
    let activity = activity.clone();
    // 请求被中止时，已派发的阻塞任务仍可能在等写锁。
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    tokio::task::spawn_blocking(move || {
        let check = || {
            if cancel.is_cancelled() {
                return Err(invalidated());
            }
            activity.check()
        };
        check()?;
        let mut store = database::open(&data, !writing)?;
        let (tx, files) = store.begin(!writing, None)?;
        check()?;
        let output = operation(&tx, files)?;
        // 清理流程先取账户锁再开库。这里仅尝试立即取锁，避免反向等待，持有至提交完成。
        let _account = account.as_ref().map(Account::lock).transpose()?;
        check()?;
        tx.commit().map_err(error)?;
        Ok(output)
    })
    .await
    .map_err(|_| serviceError())?
}

pub(super) fn serial(db: &Connection) -> Result<i64> {
    db.query_row(
        "select serial from lifeCloudState where singleton=1",
        [],
        |r| r.get(0),
    )
    .map_err(error)
}

pub(super) fn bump(db: &Connection) -> Result<()> {
    db.execute("update lifeCloudState set serial=serial+1", [])
        .map_err(error)?;
    Ok(())
}

pub(super) fn touch(db: &Connection) -> Result<()> {
    db.execute("update lifeState set stamp=? where singleton=1", [newId()])
        .map_err(error)?;
    bump(db)?;
    // 只传递失效信号。若当前事务回滚，订阅方也只会读到最后提交的记录。
    let _ = super::localChanges.send(());
    Ok(())
}

/// 切换账户时只切换本机规则的运行状态。旧账户的冲突副本仍由原账户持有。
pub(super) fn switchRules(db: &Connection, previous: &str, next: &str) -> Result<()> {
    let mut stmt = db
        .prepare(
            "SELECT scope,id,owner=?2 FROM lifeCloudConflicts
             WHERE owner IN (?1,?2) AND scope IN ('preferences','wallets')
             ORDER BY owner=?2",
        )
        .map_err(error)?;
    let mut rows = stmt.query(params![previous, next]).map_err(error)?;
    let mut changed = false;
    while let Some(row) = rows.next().map_err(error)? {
        let scope: String = row.get(0).map_err(error)?;
        let id: String = row.get(1).map_err(error)?;
        cloudData::conflict(db, &scope, &id, row.get(2).map_err(error)?)?;
        changed = true;
    }
    if changed {
        touch(db)?;
    }
    Ok(())
}

/// 随第 11 版升级执行一次。停用已移除的渠道并恢复被它暂停的规则，业务数据不变。
/// 渠道关闭后只剩归属摘要，分不清属于哪个渠道，此时只恢复规则并保留冲突记录，
/// 重新启用 iCloud 时由 switchRules 按记录再次暂停。
pub(crate) fn retire(db: &Connection) -> Result<()> {
    if !installed(db)? {
        return Ok(());
    }
    let row: Option<(String, String)> = db
        .query_row(
            "select json_extract(state,'$.settings.provider'),json_extract(state,'$.owner')
             from lifeCloudState where singleton=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(error)?;
    let Some((provider, owner)) = row.filter(|(provider, _)| provider != "icloud") else {
        return Ok(());
    };
    switchRules(db, &owner, "")?;
    if provider == retired {
        for table in ["lifeCloudConflicts", "lifeCloudVersions"] {
            db.execute(&format!("delete from {table} where owner=?"), [&owner])
                .map_err(error)?;
        }
    }
    State::off().rotate(db, 0)
}

/// 传入业务原始标识，手动选择和同步投影本身不经过此门。
pub(crate) fn rulePaused(db: &Connection, scope: &str, key: &str) -> Result<bool> {
    let kind = match scope {
        "wallets" => "wallet",
        "preferences" => "preference",
        _ => return Err(TurnError::bad("生活规则类别无效")),
    };
    db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM lifeCloudPaused WHERE kind=? AND localKey=?)",
    )
    .map_err(error)?
    .query_row([kind, key], |row| row.get(0))
    .map_err(error)
}

/// 由本机编辑、导入、撤销和设备直连写入的同一事务调用。回滚后通知只会引发一次重新读取。
pub(crate) fn changed(db: &Connection) -> Result<()> {
    cloudData::refresh(db)?;
    let state = State::load(db)?;
    if !state.generation.is_empty() {
        bump(db)?;
        if enabled(&state.settings).next().is_some() {
            wake.notify_one();
        }
    }
    Ok(())
}

pub(crate) fn pausePreferences(db: &Connection) -> Result<()> {
    cloudData::clearPreferences(db)?;
    let mut state = State::load(db)?;
    if !state.generation.is_empty() {
        state.settings.preferences = false;
        state.scopes.retain(|s| s.scope != "preferences");
        db.execute(
            "delete from lifeCloudConflicts where scope='preferences'
             and not exists(select 1 from lifeCloudObjects where id=lifeCloudConflicts.id)",
            [],
        )
        .map_err(error)?;
        db.execute(
            "delete from lifeCloudVersions where scope='preferences'
             and not exists(select 1 from lifeCloudObjects where id=lifeCloudVersions.id)",
            [],
        )
        .map_err(error)?;
        if super::enabled(&state.settings).next().is_none() {
            state = state.stop();
        }
        state.rotate(db, 0)?;
    }
    Ok(())
}

pub(crate) fn clear(db: &Connection) -> Result<()> {
    revoked.send_replace(());
    cloudData::clear(db)?;
    if installed(db)? {
        db.execute_batch(
            "delete from lifeCloudState; delete from lifeCloudVersions;
             delete from lifeCloudConflicts; delete from lifeCloudRequests;",
        )
        .map_err(error)?;
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct Request {
    pub id: String,
    pub digest: String,
}

impl Request {
    pub fn replay(&self, db: &Connection) -> Result<bool> {
        if !installed(db)? {
            return Ok(false);
        }
        let digest: Option<String> = db
            .query_row(
                "select digest from lifeCloudRequests where id=?",
                [&self.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)?;
        if digest.as_ref().is_some_and(|value| value != &self.digest) {
            return Err(TurnError::busy("请求标识已用于其他同步操作"));
        }
        Ok(digest.is_some())
    }

    pub fn remember(&self, db: &Connection) -> Result<()> {
        db.execute(
            "insert into lifeCloudRequests values(?,?)",
            params![self.id, self.digest],
        )
        .map_err(error)?;
        Ok(())
    }
}
