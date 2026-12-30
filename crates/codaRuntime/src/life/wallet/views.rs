//! 预览和生效都从当前主账计算。规则、手动选择与命中账单的任何修订变化都需要重新预览。
use super::{
    Access, CancellationToken, Connection, LifeCommand, LifeEntry, LifeResult, LifeWallet, Result,
    TurnError, checkCancel, current, decode, definition, encode, error, newId, resolveRefund, rules,
    stale,
};
use crate::life::{calendar, review::add};
use chrono::Utc;
use coda_contracts::LifeWalletSummary;
use rusqlite::params;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

fn page(command: &LifeCommand, access: Access) -> Result<std::ops::Range<i64>> {
    let max = if access == Access::Page { 1000 } else { 50 };
    let limit = command.limit.unwrap_or(max);
    let offset = command.offset.unwrap_or(0);
    if !(1..=max).contains(&limit) || offset < 0 || offset > i64::MAX - limit {
        return Err(TurnError::bad("请核对钱包分页参数"));
    }
    Ok(offset..offset + limit)
}

fn selected(db: &Connection, ids: &[String]) -> Result<String> {
    let values = encode(ids)?;
    let missing: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM json_each(?1) k
         WHERE NOT EXISTS(SELECT 1 FROM lifeWallets w WHERE w.id=k.value))",
            [&values],
            |row| row.get(0),
        )
        .map_err(error)?;
    if missing {
        return Err(stale());
    }
    Ok(values)
}

pub(super) fn list(
    db: &Connection,
    command: &LifeCommand,
    access: Access,
    result: &mut LifeResult,
) -> Result<()> {
    let range = page(command, access)?;
    let (sql, id) = if command.action == "walletHistory" {
        let [id] = command.wallet_ids.as_slice() else {
            return Err(TurnError::bad("请选择一个子钱包查看历史"));
        };
        selected(db, &command.wallet_ids)?;
        result.total = db
            .query_row(
                "SELECT 1+count(*) FROM lifeWalletHistory WHERE walletId=?1",
                [id],
                |row| row.get(0),
            )
            .map_err(error)?;
        (
            "SELECT definition,NULL AS seq FROM lifeWallets WHERE id=?1
          UNION ALL SELECT definition,seq FROM lifeWalletHistory WHERE walletId=?1
          ORDER BY seq DESC NULLS FIRST LIMIT ?2 OFFSET ?3",
            id.as_str(),
        )
    } else {
        result.total = db
            .query_row("SELECT count(*) FROM lifeWallets", [], |row| row.get(0))
            .map_err(error)?;
        (
            "SELECT definition FROM lifeWallets ORDER BY nameKey,id LIMIT ?2 OFFSET ?3",
            "",
        )
    };
    let mut stmt = db.prepare(sql).map_err(error)?;
    let mut rows = stmt
        .query(params![id, range.end - range.start, range.start])
        .map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        result
            .wallets
            .push(definition(&row.get::<_, String>(0).map_err(error)?)?);
    }
    Ok(())
}

fn totals(result: &LifeResult, first: Option<i64>, last: Option<i64>) -> Result<LifeWalletSummary> {
    let mut net = result.income;
    add(&mut net, -result.expense)?;
    Ok(LifeWalletSummary {
        net,
        first_at: first,
        last_at: last,
        added: None,
        removed: None,
    })
}

fn details(db: &Connection, mut rows: rusqlite::Rows<'_>) -> Result<Vec<LifeEntry>> {
    let mut items = Vec::new();
    while let Some(row) = rows.next().map_err(error)? {
        let mut entry = decode(row.get(0).map_err(error)?).map_err(error)?;
        if entry.refund_of.is_some() {
            resolveRefund(db, &mut entry)?;
        }
        items.push(entry);
    }
    Ok(items)
}

#[derive(serde::Serialize)]
struct CycleHit {
    id: String,
    first: i64,
    last: i64,
    count: i64,
}

fn cycleWallets(db: &Connection, ids: &str) -> Result<Vec<(String, LifeWallet)>> {
    let mut wallets = Vec::new();
    let mut definitions = db
        .prepare(
            "SELECT id,definition FROM lifeWallets WHERE id IN (SELECT value FROM json_each(?1))",
        )
        .map_err(error)?;
    let mut rows = definitions.query([ids]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let id: String = row.get(0).map_err(error)?;
        let mut wallet = definition(&row.get::<_, String>(1).map_err(error)?)?;
        if super::super::cloud::rulePaused(db, "wallets", &id)? {
            wallet.enabled = false;
        }
        wallets.push((id, wallet));
    }
    Ok(wallets)
}

// 自动关联只记录原账时刻的判断。周期账沿用手动选择，每次发生时再对所选钱包取并集。
fn recurring(
    db: &Connection,
    ids: &str,
    start: i64,
    end: i64,
    cancel: Option<&CancellationToken>,
) -> Result<Vec<CycleHit>> {
    let wallets = cycleWallets(db, ids)?;
    let mut links = db
        .prepare(
            "SELECT walletId,choice='include' FROM lifeWalletLinks
             WHERE entryId=?1 AND choice<>'auto'",
        )
        .map_err(error)?;
    let mut cycles = db
        .prepare(
            "SELECT id,entry FROM lifeWalletLedger WHERE original IS NULL
             AND id IN (SELECT id FROM lifeEntries WHERE cycle IS NOT NULL AND at<?1)",
        )
        .map_err(error)?;
    let mut rows = cycles.query([end]).map_err(error)?;
    let mut hits = Vec::new();
    let mut manual = HashMap::<String, bool>::new();
    while let Some(row) = rows.next().map_err(error)? {
        checkCancel(cancel)?;
        let id: String = row.get(0).map_err(error)?;
        manual.clear();
        if !wallets.is_empty() {
            let mut choices = links.query([&id]).map_err(error)?;
            while let Some(choice) = choices.next().map_err(error)? {
                manual.insert(choice.get(0).map_err(error)?, choice.get(1).map_err(error)?);
            }
        }
        let includeAll = wallets.is_empty()
            || wallets.iter().any(|(id, _)| manual.get(id) == Some(&true));
        let automatic: Vec<_> = wallets
            .iter()
            .filter(|(id, wallet)| !manual.contains_key(id) && wallet.enabled)
            .map(|(_, wallet)| wallet)
            .collect();
        if !includeAll && automatic.is_empty() {
            continue;
        }
        let entry = decode(row.get(1).map_err(error)?).map_err(error)?;
        if end - start.max(entry.at) > 3660 * 86_400_000 {
            return Err(TurnError::bad("周期统计每次最多查询十年"));
        }
        let mut hit = CycleHit {
            id,
            first: end,
            last: start,
            count: 0,
        };
        for at in calendar::occurrences(&entry, start, end) {
            checkCancel(cancel)?;
            if includeAll
                || automatic
                    .iter()
                    .any(|wallet| rules::decisionAt(wallet, &entry, at).included())
            {
                hit.first = hit.first.min(at);
                hit.last = at;
                hit.count += 1;
            }
        }
        if hit.count > 0 {
            hits.push(hit);
        }
    }
    Ok(hits)
}

pub(super) fn view(
    db: &Connection,
    command: &LifeCommand,
    access: Access,
    result: &mut LifeResult,
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let range = page(command, access)?;
    let start = command.start.unwrap_or(0);
    let end = command.end.unwrap_or(rules::endOfTime);
    if start < 0 || start >= end || end > rules::endOfTime {
        return Err(TurnError::bad("请核对钱包起止日期"));
    }
    let ids = selected(db, &command.wallet_ids)?;
    // 与生活列表一致，只在指定结束时间时展开。金额按发生次数计，分页按原账时间和标识。
    let hits = if command.end.is_some() {
        Some(encode(&recurring(db, &ids, start, end, cancel)?)?)
    } else {
        None
    };
    let source = "FROM (
        SELECT id,at,kind,cents,at AS firstAt,at AS lastAt FROM lifeWalletTransactions
        WHERE at>=?1 AND at<?2
          AND (?4 IS NULL OR id<>rootId OR id NOT IN (
              SELECT id FROM lifeEntries WHERE cycle IS NOT NULL AND at>=?1 AND at<?2
          ))
          AND (?3='[]' OR rootId IN (
              SELECT entryId FROM lifeWalletLinks
              WHERE walletId IN (SELECT value FROM json_each(?3)) AND choice<>'exclude'
          ))
        UNION ALL
        SELECT e.id,e.at,e.kind,e.cents*json_extract(h.value,'$.count'),
               json_extract(h.value,'$.first'),json_extract(h.value,'$.last')
        FROM json_each(?4) h JOIN lifeEntries e ON e.id=json_extract(h.value,'$.id')
    )";
    let summary = format!(
        "SELECT count(*),min(firstAt),max(lastAt),
            coalesce(sum(CASE WHEN kind='income' THEN cents ELSE 0 END),0),
            coalesce(sum(CASE kind WHEN 'expense' THEN cents WHEN 'refund' THEN -cents ELSE 0 END),0)
         {source}"
    );
    let (total, first, last, income, expense) = db
        .query_row(&summary, params![start, end, ids, hits], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .map_err(error)?;
    add(&mut result.income, income)?;
    add(&mut result.expense, expense)?;
    result.total = total;
    result.wallet_summary = Some(totals(result, first, last)?);
    checkCancel(cancel)?;
    if range.start >= total {
        return Ok(());
    }
    let detail = format!(
        "SELECT e.entry FROM (
            SELECT id,at {source} ORDER BY at DESC,id DESC LIMIT ?5 OFFSET ?6
         ) p JOIN lifeEntries e ON e.id=p.id ORDER BY p.at DESC,p.id DESC"
    );
    let mut stmt = db.prepare(&detail).map_err(error)?;
    let rows = stmt
        .query(params![
            start,
            end,
            ids,
            hits,
            range.end - range.start,
            range.start
        ])
        .map_err(error)?;
    result.items = details(db, rows)?;
    Ok(())
}

// 只取当前钱包适用时间内未手动选择的原账。逐行读取，重算过程中只保留命中的 ID。
pub(in crate::life) fn automatic(
    db: &Connection,
    wallet: &LifeWallet,
    cancel: Option<&CancellationToken>,
) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    let hints = rules::hints(wallet);
    let Some(since) = hints.iter().map(|hint| hint.since).min() else {
        return Ok(ids);
    };
    let until = hints.iter().map(|hint| hint.until).max().unwrap_or(since);
    let low = hints.iter().map(|hint| hint.low).min();
    let high = hints.iter().map(|hint| hint.high).max();
    let mut stmt = db
        .prepare(
            "SELECT e.id,e.entry FROM lifeWalletLedger e
         WHERE e.at>=?1 AND e.at<?2 AND e.cents BETWEEN ?3 AND ?4
         AND e.original IS NULL AND NOT EXISTS (
            SELECT 1 FROM lifeWalletLinks l
            WHERE l.walletId=?5 AND l.entryId=e.id AND l.choice<>'auto'
         ) ORDER BY e.at,e.id",
        )
        .map_err(error)?;
    let mut rows = stmt
        .query(params![since, until, low, high, wallet.id])
        .map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        checkCancel(cancel)?;
        let entry = decode(row.get(1).map_err(error)?).map_err(error)?;
        if rules::decision(wallet, &entry).included() {
            ids.push(row.get(0).map_err(error)?);
        }
    }
    Ok(ids)
}

fn fingerprint(db: &Connection, wallet: &LifeWallet, old: Option<&LifeWallet>) -> Result<Sha256> {
    let generation: Vec<u8> = db
        .query_row(
            "SELECT generation FROM lifeWalletState WHERE id=1",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    let mut binding = wallet.clone();
    // 新选“现在”按确认时刻落界。期间跨过一笔交易会改变下方按修订计算的摘要。
    if wallet.scope == "now"
        && old.is_none_or(|previous| previous.start != wallet.start || previous.scope != "now")
    {
        binding.start = None;
    }
    let mut digest = Sha256::new();
    digest.update(generation);
    digest.update(encode(&binding)?);
    Ok(digest)
}

fn projected(
    db: &Connection,
    command: &LifeCommand,
    range: std::ops::Range<i64>,
    ids: &[String],
    digest: &mut Sha256,
    result: &mut LifeResult,
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let id = command
        .wallet
        .as_ref()
        .and_then(|wallet| wallet.id.as_deref());
    let mut stmt = db
        .prepare(
            "WITH membership AS (
            SELECT entryId AS id,1 AS was,choice='include' AS active
            FROM lifeWalletLinks WHERE walletId=?1 AND choice<>'exclude'
            UNION ALL SELECT value,0,1 FROM json_each(?2)
         ), combined AS (
            SELECT id,max(was) AS was,max(active) AS active FROM membership GROUP BY id
         )
         SELECT t.id,t.revision,t.kind,t.at,t.cents,m.was,m.active
         FROM combined m JOIN lifeWalletTransactions t ON t.rootId=m.id
         ORDER BY t.at DESC,t.id DESC",
        )
        .map_err(error)?;
    let mut rows = stmt.query(params![id, encode(ids)?]).map_err(error)?;
    let mut first = None;
    let mut last = None;
    let mut added = 0;
    let mut removed = 0;
    let mut pageIds = Vec::new();
    let removals = command.action == "walletPreview" && command.wallet_removed == Some(true);
    while let Some(row) = rows.next().map_err(error)? {
        checkCancel(cancel)?;
        let entryId: String = row.get(0).map_err(error)?;
        let revision: String = row.get(1).map_err(error)?;
        let was: bool = row.get(5).map_err(error)?;
        let active: bool = row.get(6).map_err(error)?;
        digest.update(encode(&(&entryId, revision, was, active))?);
        added += i64::from(active && !was);
        removed += i64::from(was && !active);
        if active == removals {
            continue;
        }
        let kind: String = row.get(2).map_err(error)?;
        let at: i64 = row.get(3).map_err(error)?;
        let cents: i64 = row.get(4).map_err(error)?;
        match kind.as_str() {
            "income" => add(&mut result.income, cents)?,
            "expense" => add(&mut result.expense, cents)?,
            "refund" => add(&mut result.expense, -cents)?,
            _ => (),
        }
        last.get_or_insert(at);
        first = Some(at);
        if command.action == "walletPreview" && range.contains(&result.total) {
            pageIds.push(entryId);
        }
        result.total += 1;
    }
    let mut summary = totals(result, first, last)?;
    summary.added = Some(added);
    summary.removed = Some(removed);
    result.wallet_summary = Some(summary);
    if !pageIds.is_empty() {
        let mut detail = db.prepare_cached(
            "SELECT e.entry FROM json_each(?1) p JOIN lifeEntries e ON e.id=p.value ORDER BY p.key",
        ).map_err(error)?;
        let rows = detail.query([encode(&pageIds)?]).map_err(error)?;
        result.items = details(db, rows)?;
    }
    Ok(())
}

pub(in crate::life) fn publish(
    db: &Connection,
    wallet: &mut LifeWallet,
    ids: &[String],
    now: i64,
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let id = wallet.id.get_or_insert_with(newId).clone();
    db.execute(
        "INSERT INTO lifeWalletHistory(walletId,definition)
         SELECT id,definition FROM lifeWallets WHERE id=?1",
        [&id],
    )
    .map_err(error)?;
    replaceAutomatic(db, wallet, ids, cancel)?;
    wallet.revision = Some(newId());
    wallet.updated_at = Some(now);
    db.execute(
        "INSERT INTO lifeWallets VALUES(?1,?2,?3)
         ON CONFLICT(id) DO UPDATE SET nameKey=excluded.nameKey,definition=excluded.definition",
        params![id, wallet.name.to_lowercase(), encode(wallet)?],
    )
    .map_err(error)?;
    Ok(())
}

// 解除云端冲突只恢复自动匹配，不修改本人保存的规则、修订和历史。
pub(in crate::life) fn replaceAutomatic(
    db: &Connection,
    wallet: &LifeWallet,
    ids: &[String],
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let id = wallet.id.as_deref().ok_or_else(stale)?;
    db.execute("DELETE FROM lifeWalletHints WHERE walletId=?1", [id])
        .map_err(error)?;
    for hint in rules::hints(wallet) {
        db.execute(
            "INSERT INTO lifeWalletHints VALUES(?1,?2,?3,?4,?5,?6)",
            params![id, hint.key, hint.since, hint.until, hint.low, hint.high],
        )
        .map_err(error)?;
    }
    db.execute(
        "DELETE FROM lifeWalletLinks WHERE walletId=?1 AND choice='auto'",
        [id],
    )
    .map_err(error)?;
    let mut insert = db
        .prepare_cached("INSERT INTO lifeWalletLinks SELECT ?1,value,'auto' FROM json_each(?2)")
        .map_err(error)?;
    for chunk in ids.chunks(512) {
        checkCancel(cancel)?;
        insert.execute(params![id, encode(chunk)?]).map_err(error)?;
    }
    Ok(())
}

pub(super) fn preview(
    db: &Connection,
    command: &LifeCommand,
    access: Access,
    mut wallet: LifeWallet,
    result: &mut LifeResult,
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let range = page(command, access)?;
    if command.action != "walletPreview"
        && command
            .wallet_token
            .as_ref()
            .is_none_or(|token| token.len() != 64)
    {
        return Err(stale());
    }
    let old = match (wallet.id.as_deref(), wallet.revision.as_deref()) {
        (Some(id), Some(revision)) => Some(current(db, id, revision)?),
        (None, None) => None,
        _ => return Err(stale()),
    };
    let now = Utc::now().timestamp_millis();
    rules::normalize(&mut wallet, old.as_ref(), now)?;
    if command.action == "walletRebuild"
        && encode(old.as_ref().ok_or_else(stale)?)? != encode(&wallet)?
    {
        return Err(TurnError::bad(
            "重算请使用当前规则，修改规则请重新预览并保存",
        ));
    }
    let duplicate: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM lifeWallets WHERE nameKey=?1 AND id IS NOT ?2)",
            params![wallet.name.to_lowercase(), wallet.id],
            |row| row.get(0),
        )
        .map_err(error)?;
    if duplicate {
        return Err(TurnError::busy("已有同名子钱包，请重新命名"));
    }
    let ids = automatic(db, &wallet, cancel)?;
    let mut digest = fingerprint(db, &wallet, old.as_ref())?;
    projected(db, command, range, &ids, &mut digest, result, cancel)?;
    let token = format!("{:x}", digest.finalize());
    if command
        .wallet_token
        .as_ref()
        .is_some_and(|expected| expected != &token)
    {
        return Err(stale());
    }
    if command.action == "walletPreview" {
        result.wallet_token = Some(token);
    } else {
        publish(db, &mut wallet, &ids, now, cancel)?;
    }
    result.wallets.push(wallet);
    Ok(())
}
