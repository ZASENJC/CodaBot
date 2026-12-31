//! 只缓存可重算的投影摘要。本机与直连写入由触发器标记，事务提交前按键更新。
//! 旧 lifeDeleted 没有原记录的类型，禁止把备忘、日程等未知来源的删除标记当作账单。
use super::*;

const schema: &str = "
CREATE TABLE lifeAccounts(name TEXT PRIMARY KEY);
CREATE TABLE lifeCloudObjects(
    id TEXT PRIMARY KEY, scope TEXT NOT NULL, kind TEXT NOT NULL, localKey TEXT,
    hash TEXT, revision TEXT NOT NULL, size INTEGER NOT NULL
);
CREATE INDEX lifeCloudScope ON lifeCloudObjects(scope,id);
CREATE INDEX lifeCloudLocal ON lifeCloudObjects(kind,localKey);
CREATE TABLE lifeCloudDirty(
    kind TEXT NOT NULL, localKey TEXT NOT NULL, PRIMARY KEY(kind,localKey)
) WITHOUT ROWID;
CREATE TABLE lifeCloudPending(
    entryId TEXT PRIMARY KEY, link TEXT NOT NULL, digest TEXT, ready INTEGER NOT NULL, previous TEXT
);
CREATE TABLE lifeCloudText(
    entryId TEXT PRIMARY KEY, hash TEXT NOT NULL, ocr INTEGER NOT NULL, original TEXT
);
CREATE TABLE lifeCloudUndoText(
    undoId TEXT NOT NULL, entryId TEXT NOT NULL, hash TEXT NOT NULL, ocr INTEGER NOT NULL,
    original TEXT, PRIMARY KEY(undoId,entryId)
) WITHOUT ROWID;
CREATE TRIGGER lifeCloudEndUndo AFTER UPDATE OF undoId ON lifeState
WHEN old.undoId IS NOT new.undoId BEGIN
    DELETE FROM lifeCloudUndoText WHERE undoId=old.undoId;
END;
CREATE INDEX lifeCloudOriginal ON lifeCloudPending(digest);
CREATE INDEX lifeCloudUndoPeer ON lifeUndo(json_extract(entry,'$.transferPeer.id'))
    WHERE json_extract(entry,'$.transferPeer.id') IS NOT NULL;
CREATE TABLE lifeCloudChoices(
    entryId TEXT NOT NULL, walletId TEXT NOT NULL, choice TEXT NOT NULL,
    PRIMARY KEY(entryId,walletId)
) WITHOUT ROWID;
CREATE INDEX lifeCloudWaitingWallet ON lifeCloudChoices(walletId);
CREATE TABLE lifeCloudImplicit(id TEXT PRIMARY KEY);
CREATE TABLE lifeCloudPaused(
    kind TEXT NOT NULL, localKey TEXT NOT NULL, owner TEXT NOT NULL,
    PRIMARY KEY(kind,localKey,owner)
) WITHOUT ROWID;
CREATE TABLE lifeCloudRuleVersions(
    walletId TEXT NOT NULL, at INTEGER NOT NULL, revision TEXT NOT NULL, originalName TEXT,
    PRIMARY KEY(walletId,at)
) WITHOUT ROWID;
CREATE INDEX lifeCloudFixedCategory ON lifePreferences(categoryId) WHERE tier='fixed';
CREATE INDEX lifeCloudCategoryNames ON lifeCategoryNames(categoryId);
CREATE INDEX lifeCloudHistoryKey ON lifeWalletHistory(walletId,json_extract(definition,'$.updatedAt'));

CREATE TRIGGER lifeCloudExplicit AFTER UPDATE ON lifeCategories BEGIN
    DELETE FROM lifeCloudImplicit WHERE id=new.id;
    INSERT INTO lifeCloudDirty VALUES('alias',new.id) ON CONFLICT DO NOTHING;
    INSERT INTO lifeCloudDirty SELECT 'preference',id FROM lifePreferences
        WHERE tier='fixed' AND categoryId=new.id ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER lifeCloudDropPending AFTER DELETE ON lifeCloudPending WHEN old.digest IS NOT NULL BEGIN
    INSERT INTO lifeRetiredAssets VALUES(old.digest) ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER lifeCloudEntryRemoved AFTER DELETE ON lifeEntries BEGIN
    DELETE FROM lifeCloudText WHERE entryId=old.id;
    DELETE FROM lifeCloudPending WHERE entryId=old.id;
    DELETE FROM lifeCloudChoices WHERE entryId=old.id;
END;
CREATE TRIGGER lifeCloudWalletRemoved AFTER DELETE ON lifeWallets BEGIN
    DELETE FROM lifeCloudChoices WHERE walletId=old.id;
    DELETE FROM lifeCloudRuleVersions WHERE walletId=old.id;
END;
CREATE TABLE lifeCloudUndoPending(
    undoId TEXT NOT NULL, entryId TEXT NOT NULL, link TEXT NOT NULL, digest TEXT,
    ready INTEGER NOT NULL, previous TEXT, PRIMARY KEY(undoId,entryId)
) WITHOUT ROWID;
CREATE INDEX lifeCloudUndoOriginal ON lifeCloudUndoPending(digest);
CREATE TRIGGER lifeCloudEndPendingUndo AFTER UPDATE OF undoId ON lifeState
WHEN old.undoId IS NOT new.undoId BEGIN
    INSERT INTO lifeRetiredAssets SELECT digest FROM lifeCloudUndoPending
        WHERE undoId=old.undoId AND digest IS NOT NULL ON CONFLICT DO NOTHING;
    DELETE FROM lifeCloudUndoPending WHERE undoId=old.undoId;
END;
CREATE TABLE lifeCloudBillRevisions(
    entryId TEXT PRIMARY KEY, revision TEXT NOT NULL, ledgerRevision TEXT NOT NULL, retainedFrom TEXT
);
CREATE TRIGGER lifeCloudForgetBill AFTER DELETE ON lifeEntries BEGIN
    DELETE FROM lifeCloudBillRevisions WHERE entryId=old.id;
END;
CREATE TRIGGER lifeCloudReplaceBill AFTER UPDATE OF revision ON lifeEntries BEGIN
    DELETE FROM lifeCloudBillRevisions WHERE entryId=new.id AND revision<>new.revision;
END;
";

fn installed(db: &Connection) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='lifeCloudObjects')",
        [],
        |row| row.get(0),
    )
    .map_err(error)
}

pub(in crate::life) fn initialize(db: &Connection) -> Result<()> {
    if db.is_autocommit() {
        return Err(serviceError());
    }
    db.execute_batch(configuration::reserved).map_err(error)?;
    if installed(db)? {
        return Ok(());
    }
    let ledger = "kind IN ('expense','income','refund','transfer')";
    db.execute_batch(schema).map_err(error)?;
    // 所有 SQL 标识和表达式均为本机常量。只登记手动选择、明确固定的偏好和主账。
    let pair = "entryId || ':' || walletId";
    for (table, kind, key, filter) in [
        ("lifeEntries", Kind::Entry, "id", ledger),
        ("lifePreferences", Kind::Preference, "id", "tier='fixed'"),
        ("lifeAccounts", Kind::Account, "name", "1"),
        ("lifeCategories", Kind::Category, "id", "1"),
        (
            "lifeCategoryNames",
            Kind::Alias,
            "categoryId",
            "categoryId IS NOT NULL",
        ),
        ("lifeWallets", Kind::Wallet, "id", "1"),
        (
            "lifeWalletHistory",
            Kind::History,
            "walletId || ':' || json_extract(definition,'$.updatedAt')",
            "1",
        ),
        (
            "lifeWalletLinks",
            Kind::Choice,
            pair,
            "choice IN ('include','exclude')",
        ),
        ("lifeCloudChoices", Kind::Choice, pair, "1"),
        ("lifeCloudPending", Kind::Reference, "entryId", "1"),
    ] {
        let name = kind.name();
        for (op, row) in [
            ("INSERT", "new"),
            ("DELETE", "old"),
            ("UPDATE", "old"),
            ("UPDATE", "new"),
        ] {
            let expression = match kind {
                Kind::Choice => format!("{row}.entryId || ':' || {row}.walletId"),
                Kind::History => {
                    format!("{row}.walletId || ':' || json_extract({row}.definition,'$.updatedAt')")
                }
                _ => format!("{row}.{key}"),
            };
            let condition = if filter == "1" {
                "1".to_owned()
            } else {
                format!("{row}.{filter}")
            };
            db.execute_batch(&format!(
                "CREATE TRIGGER cloud{table}{op}{row} AFTER {op} ON {table} WHEN {condition} BEGIN
                    INSERT INTO lifeCloudDirty VALUES('{name}',{expression}) ON CONFLICT DO NOTHING;
                 END;"
            ))
            .map_err(error)?;
        }
        db.execute_batch(&format!(
            "INSERT INTO lifeCloudDirty SELECT '{name}',{key} FROM {table}
             WHERE {filter} ON CONFLICT DO NOTHING;"
        ))
        .map_err(error)?;
    }
    refresh(db).map(|_| ())
}

pub(in crate::life) fn clear(db: &Connection) -> Result<()> {
    if db.is_autocommit() {
        return Err(serviceError());
    }
    if installed(db)? {
        db.execute_batch(
            "DELETE FROM lifeAccounts;
             DELETE FROM lifeCloudPending;
             DELETE FROM lifeCloudUndoPending;
             DELETE FROM lifeCloudBillRevisions;
             DELETE FROM lifeRetiredAssets;
             DELETE FROM lifeCloudText;
             DELETE FROM lifeCloudUndoText;
             DELETE FROM lifeCloudRuleVersions;
             DELETE FROM lifeCloudChoices;
             DELETE FROM lifeCloudPaused;
             DELETE FROM lifeCloudImplicit;
             DELETE FROM lifeCloudNames;
             DELETE FROM lifeCloudDirty;
             DELETE FROM lifeCloudObjects;",
        )
        .map_err(error)?;
    }
    Ok(())
}

/// 仅丢弃本次清掉的固定项。保留的固定项和别名沿用原投影及冲突暂停状态。
pub(in crate::life) fn clearPreferences(db: &Connection) -> Result<()> {
    if db.is_autocommit() {
        return Err(serviceError());
    }
    if installed(db)? {
        db.execute_batch(
            "DELETE FROM lifeCloudPaused WHERE kind='preference' AND localKey IN (
                 SELECT localKey FROM lifeCloudDirty WHERE kind='preference');
             DELETE FROM lifeCloudObjects WHERE kind='preference' AND localKey IN (
                 SELECT localKey FROM lifeCloudDirty WHERE kind='preference');
             DELETE FROM lifeCloudDirty WHERE kind='preference';"
        ).map_err(error)?;
    }
    Ok(())
}

/// 返回投影是否有变化。
fn record(db: &Connection, kind: Kind, key: &str, value: Option<(String, i64)>) -> Result<bool> {
    let mut changed = 0;
    let id = if kind == Kind::Preference {
        let current = value
            .as_ref()
            .map(|_| configuration::objectId(db, kind, key))
            .transpose()?;
        // 本机修改匹配条件时 UUID 不变。旧条件单独留墓碑，不能再指向新规则。
        let retired = db.execute(
            "UPDATE lifeCloudObjects SET hash=NULL,size=0,revision=?1,localKey=NULL
             WHERE kind='preference' AND localKey=?2 AND id IS NOT ?3 AND hash IS NOT NULL",
            params![newId(), key, current],
        ).map_err(error)?;
        if retired != 0 {
            db.execute(
                "DELETE FROM lifeCloudPaused WHERE kind='preference' AND localKey=?",
                [key],
            )
            .map_err(error)?;
        }
        changed += retired;
        let Some(id) = current else { return Ok(changed != 0) };
        id
    } else {
        kind.id(key)
    };
    if let Some((hash, size)) = value {
        changed += db.prepare_cached(
            "INSERT INTO lifeCloudObjects VALUES(?1,?2,?3,?4,?5,?5,?6)
             ON CONFLICT(id) DO UPDATE SET localKey=excluded.localKey,hash=excluded.hash,
             revision=excluded.revision,size=excluded.size
             WHERE hash IS NOT excluded.hash
                OR (kind='preference' AND localKey IS NOT excluded.localKey)",
        )
        .map_err(error)?
        .execute(params![id, kind.scope(), kind.name(), key, hash, size])
        .map_err(error)?;
    } else {
        let revision = if kind == Kind::Entry {
            db.query_row("SELECT revision FROM lifeDeleted WHERE id=?", [key], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(error)?
            .filter(|id| uuid(id))
            .unwrap_or_else(newId)
        } else {
            newId()
        };
        // 缺失文件不等同于删除。只有已登记对象的业务数据消失时才产生墓碑。
        changed += db.prepare_cached(
            "UPDATE lifeCloudObjects SET hash=NULL,size=0,revision=?2,
             localKey=CASE WHEN kind NOT IN ('preference','account') THEN localKey END
             WHERE id=?1 AND hash IS NOT NULL",
        )
        .map_err(error)?
        .execute(params![id, revision])
        .map_err(error)?;
    }
    Ok(changed != 0)
}

fn refreshOne(db: &Connection, kind: Kind, key: &str) -> Result<bool> {
    match kind {
        Kind::Entry => {
            attachment::attach(db, key)?;
            let row = database::get(db, key)?.filter(|row| ledger::bill(&row.kind));
            if row.as_ref().is_some_and(|row| row.account.is_some() || row.destination.is_some())
                && let Some(active) = database::visible(db, key)?
                && active.conflict != Some(true)
                && active.pending != Some(true)
            {
                ledger::trackAccounts(db, &active)?;
            }
            ledger::restoreChoices(db, Some(key), None)?;
            if let Some(entry) = &row {
                attachment::separateLegacyRevision(db, entry)?;
            }
            recordReference(db, key, attachment::forEntry(db, key, row.as_ref())?)?;
            let bytes = row.map(|row| ledger::encodeEntry(db, row)).transpose()?;
            return record(db, kind, key, bytes.map(|b| (digest(&b), b.len() as i64)));
        }
        Kind::Wallet => {
            configuration::rememberVersion(db, kind, key)?;
            if crate::life::cloud::rulePaused(db, "wallets", key)? {
                configuration::suspend(db, key)?;
            }
            ledger::restoreChoices(db, None, Some(key))?;
        }
        Kind::History => configuration::rememberVersion(db, kind, key)?,
        Kind::Reference => return recordReference(db, key, attachment::reference(db, key)?),
        _ => {}
    }
    let bytes = project(db, kind, key)?;
    record(db, kind, key, bytes.map(|b| (digest(&b), b.len() as i64)))
}

fn recordReference(db: &Connection, key: &str, link: Option<attachment::Reference>) -> Result<bool> {
    if link.is_none() {
        let existed = db
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM lifeCloudObjects
                 WHERE kind='reference' AND localKey=? AND hash IS NOT NULL)",
            )
            .map_err(error)?
            .query_row([key], |row| row.get::<_, bool>(0))
            .map_err(error)?;
        if !existed {
            return Ok(false);
        }
    }
    let original = link.as_ref().and_then(|link| link.asset.as_ref());
    let file = original.map(|asset| (asset.digest.clone(), asset.size));
    record(db, Kind::File, key, file)?;
    let bytes = link.as_ref().map(encode).transpose()?;
    record(db, Kind::Reference, key, bytes.map(|b| (digest(&b), b.len() as i64)))
}

/// 返回变化过的配置对象。对端送来的写入可能另外引出规则历史、账户等变化，须让对端再来取。
pub(in crate::life) fn refresh(db: &Connection) -> Result<BTreeSet<(Kind, String)>> {
    if db.is_autocommit() {
        return Err(serviceError());
    }
    let mut changed = BTreeSet::new();
    loop {
        let mut stmt = db
            .prepare_cached("SELECT kind,localKey FROM lifeCloudDirty LIMIT 256")
            .map_err(error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(error)?;
        if rows.is_empty() {
            return Ok(changed);
        }
        for (name, key) in rows {
            db.prepare_cached("DELETE FROM lifeCloudDirty WHERE kind=? AND localKey=?")
                .map_err(error)?
                .execute(params![name, key])
                .map_err(error)?;
            let kind = Kind::fromName(&name)?;
            if refreshOne(db, kind, &key)?
                && !matches!(kind, Kind::Entry | Kind::Reference | Kind::File)
            {
                changed.insert((kind, key));
            }
        }
    }
}

pub(super) fn list(
    db: &Connection,
    files: &ScopedFiles,
    settings: &LifeCloudSettings,
    scope: &str,
    preview: bool,
) -> Result<BTreeMap<String, Item>> {
    let mut stmt = db
        .prepare(
            "SELECT o.id,o.revision,o.size,o.localKey,o.hash,
                CASE WHEN o.kind='file' AND o.hash IS NOT NULL THEN
                   CASE WHEN p.entryId IS NOT NULL THEN p.ready AND p.digest=o.hash
                        ELSE e.assetDigest IS o.hash END
                END
             FROM lifeCloudObjects o
             LEFT JOIN lifeCloudPending p ON o.kind='file' AND p.entryId=o.localKey
             LEFT JOIN lifeEntries e ON o.kind='file' AND e.id=o.localKey
                AND e.kind IN ('expense','income','refund','transfer')
             WHERE o.scope=?1 AND (?2 OR o.kind<>'choice') AND (?3 OR o.kind<>'entry')
             ORDER BY o.id",
        )
        .map_err(error)?;
    let mut rows = stmt
        .query(params![scope, settings.wallets, !direct(settings)])
        .map_err(error)?;
    let mut items = BTreeMap::new();
    let mut firstEntry = true;
    let mut originals = None;
    while let Some(row) = rows.next().map_err(error)? {
        let hash: Option<String> = row.get(4).map_err(error)?;
        let mut item = Item {
            id: row.get(0).map_err(error)?,
            revision: row.get(1).map_err(error)?,
            size: row.get(2).map_err(error)?,
            deleted: hash.is_none(),
            details: Vec::new(),
        };
        let kind = checkedKind(settings, scope, &item)?;
        if let Some(hash) = hash {
            if kind == Kind::File {
                if !row.get::<_, bool>(5).map_err(error)? {
                    continue;
                }
                if originals.is_none() {
                    originals = Some(attachment::sizes(files)?);
                }
                if originals.as_ref().and_then(|sizes| sizes.get(&hash)) != Some(&item.size) {
                    continue;
                }
            } else if preview {
                match kind {
                    Kind::Entry if firstEntry => {
                        firstEntry = false;
                        item.details.push(ledger::range(db)?);
                    }
                    Kind::Wallet | Kind::History | Kind::Account | Kind::Preference => {
                        let key: String = row.get(3).map_err(error)?;
                        item.details = configuration::details(db, kind, &key)?;
                    }
                    _ => {}
                }
            }
        }
        items.insert(item.id.clone(), item);
    }
    Ok(items)
}

pub(super) fn lookup(db: &Connection, item: &Item) -> Result<Option<(String, String)>> {
    db.query_row(
        "SELECT localKey,hash FROM lifeCloudObjects
         WHERE id=?1 AND revision=?2 AND size=?3 AND hash IS NOT NULL",
        params![item.id, item.revision, item.size],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(error)
}

pub(super) fn activeKey(db: &Connection, id: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT localKey FROM lifeCloudObjects WHERE id=? AND hash IS NOT NULL",
        [id],
        |r| r.get(0),
    )
    .optional()
    .map_err(error)
}

/// 子钱包或账单恢复后，随它一起消失的历史规则和单笔归属不再算作删除，由另一端补回。
pub(super) fn revive(db: &Connection, kind: Kind, key: &str) -> Result<bool> {
    let owned = match kind {
        Kind::Wallet => {
            "kind='history' AND substr(localKey,1,36)=?1 OR kind='choice' AND substr(localKey,38)=?1"
        }
        Kind::Entry => "kind='choice' AND substr(localKey,1,36)=?1",
        _ => return Ok(false),
    };
    let count = db
        .execute(
            &format!("DELETE FROM lifeCloudObjects WHERE hash IS NULL AND ({owned})"),
            [key],
        )
        .map_err(error)?;
    Ok(count != 0)
}

pub(super) fn knownDeletion(db: &Connection, id: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifeCloudObjects WHERE id=? AND hash IS NULL AND localKey IS NOT NULL)",
        [id], |r| r.get(0),
    ).map_err(error)
}

pub(super) fn replay(
    db: &Connection,
    files: &ScopedFiles,
    item: &Item,
    hash: Option<&str>,
) -> Result<bool> {
    let row = db
        .query_row(
            "SELECT localKey,hash,revision FROM lifeCloudObjects WHERE id=?",
            [&item.id],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .map_err(error)?;
    let Some((key, old, revision)) = row else {
        return Ok(false);
    };
    if revision != item.revision {
        return Ok(false);
    }
    if old.as_deref() != hash {
        return Err(invalid());
    }
    if Kind::fromId(&item.id) == Some(Kind::File)
        && let (Some(key), Some(hash)) = (key, hash)
    {
        return attachment::available(db, files, &key, hash);
    }
    Ok(true)
}

pub(super) fn accepted(db: &Connection, kind: Kind, item: &Item, hash: Option<&str>) -> Result<()> {
    if item.deleted {
        db.execute(
            "INSERT INTO lifeCloudObjects VALUES(?1,?2,?3,NULL,NULL,?4,0)
             ON CONFLICT(id) DO UPDATE SET revision=excluded.revision WHERE hash IS NULL",
            params![item.id, kind.scope(), kind.name(), item.revision],
        )
        .map_err(error)?;
    }
    let changed = db
        .execute(
            "UPDATE lifeCloudObjects SET revision=?2 WHERE id=?1 AND hash IS ?3 AND size=?4",
            params![item.id, item.revision, hash, item.size],
        )
        .map_err(error)?;
    if changed != 1 {
        return Err(stale());
    }
    Ok(())
}
