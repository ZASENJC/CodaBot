//! 生活记录与个人记忆共用 SQLite 文件。只迁移一次旧快照，此后按记录读写。
use super::{
    Access, Book, LifeEntry, Result, TurnError, Undo, assets, category, serviceError, storageError,
    transfers, wallet,
};
use coda_core::storage::{
    FileKind, LockKind, ScopedFiles, UncSqliteAccess, WriteGuard, WriteQueue,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

const snapshot: &str = "life.json";
const currentVersion: i64 = 7;
const schema: &str = "
create table lifeState (
    singleton integer primary key check(singleton = 1),
    version integer not null,
    stamp text not null,
    undoId text
);
create table lifeEntries (
    id text primary key, revision text not null, kind text not null, at integer not null,
    until integer, cents integer, category text, account text, cycle text,
    pinned integer not null, done integer not null, conflict integer not null,
    alert integer, assetDigest text, entry text not null
);
create index lifeTimeline on lifeEntries(pinned desc, at desc, id, cycle);
create index lifeKindTime on lifeEntries(kind, pinned desc, at desc, id, cycle);
create index lifeTotals on lifeEntries(at, cycle, kind, conflict, cents, done, category);
create index lifeCategoryTime on lifeEntries(category, at) where cents is not null;
create index lifeExpiry on lifeEntries(until, at, kind) where until is not null;
create index lifeAlerts on lifeEntries(id) where done=0 and conflict=0 and (alert is not null or kind='reminder');
create index lifeRecurring on lifeEntries(at) where cycle is not null;
create index lifeAssets on lifeEntries(assetDigest) where assetDigest is not null;
create table lifeDeleted (id text primary key, revision text not null);
create table lifeRequests (id text primary key, digest text not null);
create table lifeUndo (id text primary key, kind text, assetDigest text, entry text);
create table lifeRetiredAssets (digest text primary key);
create trigger lifeDeleteAsset after delete on lifeEntries when old.assetDigest is not null begin
    insert or ignore into lifeRetiredAssets values(old.assetDigest);
end;
create trigger lifeReplaceAsset after update of assetDigest on lifeEntries
when old.assetDigest is not null and old.assetDigest is not new.assetDigest begin
    insert or ignore into lifeRetiredAssets values(old.assetDigest);
end;
create trigger lifeUndoAsset after delete on lifeUndo when old.assetDigest is not null begin
    insert or ignore into lifeRetiredAssets values(old.assetDigest);
end;
create table lifePeers (peer text primary key);
create table lifeConfirmed (
    peer text not null, id text not null, revision text not null, primary key(peer, id)
) without rowid;
";

pub(super) fn error(err: rusqlite::Error) -> TurnError {
    match err.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            TurnError::busy("生活记录正在更新，请稍后重试")
        }
        _ => serviceError(),
    }
}

pub(super) fn decode(text: String) -> rusqlite::Result<LifeEntry> {
    serde_json::from_str(&text).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })
}

pub(super) struct Store {
    pub db: Connection,
    pub files: ScopedFiles,
    collectAssets: bool,
    _access: Option<UncSqliteAccess>,
    _guard: WriteGuard,
}

fn connect(data: &Path, reading: bool) -> Result<Store> {
    let scope = super::newId();
    let files = ScopedFiles::openUnleasedScoped(data, &scope).map_err(storageError)?;
    // 继续用旧快照的队列键互斥清理、文件操作和迁移。跨进程写入由 SQLite 串行化。
    let kind = if reading {
        LockKind::Read
    } else {
        LockKind::Write
    };
    let guard = WriteQueue::global()
        .acquireLocal(
            &[files.rootKey().joinParts(&[snapshot])],
            kind,
            false,
            Some(&scope),
            None,
        )
        .map_err(storageError)?;
    let (db, access) = crate::memory::personalConnection(data).map_err(|e| {
        if e.status == 403 {
            TurnError::forbidden("无法访问生活数据库")
        } else {
            serviceError()
        }
    })?;
    Ok(Store {
        db,
        files,
        collectAssets: false,
        _access: access,
        _guard: guard,
    })
}

pub(super) fn open(data: &Path, reading: bool) -> Result<Store> {
    let mut store = connect(data, reading)?;
    migrate(&mut store.db, &store.files)?;
    Ok(store)
}

fn version(db: &Connection) -> Result<i64> {
    let present: bool = db.query_row(
        "select exists(select 1 from sqlite_master where type = 'table' and name = 'lifeState')",
        [], |r| r.get(0)
    ).map_err(error)?;
    if present {
        let version: i64 = db
            .query_row(
                "select version from lifeState where singleton = 1",
                [],
                |r| r.get(0),
            )
            .map_err(error)?;
        if !(1..=currentVersion).contains(&version) {
            return Err(TurnError::busy("生活数据版本已更新，请升级应用"));
        }
        return Ok(version);
    }
    Ok(0)
}

fn initialized(db: &Connection) -> Result<bool> {
    Ok(version(db)? == currentVersion)
}

fn upgradeCategories(tx: &Connection) -> Result<()> {
    tx.execute_batch(
        "drop index lifeTotals;
         alter table lifeEntries add column pending integer not null default 0;
         alter table lifeEntries add column transactionKey text;
         create index lifeTotals on lifeEntries(at,cycle,kind,conflict,pending,cents,done,category);
         create unique index lifeTransaction on lifeEntries(transactionKey)
            where transactionKey is not null and conflict=0;
         create index lifePending on lifeEntries(at desc,id) where pending=1 and conflict=0;",
    )
    .map_err(error)?;
    category::initialize(tx)?;
    // 旧库按 rowid 分批读取。只补充分类标识，保留原名、修订和设备确认基线。
    for table in ["lifeEntries", "lifeUndo"] {
        let mut stmt = tx
            .prepare(&format!(
                "select rowid,entry from {table} where rowid>? and entry is not null
             and kind in ('expense','income','refund') order by rowid limit 256"
            ))
            .map_err(error)?;
        let mut update = tx
            .prepare(&format!("update {table} set entry=? where rowid=?"))
            .map_err(error)?;
        let mut cursor = 0_i64;
        loop {
            let batch = stmt
                .query_map([cursor], |r| Ok((r.get::<_, i64>(0)?, decode(r.get(1)?)?)))
                .map_err(error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(error)?;
            if batch.is_empty() {
                break;
            }
            for (row, mut item) in batch {
                cursor = row;
                category::migrate(&mut item);
                if item.category_id.is_some() {
                    let entry = serde_json::to_string(&item).map_err(|_| serviceError())?;
                    update.execute(params![entry, row]).map_err(error)?;
                }
            }
        }
    }
    Ok(())
}

fn upgrade(tx: &Connection, previous: i64) -> Result<()> {
    if previous < 2 {
        upgradeCategories(tx)?;
    }
    if previous < 4 {
        upgradeTransfers(tx, previous)?;
    }
    if previous >= 5 {
        tx.execute_batch("drop view if exists lifeRefunds")
            .map_err(error)?;
    }
    wallet::init(tx)?;
    tx.execute(
        "update lifeState set version=? where singleton=1",
        [currentVersion],
    )
    .map_err(error)?;
    Ok(())
}

fn upgradeTransfers(tx: &Connection, previous: i64) -> Result<()> {
    if previous < 3 {
        tx.execute_batch(
            "alter table lifeEntries add column peerKey text;
             alter table lifeEntries add column peerId text;",
        )
        .map_err(error)?;
    }
    // v3 的唯一索引阻止改配时暂存另一端尚未释放的旧关联。
    tx.execute_batch(
        "drop trigger if exists lifeReleaseTransfer;
         drop trigger if exists lifeDeleteTransfer;
         drop index if exists lifeTransferKey;
         drop index if exists lifeTransferId;
         create index lifeTransferKey on lifeEntries(peerKey) where peerKey is not null;
         create index lifeTransferId on lifeEntries(peerId,id) where peerId is not null;
         create trigger lifeReleaseTransfer after update of peerId on lifeEntries
         when old.peerId is not null and old.peerId is not new.peerId
         begin
             update lifeEntries set conflict=0 where id=old.peerId
                 and json_extract(entry,'$.conflict') is not 1
                 and not exists(select 1 from lifeEntries where peerId=old.peerId);
             update lifeEntries set conflict=0 where id=(
                 select min(id) from lifeEntries where peerId=old.peerId);
         end;
         create trigger lifeDeleteTransfer after delete on lifeEntries when old.peerId is not null
         begin
             update lifeEntries set conflict=0 where id=old.peerId
                 and json_extract(entry,'$.conflict') is not 1
                 and not exists(select 1 from lifeEntries where peerId=old.peerId);
             update lifeEntries set conflict=0 where id=(
                 select min(id) from lifeEntries where peerId=old.peerId);
         end;
         update lifeEntries set conflict=1 where id in
             (select peerId from lifeEntries where peerId is not null)
             and kind in ('income','expense','transfer','refund') and peerId is null;",
    )
    .map_err(error)
}

fn migrate(db: &mut Connection, files: &ScopedFiles) -> Result<()> {
    if initialized(db)? {
        return Ok(());
    }
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(error)?;
    let previous = version(&tx)?;
    if previous > 0 {
        if previous < currentVersion {
            upgrade(&tx, previous)?;
        }
        return tx.commit().map_err(error);
    }
    let mut legacy: Book = match files.read(snapshot, 32 * 1024 * 1024) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| serviceError())?,
        Err(e) if e.code() == "ENOENT" => Book::default(),
        Err(e) => return Err(storageError(e)),
    };
    tx.execute_batch(schema).map_err(error)?;
    tx.execute(
        "insert into lifeState(singleton,version,stamp) values(1,1,?)",
        [&legacy.stamp],
    )
    .map_err(error)?;
    upgrade(&tx, 1)?;
    if let Some(undo) = &mut legacy.undo {
        for row in undo.before.values_mut().flatten() {
            category::migrate(row);
        }
    }
    for (id, row) in &mut legacy.entries {
        category::migrate(row);
        if row.id.as_deref() != Some(id) || legacy.deleted.contains_key(id) {
            return Err(serviceError());
        }
        // 旧快照没有子钱包，迁移时只写入原账。
        writeEntry(&tx, id, row)?;
    }
    for (id, revision) in &legacy.deleted {
        tx.execute("insert into lifeDeleted values(?,?)", [id, revision])
            .map_err(error)?;
    }
    for (id, digest) in &legacy.requests {
        tx.execute("insert into lifeRequests values(?,?)", [id, digest])
            .map_err(error)?;
    }
    for (peer, state) in &legacy.peers {
        tx.execute("insert into lifePeers values(?)", [peer])
            .map_err(error)?;
        for (id, revision) in &state.confirmed {
            confirm(&tx, peer, id, revision)?;
        }
    }
    replaceUndo(&tx, legacy.undo.as_ref())?;
    verifyMigration(&tx, &legacy)?;
    tx.commit().map_err(error)
}

/// 逐笔回读核对原文、金额、修订和附件引用。缺失原件仍保留索引，以便对端补件。
fn verifyMigration(db: &Connection, legacy: &Book) -> Result<()> {
    let mut stmt = db
        .prepare("select id,entry,kind,cents,revision,assetDigest from lifeEntries")
        .map_err(error)?;
    let mut rows = stmt.query([]).map_err(error)?;
    let mut count = 0;
    while let Some(row) = rows.next().map_err(error)? {
        let id: String = row.get(0).map_err(error)?;
        let original = legacy.entries.get(&id).ok_or_else(serviceError)?;
        let text: String = row.get(1).map_err(error)?;
        if text != serde_json::to_string(original).map_err(|_| serviceError())?
            || row.get::<_, String>(2).map_err(error)? != original.kind
            || row.get::<_, Option<i64>>(3).map_err(error)? != original.cents
            || row.get::<_, Option<String>>(4).map_err(error)? != original.revision
            || row.get::<_, Option<String>>(5).map_err(error)?.as_deref() != digest(original)
        {
            return Err(serviceError());
        }
        count += 1;
    }
    let (peers, confirmed, deleted, requests): (usize, usize, usize, usize) = db
        .query_row(
            "select (select count(*) from lifePeers), (select count(*) from lifeConfirmed),
                (select count(*) from lifeDeleted), (select count(*) from lifeRequests)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .map_err(error)?;
    let baseline: usize = legacy.peers.values().map(|v| v.confirmed.len()).sum();
    let restored = state(db, Access::Page, true)?;
    if count != legacy.entries.len()
        || peers != legacy.peers.len()
        || confirmed != baseline
        || deleted != legacy.deleted.len()
        || requests != legacy.requests.len()
        || restored.stamp != legacy.stamp
        || serde_json::to_vec(&restored.undo).map_err(|_| serviceError())?
            != serde_json::to_vec(&legacy.undo).map_err(|_| serviceError())?
    {
        return Err(serviceError());
    }
    Ok(())
}

fn digest(item: &LifeEntry) -> Option<&str> {
    item.asset.as_ref().map(|asset| asset.digest.as_str())
}

pub(super) fn get(db: &Connection, id: &str) -> Result<Option<LifeEntry>> {
    db.query_row("select entry from lifeEntries where id=?", [id], |row| {
        decode(row.get(0)?)
    })
    .optional()
    .map_err(error)
}

// 同步重叠时冲突仅记在索引中。页面和钱包读取生效状态，接力仍交换原修订的原文。
pub(super) fn visibleEntry(row: &rusqlite::Row<'_>) -> rusqlite::Result<LifeEntry> {
    let mut item = decode(row.get(0)?)?;
    if row.get::<_, bool>(1)? {
        item.conflict = Some(true);
    }
    Ok(item)
}

// 仅用于跟随原账引用。编辑、撤销和同步必须严格按各自的 ID 取原记录。
pub(super) fn referenced(db: &Connection, id: &str) -> Result<Option<LifeEntry>> {
    db.query_row(
        "select entry from lifeEntries where id=?1 or peerId=?1 order by id=?1 desc limit 1",
        [id],
        |row| decode(row.get(0)?),
    )
    .optional()
    .map_err(error)
}

pub(super) fn linked(db: &Connection, id: &str) -> Result<bool> {
    db.query_row(
        "select exists(select 1 from lifeEntries where peerId=?)",
        [id],
        |r| r.get(0),
    )
    .map_err(error)
}

pub(super) fn loadRows(db: &Connection, book: &mut Book, sql: &str) -> Result<()> {
    let mut stmt = db.prepare(sql).map_err(error)?;
    let rows = stmt
        .query_map([], |row| decode(row.get(0)?))
        .map_err(error)?;
    for row in rows {
        let item = row.map_err(error)?;
        book.entries
            .insert(item.id.clone().ok_or_else(serviceError)?, item);
    }
    Ok(())
}

pub(super) fn transferPeerId(db: &Connection, id: &str) -> Result<Option<String>> {
    db.prepare_cached("select peerId from lifeEntries where id=? and peerId is not null")
        .map_err(error)?
        .query_row([id], |row| row.get(0))
        .optional()
        .map_err(error)
}

// 合并账会遮蔽或释放另一条流水。按触发器生效后的状态重算该笔，保留手动选择。
fn refreshTransferSide(db: &Connection, id: &str) -> Result<()> {
    let mut stmt = db
        .prepare_cached("select entry,conflict from lifeEntries where id=?1 or peerId=?1")
        .map_err(error)?;
    let rows = stmt.query_map([id], visibleEntry).map_err(error)?;
    for row in rows {
        let item = row.map_err(error)?;
        wallet::changed(
            db,
            item.id.as_deref().ok_or_else(serviceError)?,
            Some(&item),
        )?;
    }
    Ok(())
}

fn writeEntry(db: &Connection, id: &str, item: &LifeEntry) -> Result<bool> {
    let revision = item.revision.as_deref().ok_or_else(serviceError)?;
    let text = serde_json::to_string(item).map_err(|_| serviceError())?;
    let transactionKey = category::transactionKey(item);
    let mut conflict = item.conflict == Some(true);
    if !conflict
        && item.transfer_peer.is_none()
        && matches!(
            item.kind.as_str(),
            "income" | "expense" | "transfer" | "refund"
        )
    {
        // 对端可能已补齐交易号并合并，本机的旧版转入账只有原账 ID。
        conflict = linked(db, id)?;
    }
    let peer = item.transfer_peer.as_ref().filter(|_| !conflict);
    let peerId = peer.map(|row| row.id.as_str());
    let peerKey = peer.map(transfers::peerKey);
    if !conflict && let Some(key) = &transactionKey {
        // 改配时，新旧转出账可能乱序到达。按相同转入 ID 选取一个有效版本，释放后恢复下一条。
        if let Some(incoming) = peerId {
            let hidden = db.execute(
                "update lifeEntries set conflict=1 where (id=?1 and peerKey is null
                     and kind in ('income','expense','transfer','refund') or peerId=?1 and id>?2) and conflict=0",
                params![incoming, id],
            )
            .map_err(error)?;
            conflict = db
                .query_row(
                    "select exists(select 1 from lifeEntries where peerId=? and id<?)",
                    [incoming, id],
                    |r| r.get(0),
                )
                .map_err(error)?;
            if hidden > 0 {
                refreshTransferSide(db, incoming)?;
            }
        }
        let (duplicate, linked): (bool, bool) = db
            .query_row(
                "select exists(select 1 from lifeEntries where conflict=0
                            and transactionKey in (?2,?3) and id<>?1)
                     or exists(select 1 from lifeEntries where peerKey=?2 and peerId<>?1)
                     or exists(select 1 from lifeEntries where peerKey=?3 and peerId<>?4 and id<>?1),
                    exists(select 1 from lifeEntries where peerId=?1)",
                params![id, key, peerKey, peerId],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(error)?;
        if duplicate || linked && peer.is_some() {
            return Err(TurnError::busy("相同渠道和交易号的记录已存在，请核对原账"));
        }
        conflict |= linked;
    }
    let fields = params![
        revision,
        item.kind,
        item.at,
        item.until,
        item.cents,
        item.category,
        item.account,
        item.cycle,
        item.pinned.unwrap_or(false),
        item.done.unwrap_or(false),
        conflict,
        item.alert,
        item.pending.unwrap_or(false),
        transactionKey,
        peerKey,
        peerId,
        digest(item),
        text,
        id
    ];
    // UPSERT 的 DO UPDATE 会把 ABORT 传给回收触发器。普通 UPDATE 允许同一摘要重复入队。
    let inserted = db
        .prepare_cached(
            "insert into lifeEntries (revision,kind,at,until,cents,category,account,cycle,
                pinned,done,conflict,alert,pending,transactionKey,peerKey,peerId,assetDigest,entry,id)
             values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?) on conflict(id) do nothing",
        )
        .map_err(error)?
        .execute(fields)
        .map_err(error)?;
    if inserted == 0 {
        let previous = transferPeerId(db, id)?;
        db.prepare_cached(
            "update lifeEntries set revision=?,kind=?,at=?,until=?,cents=?,category=?,account=?,
                cycle=?,pinned=?,done=?,conflict=?,alert=?,pending=?,transactionKey=?,peerKey=?,peerId=?,
                assetDigest=?,entry=? where id=?",
        )
        .map_err(error)?
        .execute(fields)
        .map_err(error)?;
        if let Some(previous) = previous {
            refreshTransferSide(db, &previous)?;
        }
    }
    db.execute("delete from lifeDeleted where id=?", [id])
        .map_err(error)?;
    Ok(conflict)
}

// 主账、订阅续费、设备同步和撤销共用同一条写入路径。
pub(super) fn put(db: &Connection, item: &LifeEntry) -> Result<()> {
    let id = item.id.as_deref().ok_or_else(serviceError)?;
    let conflict = writeEntry(db, id, item)?;
    if conflict && item.conflict != Some(true) {
        return refreshTransferSide(db, id);
    }
    wallet::changed(db, id, Some(item))
}

pub(super) fn remove(db: &Connection, id: &str, revision: &str) -> Result<()> {
    let previous = transferPeerId(db, id)?;
    db.execute("delete from lifeEntries where id=?", [id])
        .map_err(error)?;
    if let Some(previous) = previous {
        refreshTransferSide(db, &previous)?;
    }
    db.execute("insert into lifeDeleted values(?,?) on conflict(id) do update set revision=excluded.revision",
        [id,revision]).map_err(error)?;
    wallet::changed(db, id, None)
}

pub(super) fn requestDigest(db: &Connection, id: &str) -> Result<Option<String>> {
    db.query_row("select digest from lifeRequests where id=?", [id], |row| {
        row.get(0)
    })
    .optional()
    .map_err(error)
}

pub(super) fn recordRequest(db: &Connection, id: &str, digest: &str) -> Result<()> {
    db.execute(
        "insert into lifeRequests(id,digest) values(?,?)",
        [id, digest],
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn confirm(db: &Connection, peer: &str, id: &str, revision: &str) -> Result<()> {
    db.execute("insert into lifeConfirmed values(?,?,?) on conflict(peer,id) do update set revision=excluded.revision",
        [peer,id,revision]).map_err(error)?;
    Ok(())
}

pub(super) fn state(db: &Connection, access: Access, loadUndo: bool) -> Result<Book> {
    let (stamp, undoId): (String, Option<String>) = db
        .query_row(
            "select stamp, undoId from lifeState where singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(error)?;
    let mut book = Book {
        stamp,
        ..Default::default()
    };
    let Some(id) = undoId else { return Ok(book) };
    // 查询只需判断撤销批次的可见性。原记录和当前记录在真正撤销时才读入。
    if access != Access::Page {
        let mut stmt = db
            .prepare(
                "select distinct u.kind,e.kind,
                    json_extract(u.entry,'$.transferPeer.id') is not null
                    or json_extract(e.entry,'$.transferPeer.id') is not null
                    or exists(select 1 from lifeEntries where peerId=u.id)
                 from lifeUndo u left join lifeEntries e on u.id=e.id",
            )
            .map_err(error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    [row.get::<_, Option<String>>(0)?, row.get(1)?],
                    row.get::<_, bool>(2)?,
                ))
            })
            .map_err(error)?;
        for row in rows {
            let (kinds, paired) = row.map_err(error)?;
            if paired || kinds.iter().flatten().any(|kind| !access.allows(kind)) {
                if loadUndo {
                    return Err(TurnError::forbidden("请在生活页面撤销这批记录"));
                }
                return Ok(book);
            }
        }
    }
    let mut before = BTreeMap::new();
    if loadUndo {
        let mut stmt = db
            .prepare(
                "select u.id,u.entry,e.entry from lifeUndo u left join lifeEntries e on u.id=e.id",
            )
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(error)?;
        for row in rows {
            let (key, old, current) = row.map_err(error)?;
            if let Some(text) = current {
                book.entries
                    .insert(key.clone(), decode(text).map_err(error)?);
            }
            let original = old.map(decode).transpose().map_err(error)?;
            if original
                .as_ref()
                .is_some_and(|e| e.id.as_ref() != Some(&key))
            {
                return Err(serviceError());
            }
            before.insert(key, original);
        }
    }
    book.undo = Some(Undo { id, before });
    Ok(book)
}

pub(super) fn replaceUndo(db: &Connection, undo: Option<&Undo>) -> Result<()> {
    let undoId = undo.map(|u| u.id.as_str());
    db.execute("delete from lifeUndo", []).map_err(error)?;
    db.execute("delete from lifeWalletUndo where undoId is not ?", [undoId])
        .map_err(error)?;
    db.execute("update lifeState set undoId=? where singleton=1", [undoId])
        .map_err(error)?;
    if let Some(undo) = undo {
        let mut stmt = db
            .prepare_cached("insert into lifeUndo(id,kind,assetDigest,entry) values (?,?,?,?)")
            .map_err(error)?;
        for (id, before) in &undo.before {
            let entry = before.as_ref();
            let text = entry
                .map(serde_json::to_string)
                .transpose()
                .map_err(|_| serviceError())?;
            stmt.execute(params![
                id,
                entry.map(|e| &e.kind),
                entry.and_then(digest),
                text
            ])
            .map_err(error)?;
        }
    }
    Ok(())
}

impl Store {
    pub(super) fn begin(
        &mut self,
        reading: bool,
        attachment: Option<&assets::Attachment>,
    ) -> Result<(Transaction<'_>, &ScopedFiles)> {
        if reading {
            return Ok((self.db.transaction().map_err(error)?, &self.files));
        }
        // 先单独提交回收候选。主事务回滚时，候选随之恢复，进程中断后仍能回收。
        let digest = attachment.map(|file| file.meta.digest.as_str());
        if let Some(digest) = digest {
            self.db
                .execute(
                    "insert or ignore into lifeRetiredAssets values(?)",
                    [digest],
                )
                .map_err(error)?;
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(error)?;
        self.collectAssets = true;
        // 两次事务之间其他进程可能已消费候选。持写锁确认后才能落盘。
        if let Some(digest) = digest {
            let claimed = tx
                .execute("delete from lifeRetiredAssets where digest=?", [digest])
                .map_err(error)?;
            if claimed == 0 {
                return Err(TurnError::busy("生活记录正在更新，请稍后重试"));
            }
        }
        Ok((tx, &self.files))
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // 借用连接的事务已提交或回滚，提前返回也会经过这里。此时仍持有目录和共享盘锁。
        if self.collectAssets {
            collectUnused(&mut self.db, &self.files);
        }
    }
}

pub(super) fn commit(
    tx: Transaction<'_>,
    files: &ScopedFiles,
    stamp: &str,
    attachment: Option<&assets::Attachment>,
    cancel: Option<&coda_kernel::embedded::CancellationToken>,
) -> Result<()> {
    tx.execute("update lifeState set stamp=? where singleton=1", [stamp])
        .map_err(error)?;
    super::checkCancel(cancel)?;
    if let Some(attachment) = attachment {
        attachment.save(files, cancel)?;
    }
    super::checkCancel(cancel)?;
    tx.commit().map_err(error)?;
    super::remindersChanged.notify_one();
    Ok(())
}

/// 主事务结束后重新取得写锁，按已提交的记录和撤销引用回收原件。
fn collectUnused(db: &mut Connection, files: &ScopedFiles) {
    if !db
        .query_row("select exists(select 1 from lifeRetiredAssets)", [], |r| {
            r.get::<_, bool>(0)
        })
        .unwrap_or(false)
    {
        return;
    }
    let Ok(tx) = db.transaction_with_behavior(TransactionBehavior::Immediate) else {
        return;
    };
    let retired = tx
        .prepare(
            "select digest, exists(select 1 from lifeEntries where assetDigest=digest)
             or exists(select 1 from lifeUndo where assetDigest=digest)
         from lifeRetiredAssets order by rowid limit 256",
        )
        .and_then(|mut stmt| {
            stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()
        });
    let Ok(retired) = retired else { return };
    for (digest, referenced) in retired {
        let sql = if referenced || assets::remove(files, &digest) {
            "delete from lifeRetiredAssets where digest=?"
        } else {
            // 暂时无法删除的原件移到队尾，避免占满整个批次。
            "insert or replace into lifeRetiredAssets values(?)"
        };
        if tx.execute(sql, [digest]).is_err() {
            // 写入错误可能已让 SQLite 回滚并释放了写锁。
            return;
        }
    }
    let _ = tx.commit();
}

#[derive(Default)]
pub(crate) struct ClearSummary {
    pub stamp: String,
    pub records: Option<i64>,
    pub ledger: Option<i64>,
    pub attachments: Option<i64>,
    pub categories: Option<i64>,
    pub preferences: Option<i64>,
    pub feedback: Option<i64>,
    pub undo: Option<i64>,
    pub wallets: Option<i64>,
    pub walletVersions: Option<i64>,
    pub walletLinks: Option<i64>,
}

fn scope(db: &Connection, files: &ScopedFiles) -> Result<ClearSummary> {
    let mut hash = Sha256::new();
    let mut summary = ClearSummary::default();
    if initialized(db)? {
        summary = db.query_row(
            "select stamp, (select count(*) from lifeEntries),
             (select count(*) from lifeEntries where kind in ('expense','income','transfer','refund','budget')),
             (select count(*) from lifeCategories), (select count(*) from lifePreferences),
             (select count(*) from lifeFeedback), (select count(*) from lifeUndo),
             (select count(*) from lifeWallets), (select count(*) from lifeWalletHistory),
             (select count(*) from lifeWalletLinks)
             from lifeState where singleton=1", [], |row| Ok(ClearSummary {
                stamp: row.get(0)?, records: row.get(1)?, ledger: row.get(2)?,
                categories: row.get(3)?, preferences: row.get(4)?,
                feedback: row.get(5)?, undo: row.get(6)?, attachments: None,
                wallets: row.get(7)?, walletVersions: row.get(8)?, walletLinks: row.get(9)?,
             })).map_err(error)?;
        hash.update(summary.stamp.as_bytes());
    } else {
        hash.update(b"legacy");
    }
    match files.sha256(snapshot) {
        Ok(digest) => hash.update(digest),
        Err(e) if e.code() == "ENOENT" => (),
        Err(e) => return Err(storageError(e)),
    }
    let mut originals = match files.list(assets::folder) {
        Ok(rows) => rows,
        Err(e) if e.code() == "ENOENT" => Vec::new(),
        Err(e) => return Err(storageError(e)),
    };
    originals.sort_by(|a, b| a.name.cmp(&b.name));
    for file in &originals {
        if file.kind != FileKind::File {
            return Err(serviceError());
        }
        hash.update(file.name.as_bytes());
        hash.update(
            files
                .sha256(&assets::path(&file.name)?)
                .map_err(storageError)?,
        );
    }
    summary.stamp = format!("{:x}", hash.finalize());
    summary.attachments = i64::try_from(originals.len()).ok();
    Ok(summary)
}

pub(crate) fn clearSummary(data: &Path) -> Result<ClearSummary> {
    let mut store = connect(data, true)?;
    // 已有表读取失败仍须报错。只有未建表的旧快照才允许按原文件摘要预览。
    match version(&store.db)? {
        0 => {
            let _ = migrate(&mut store.db, &store.files);
        }
        previous if previous < currentVersion => migrate(&mut store.db, &store.files)?,
        _ => (),
    }
    let tx = store.db.transaction().map_err(error)?;
    scope(&tx, &store.files)
}

pub(crate) fn clearChecked(
    data: &Path,
    expected: &str,
    record: impl FnOnce(&Connection) -> Result<()>,
    authorize: impl Fn() -> Result<()>,
) -> Result<()> {
    // 明确清理时只检查已存在的表。损坏的旧快照不应阻止用户移除本机数据。
    let mut store = connect(data, false)?;
    let tx = store
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(error)?;
    if scope(&tx, &store.files)?.stamp != expected {
        return Err(TurnError::busy("生活数据或附件已变化，请重新预览"));
    }
    if initialized(&tx)? {
        wallet::clear(&tx)?;
        category::clearLocal(&tx)?;
        tx.execute_batch("delete from lifeEntries; delete from lifeDeleted; delete from lifeRequests;
        delete from lifeUndo; delete from lifeRetiredAssets; delete from lifePeers; delete from lifeConfirmed;
        update lifeState set stamp='',undoId=null where singleton=1;").map_err(error)?;
    } else {
        // 损坏的快照也要先切到空库，避免提交后中断时重新导入。
        tx.execute_batch(schema).map_err(error)?;
        tx.execute(
            "insert into lifeState(singleton,version,stamp) values(1,1,'')",
            [],
        )
        .map_err(error)?;
        upgrade(&tx, 1)?;
    }
    record(&tx)?;
    authorize()?;
    tx.commit().map_err(error)?;
    super::remindersChanged.notify_one();
    authorize()?;
    match store.files.remove(snapshot, false) {
        Ok(()) => (),
        Err(e) if e.code() == "ENOENT" => (),
        Err(e) => return Err(storageError(e)),
    }
    authorize()?;
    assets::clear(&store.files)
}
