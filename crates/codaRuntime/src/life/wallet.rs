//! 主账和子钱包共用调用方的 SQLite 事务。关联只保留主账标识与用户选择。
pub(super) mod rules;
pub(super) mod views;

use super::{
    Access, LifeCommand, LifeEntry, LifeResult, Result, TurnError, checkCancel,
    database::{decode, error},
    newId, serviceError,
};
use coda_contracts::{LifeWallet, LifeWalletChoice, LifeWalletMatch};
use coda_kernel::embedded::CancellationToken;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashSet;

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS lifeWallets(
            id TEXT PRIMARY KEY, nameKey TEXT UNIQUE NOT NULL, definition TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS lifeWalletHistory(
            seq INTEGER PRIMARY KEY, walletId TEXT NOT NULL, definition TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS lifeWalletVersions ON lifeWalletHistory(walletId,seq);
         CREATE TABLE IF NOT EXISTS lifeWalletHints(
            walletId TEXT NOT NULL, key TEXT NOT NULL, since INTEGER NOT NULL,
            until INTEGER NOT NULL, low INTEGER NOT NULL, high INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS lifeWalletLookup ON lifeWalletHints(key,since);
         CREATE INDEX IF NOT EXISTS lifeWalletRules ON lifeWalletHints(walletId);
         CREATE TABLE IF NOT EXISTS lifeWalletLinks(
            walletId TEXT NOT NULL, entryId TEXT NOT NULL, choice TEXT NOT NULL,
            PRIMARY KEY(walletId,entryId)) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS lifeWalletReferences ON lifeWalletLinks(entryId,walletId);
         CREATE TABLE IF NOT EXISTS lifeWalletUndo(
            undoId TEXT NOT NULL, entryId TEXT NOT NULL, walletId TEXT NOT NULL, choice TEXT NOT NULL,
            PRIMARY KEY(undoId,entryId,walletId)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS lifeWalletState(
            id INTEGER PRIMARY KEY, generation BLOB NOT NULL);
         INSERT OR IGNORE INTO lifeWalletState VALUES(1,randomblob(32));
         CREATE INDEX IF NOT EXISTS lifeWalletTimeline ON lifeEntries(at,id,kind,cents)
            WHERE kind IN ('expense','income','refund','transfer')
              AND conflict=0 AND pending=0
              AND json_extract(entry,'$.refundOf') IS NULL;
         CREATE INDEX IF NOT EXISTS lifeWalletRefunds
            ON lifeEntries(json_extract(entry,'$.refundOf'),pending,cents)
            WHERE kind='refund' AND conflict=0 AND json_extract(entry,'$.refundOf') IS NOT NULL;
         CREATE VIEW IF NOT EXISTS lifeRefunds AS
            SELECT r.id,r.revision,r.at,r.cents,r.pending,
                   json_extract(r.entry,'$.refundOf') AS original,p.category,
                   p.id IS NOT NULL AND p.cycle IS NULL AND r.cycle IS NULL AS eligible,
                   p.id IS NOT NULL AND p.cycle IS NULL AND r.cycle IS NULL
                   AND r.cents IS NOT NULL AND r.cents<=p.cents AND CASE WHEN r.pending=1 THEN 1 WHEN (
                       SELECT coalesce(sum(s.cents),0) FROM lifeEntries s
                       WHERE s.kind='refund' AND s.conflict=0 AND s.pending=0 AND s.cycle IS NULL
                         AND s.cents<=p.cents AND (s.at,s.id)<=(r.at,r.id)
                         AND json_extract(s.entry,'$.refundOf') IS NOT NULL
                         AND json_extract(s.entry,'$.refundOf')=json_extract(r.entry,'$.refundOf')
                   )<=p.cents THEN 1 ELSE (
                       WITH RECURSIVE ordered AS (
                           SELECT row_number() OVER (ORDER BY s.at,s.id) AS seq,s.cents
                           FROM lifeEntries s
                           WHERE s.kind='refund' AND s.conflict=0 AND s.pending=0 AND s.cycle IS NULL
                             AND (s.at,s.id)<=(r.at,r.id)
                             AND json_extract(s.entry,'$.refundOf') IS NOT NULL
                             AND json_extract(s.entry,'$.refundOf')=p.id
                       ), balance(seq,remaining,accepted) AS (
                           SELECT 0,p.cents,0
                           UNION ALL
                           SELECT o.seq,b.remaining-CASE WHEN o.cents<=b.remaining THEN o.cents ELSE 0 END,
                                  o.cents<=b.remaining
                           FROM balance b JOIN ordered o ON o.seq=b.seq+1
                       )
                       SELECT accepted FROM balance ORDER BY seq DESC LIMIT 1
                   ) END AS valid
            FROM lifeEntries r LEFT JOIN lifeEntries p
              ON p.id=json_extract(r.entry,'$.refundOf') AND p.kind='expense'
             AND p.conflict=0 AND p.pending=0 AND json_extract(p.entry,'$.refundOf') IS NULL
            WHERE r.kind='refund' AND r.conflict=0 AND json_extract(r.entry,'$.refundOf') IS NOT NULL;
         CREATE VIEW IF NOT EXISTS lifeAmounts AS
            SELECT e.rowid AS rowid,e.*,
                   CASE WHEN e.kind='refund' THEN NOT EXISTS(
                       SELECT 1 FROM lifeRefunds r WHERE r.id=e.id AND NOT r.valid
                   ) ELSE 1 END AS resolved,
                   CASE WHEN e.kind='refund' AND json_extract(e.entry,'$.refundOf') IS NOT NULL
                        THEN (SELECT category FROM lifeRefunds r WHERE r.id=e.id)
                        ELSE e.category END AS expenseCategory
            FROM lifeEntries e;
         CREATE VIEW IF NOT EXISTS lifeWalletLedger AS
            SELECT id,revision,kind,at,cents,entry,
                   json_extract(entry,'$.refundOf') AS original
            FROM lifeEntries
            WHERE kind IN ('expense','income','refund','transfer')
              AND conflict=0 AND pending=0;
         CREATE VIEW IF NOT EXISTS lifeWalletTransactions AS
            SELECT id,revision,kind,at,cents,id AS rootId FROM lifeWalletLedger WHERE original IS NULL
            UNION ALL
            SELECT id,revision,'refund',at,cents,original FROM lifeRefunds WHERE pending=0 AND valid;",
    ).map_err(error)
}

pub(super) fn clear(db: &Connection) -> Result<()> {
    db.execute_batch(
        "DELETE FROM lifeWalletUndo;
         DELETE FROM lifeWalletHints;
         DELETE FROM lifeWalletLinks;
         DELETE FROM lifeWalletHistory;
         DELETE FROM lifeWallets;
         UPDATE lifeWalletState SET generation=randomblob(32);",
    )
    .map_err(error)
}

fn stale() -> TurnError {
    TurnError::busy("钱包、账单或预览已变化，请刷新后核对")
}

fn encode<T: serde::Serialize + ?Sized>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| serviceError())
}

fn definition(text: &str) -> Result<LifeWallet> {
    serde_json::from_str(text).map_err(|_| serviceError())
}

fn current(db: &Connection, id: &str, revision: &str) -> Result<LifeWallet> {
    let value = db
        .query_row(
            "SELECT definition FROM lifeWallets WHERE id=?1",
            [id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(error)?
        .ok_or_else(stale)?;
    let wallet = definition(&value)?;
    if wallet.revision.as_deref() != Some(revision) {
        return Err(stale());
    }
    Ok(wallet)
}

fn load(db: &Connection, id: &str) -> Result<Option<LifeEntry>> {
    db.query_row(
        "SELECT entry FROM lifeEntries WHERE id=?1 AND kind IN ('expense','income','refund','transfer')",
        [id],
        |row| decode(row.get(0)?),
    ).optional().map_err(error)
}

fn confirmed(entry: &LifeEntry) -> bool {
    entry.pending != Some(true) && entry.conflict != Some(true)
}

pub(super) fn isRoot(entry: &LifeEntry) -> bool {
    entry.refund_of.is_none()
        && matches!(
            entry.kind.as_str(),
            "expense" | "income" | "refund" | "transfer"
        )
}

pub(super) fn validateRefund(entry: &LifeEntry) -> Result<()> {
    if entry.refund_of.is_some() && entry.cycle.is_some() {
        return Err(TurnError::bad("关联原账的退款只能记录一次，请关闭重复"));
    }
    if let Some(original) = &entry.refund_of
        && (entry.kind != "refund"
            || entry.id.as_ref() == Some(original)
            || !super::validId(original))
    {
        return Err(TurnError::bad("请核对退款关联的原支出标识"));
    }
    Ok(())
}

// 同步时原支出可能晚到，或两端退款相加超过本金。按发生顺序抵减，超额的整笔交由本人核对。
pub(super) fn resolveRefund(db: &Connection, entry: &mut LifeEntry) -> Result<()> {
    let Some(original) = entry.refund_of.as_deref() else {
        return Ok(());
    };
    if let Some(expense) = load(db, original)?.filter(|row| row.kind == "expense") {
        entry.category = expense.category;
        entry.category_id = expense.category_id;
        entry.subcategory = expense.subcategory;
    }
    if entry.conflict != Some(true)
        && let Some(id) = &entry.id
    {
        let valid: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM lifeRefunds WHERE id=? AND valid)",
                [id],
                |r| r.get(0),
            )
            .map_err(error)?;
        if !valid {
            entry.pending = Some(true);
        }
    }
    Ok(())
}

// 本机按整批最终状态双向核对。设备按单笔交换，原账晚到时由视图暂缓抵减。
pub(super) fn validateRefunds(
    db: &Connection,
    mut expenses: HashSet<String>,
    changed: &[LifeEntry],
) -> Result<()> {
    expenses.extend(changed.iter().filter_map(|item| item.refund_of.clone()));
    if expenses.is_empty() {
        return Ok(());
    }
    let invalid: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM json_each(?1) k CROSS JOIN lifeRefunds r
             WHERE r.original=k.value AND (NOT r.eligible OR r.pending=0 AND NOT r.valid))",
            [encode(&expenses)?],
            |row| row.get(0),
        )
        .map_err(error)?;
    if invalid {
        return Err(TurnError::busy(
            "请先核对关联退款，原账须为已确认的支出且金额不少于累计退款",
        ));
    }
    Ok(())
}

fn choiceFor(db: &Connection, walletId: &str, entryId: &str) -> Result<String> {
    let choice = db
        .query_row(
            "SELECT choice FROM lifeWalletLinks WHERE walletId=?1 AND entryId=?2",
            [walletId, entryId],
            |row| row.get(0),
        )
        .optional()
        .map_err(error)?;
    Ok(choice.unwrap_or_else(|| "auto".into()))
}

// 关联退款在读取时继承原支出的归属。原账更正、删除、恢复和同步晚到均无需复制引用。
pub(super) fn changed(db: &Connection, id: &str, entry: Option<&LifeEntry>) -> Result<()> {
    let root = entry.filter(|item| isRoot(item));
    db.execute(
        "DELETE FROM lifeWalletLinks WHERE entryId=?1 AND (?2 OR choice='auto')",
        params![id, root.is_none()],
    )
    .map_err(error)?;
    let Some(item) = root.filter(|item| confirmed(item)) else {
        return Ok(());
    };
    let mut query = db
        .prepare_cached(
            "SELECT w.id,w.definition FROM lifeWallets w
         WHERE w.id IN (
            SELECT h.walletId FROM json_each(?1) k CROSS JOIN lifeWalletHints h
            WHERE h.key=k.value AND h.since<=?2 AND ?2<h.until AND ?3 BETWEEN h.low AND h.high
         ) AND NOT EXISTS (
            SELECT 1 FROM lifeWalletLinks l WHERE l.walletId=w.id AND l.entryId=?4
         )",
        )
        .map_err(error)?;
    let keys = encode(&rules::lookup(item))?;
    let mut rows = query
        .query(params![keys, item.at, item.cents, id])
        .map_err(error)?;
    let mut matched = Vec::<String>::new();
    while let Some(row) = rows.next().map_err(error)? {
        let wallet = definition(&row.get::<_, String>(1).map_err(error)?)?;
        if rules::decision(&wallet, item).included() {
            matched.push(row.get(0).map_err(error)?);
        }
    }
    if !matched.is_empty() {
        db.execute(
            "INSERT INTO lifeWalletLinks SELECT value,?1,'auto' FROM json_each(?2)",
            params![id, encode(&matched)?],
        )
        .map_err(error)?;
    }
    Ok(())
}

// 只保留主账当前可撤销批次的手动选择。空钱包标识表示该条目已快照。
pub(super) fn snapshot(db: &Connection, undoId: &str, id: &str) -> Result<()> {
    db.execute(
        "INSERT INTO lifeWalletUndo VALUES(?1,?2,'','saved')",
        [undoId, id],
    )
    .map_err(error)?;
    db.execute(
        "INSERT INTO lifeWalletUndo SELECT ?1,entryId,walletId,choice FROM lifeWalletLinks
         WHERE entryId=?2 AND choice<>'auto'",
        [undoId, id],
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn restore(db: &Connection, undoId: &str, id: &str) -> Result<()> {
    let saved: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM lifeWalletUndo WHERE undoId=?1 AND entryId=?2 AND walletId='')",
            [undoId, id],
            |row| row.get(0),
        )
        .map_err(error)?;
    if saved {
        db.execute("DELETE FROM lifeWalletLinks WHERE entryId=?1", [id])
            .map_err(error)?;
        db.execute(
            "INSERT INTO lifeWalletLinks SELECT u.walletId,u.entryId,u.choice
             FROM lifeWalletUndo u JOIN lifeWallets w ON w.id=u.walletId
             WHERE u.undoId=?1 AND u.entryId=?2",
            [undoId, id],
        )
        .map_err(error)?;
    }
    Ok(())
}

// 后续单独调整的归属应在撤销主账编辑后继续生效。撤销新增时原账已删除，恢复不会生成孤立引用。
fn keepChoice(db: &Connection, id: &str, selection: &LifeWalletChoice) -> Result<()> {
    db.execute(
        "DELETE FROM lifeWalletUndo WHERE entryId=?1 AND walletId=?2",
        params![id, selection.wallet_id],
    )
    .map_err(error)?;
    if selection.choice != "auto" {
        db.execute(
            "INSERT INTO lifeWalletUndo SELECT undoId,entryId,?2,?3 FROM lifeWalletUndo
             WHERE entryId=?1 AND walletId=''",
            params![id, selection.wallet_id, selection.choice],
        )
        .map_err(error)?;
    }
    Ok(())
}

fn single(items: &[LifeEntry]) -> Result<&LifeEntry> {
    let [entry] = items else {
        return Err(TurnError::bad("请选择一笔账单"));
    };
    if !matches!(
        entry.kind.as_str(),
        "expense" | "income" | "refund" | "transfer"
    ) {
        return Err(TurnError::bad("请选择收支、退款或转账"));
    }
    Ok(entry)
}

fn stored(db: &Connection, entry: &LifeEntry) -> Result<LifeEntry> {
    let id = entry.id.as_deref().ok_or_else(stale)?;
    let row = load(db, id)?.ok_or_else(stale)?;
    if row.revision.is_none() || row.revision != entry.revision {
        return Err(stale());
    }
    Ok(row)
}

pub(super) fn choose(
    db: &Connection,
    entry: &LifeEntry,
    choices: &[LifeWalletChoice],
) -> Result<()> {
    if choices.is_empty() {
        return Ok(());
    }
    applyChoices(db, entry, choices, false)
}

pub(super) fn applyChoices(
    db: &Connection,
    row: &LifeEntry,
    choices: &[LifeWalletChoice],
    standalone: bool,
) -> Result<()> {
    if !confirmed(row) || !isRoot(row) {
        return Err(TurnError::bad("请调整已确认的原账，关联退款跟随原支出"));
    }
    let id = row.id.as_deref().ok_or_else(stale)?;
    let mut updated = false;
    for selection in choices {
        let walletId = &selection.wallet_id;
        let mut wallet = current(db, walletId, &selection.revision)?;
        if choiceFor(db, walletId, id)? == selection.choice {
            continue;
        }
        if standalone {
            keepChoice(db, id, selection)?;
        }
        if selection.choice == "auto" {
            db.execute(
                "DELETE FROM lifeWalletLinks WHERE walletId=?1 AND entryId=?2",
                params![walletId, id],
            )
            .map_err(error)?;
        } else {
            db.execute(
                "INSERT INTO lifeWalletLinks VALUES(?1,?2,?3)
                 ON CONFLICT(walletId,entryId) DO UPDATE SET choice=excluded.choice",
                params![walletId, id, selection.choice],
            )
            .map_err(error)?;
        }
        // 同一笔主账的修订不会随单独调整归属而改变，钱包修订防止覆盖并发选择。
        wallet.revision = Some(newId());
        updated = true;
        db.execute(
            "UPDATE lifeWallets SET definition=?1 WHERE id=?2",
            params![encode(&wallet)?, walletId],
        )
        .map_err(error)?;
    }
    if updated && standalone {
        changed(db, id, Some(row))?;
    }
    Ok(())
}

fn matchesFor(db: &Connection, draft: &LifeEntry, result: &mut LifeResult) -> Result<()> {
    let original = if let Some(id) = &draft.refund_of {
        let expense = load(db, id)?
            .filter(|row| {
                row.kind == "expense" && row.cycle.is_none() && confirmed(row) && isRoot(row)
            })
            .ok_or_else(stale)?;
        let refunded: i64 = db
            .query_row(
                "SELECT coalesce(sum(cents),0) FROM lifeRefunds
                 WHERE original=?1 AND pending=0 AND valid AND id IS NOT ?2",
                params![id, draft.id],
                |row| row.get(0),
            )
            .map_err(error)?;
        if confirmed(draft)
            && draft.cents.ok_or_else(stale)? > expense.cents.ok_or_else(stale)? - refunded
        {
            return Err(TurnError::bad("累计退款不能超过原支出金额"));
        }
        Some(expense)
    } else {
        None
    };
    let root = original.as_ref().unwrap_or(draft);
    let mut stmt = db
        .prepare(
            "SELECT w.id,w.definition,coalesce(l.choice,'auto')
         FROM lifeWallets w LEFT JOIN lifeWalletLinks l ON l.walletId=w.id AND l.entryId=?1
         ORDER BY w.nameKey,w.id",
        )
        .map_err(error)?;
    let mut rows = stmt.query([&root.id]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let walletId: String = row.get(0).map_err(error)?;
        let wallet = definition(&row.get::<_, String>(1).map_err(error)?)?;
        let choice: String = row.get(2).map_err(error)?;
        let (included, reason) = if !confirmed(draft) {
            (false, "待确认或有冲突".to_owned())
        } else {
            match choice.as_str() {
                "include" => (true, "手动加入".to_owned()),
                "exclude" => (false, "手动排除".to_owned()),
                _ if super::cloud::rulePaused(db, "wallets", &walletId)? => {
                    (false, "规则有冲突，已暂停自动匹配".to_owned())
                }
                _ => {
                    let decision = rules::decision(&wallet, root);
                    (decision.included(), decision.reason())
                }
            }
        };
        result.wallet_matches.push(LifeWalletMatch {
            wallet_id: walletId,
            revision: wallet.revision.ok_or_else(serviceError)?,
            choice,
            included,
            reason: if original.is_some() {
                format!("跟随原支出，{reason}")
            } else {
                reason
            },
        });
    }
    result.total = result.wallet_matches.len() as i64;
    Ok(())
}

pub(super) fn remove(db: &Connection, wallet: &LifeWallet) -> Result<()> {
    let id = wallet.id.as_deref().ok_or_else(stale)?;
    let saved = current(db, id, wallet.revision.as_deref().ok_or_else(stale)?)?;
    if saved.name != wallet.name {
        return Err(stale());
    }
    db.execute("DELETE FROM lifeWalletUndo WHERE walletId=?1", [id])
        .map_err(error)?;
    db.execute("DELETE FROM lifeWalletLinks WHERE walletId=?1", [id])
        .map_err(error)?;
    db.execute("DELETE FROM lifeWalletHints WHERE walletId=?1", [id])
        .map_err(error)?;
    db.execute("DELETE FROM lifeWalletHistory WHERE walletId=?1", [id])
        .map_err(error)?;
    db.execute("DELETE FROM lifeWallets WHERE id=?1", [id])
        .map_err(error)?;
    db.execute("UPDATE lifeWalletState SET generation=randomblob(32)", [])
        .map_err(error)?;
    Ok(())
}

// 在打开数据库和请求去重前检查权限。单笔保存可以附带选择，其余主账操作不接受钱包参数。
pub(super) fn reading(command: &LifeCommand, access: Access) -> Result<Option<bool>> {
    let action = command.action.as_str();
    let read = match action {
        "walletList" | "walletHistory" | "walletView" | "walletMatch" | "walletPreview" => {
            Some(true)
        }
        "walletSave" | "walletRebuild" | "walletDelete" | "walletChoose" => Some(false),
        _ => None,
    };
    let choices = &command.wallet_choices;
    if read == Some(true) && !matches!(access, Access::Page | Access::Review)
        || (read == Some(false) || !choices.is_empty())
            && !matches!(access, Access::Page | Access::Ledger)
    {
        return Err(TurnError::forbidden(
            "请使用生活回顾查阅钱包、账本工具修改钱包",
        ));
    }
    if read.is_none()
        && (command.wallet.is_some()
            || !command.wallet_ids.is_empty()
            || command.wallet_token.is_some()
            || command.wallet_removed.is_some())
    {
        return Err(TurnError::bad("请单独提交钱包操作"));
    }
    if !choices.is_empty() {
        if !matches!(action, "walletChoose" | "save") || !isRoot(single(&command.items)?) {
            return Err(TurnError::bad("请逐笔调整原账的子钱包归属"));
        }
        let mut seen = HashSet::new();
        for selection in choices {
            if !seen.insert(&selection.wallet_id)
                || !matches!(selection.choice.as_str(), "auto" | "include" | "exclude")
            {
                return Err(TurnError::bad("请为每个子钱包选择一次加入、排除或跟随规则"));
            }
        }
    }
    Ok(read)
}

pub(super) fn run(
    db: &Connection,
    command: &LifeCommand,
    access: Access,
    result: &mut LifeResult,
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let action = command.action.as_str();
    if command.upload.is_some()
        || !command.pages.is_empty()
        || command.origin.is_some()
        || !matches!(action, "walletPreview" | "walletSave" | "walletRebuild")
            && command.wallet_token.is_some()
        || !matches!(action, "walletMatch" | "walletChoose") && !command.items.is_empty()
        || !matches!(action, "walletView" | "walletHistory") && !command.wallet_ids.is_empty()
        || !matches!(
            action,
            "walletSave" | "walletRebuild" | "walletPreview" | "walletDelete"
        ) && command.wallet.is_some()
        || action != "walletView" && (command.start.is_some() || command.end.is_some())
        || action != "walletPreview" && command.wallet_removed == Some(true)
    {
        return Err(TurnError::bad("请核对钱包操作参数"));
    }
    checkCancel(cancel)?;
    let draft = || {
        command
            .wallet
            .as_ref()
            .ok_or_else(|| TurnError::bad("请提供子钱包规则"))
    };
    match action {
        "walletList" | "walletHistory" => views::list(db, command, access, result)?,
        "walletView" => views::view(db, command, access, result, cancel)?,
        "walletPreview" | "walletSave" | "walletRebuild" => {
            views::preview(db, command, access, draft()?.clone(), result, cancel)?;
        }
        "walletDelete" => remove(db, draft()?)?,
        "walletMatch" => {
            let mut entry = single(&command.items)?.clone();
            if entry.id.is_some() || entry.revision.is_some() {
                let saved = stored(db, &entry)?;
                if access != Access::Page || super::category::sameBill(&saved, &entry) {
                    return matchesFor(db, &saved, result);
                }
            }
            let confirming = access == Access::Page && entry.pending != Some(true);
            super::category::classify(db, &mut entry, confirming)?;
            super::validate(&mut entry)?;
            matchesFor(db, &entry, result)?;
        }
        "walletChoose" => {
            let entry = stored(db, single(&command.items)?)?;
            if command.wallet_choices.is_empty() {
                return Err(TurnError::bad("请选择需要调整的子钱包"));
            }
            applyChoices(db, &entry, &command.wallet_choices, true)?;
            if access == Access::Page {
                matchesFor(db, &entry, result)?;
            }
        }
        _ => return Err(TurnError::bad("未知钱包操作")),
    }
    checkCancel(cancel)
}
