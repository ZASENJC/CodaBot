//! 调用方在同一读事务中加载撤销范围并查询。rowid 只在该快照内回查，跨页排序用记录标识。
use super::{
    Access, Book, LifeCommand, LifeEntry, LifeResult, Result, TurnError, calendar,
    database::{decode, error, referenced, visibleEntry},
    review,
};
use rusqlite::{Connection, params_from_iter, types::Value};
use std::collections::BinaryHeap;

pub(super) fn result(book: &Book, access: Access, items: Vec<LifeEntry>) -> LifeResult {
    let undo = book.undo.as_ref().filter(|undo| {
        undo.before.iter().all(|(id, old)| {
            old.iter()
                .chain(book.entries.get(id))
                .all(|item| access.allows(&item.kind))
        })
    });
    LifeResult {
        categories: Vec::new(),
        category_suggestions: Vec::new(),
        category_preview: None,
        preferences: Vec::new(),
        preference_preview: None,
        learning_enabled: None,
        wallets: Vec::new(),
        wallet_matches: Vec::new(),
        wallet_summary: None,
        wallet_token: None,
        receipt_settings: None,
        cloud_status: None,
        cloud_token: None,
        report: None,
        total: items.len() as i64,
        items,
        income: 0,
        expense: 0,
        budget: 0,
        pending_count: 0,
        pending_cents: 0,
        file: None,
        peers: Vec::new(),
        conflicts: Vec::new(),
        stamp: book.stamp.clone(),
        undo_id: undo.map(|u| u.id.clone()),
    }
}

// 只拼接固定的筛选条件，记录内容、权限范围和分页参数都走绑定。
#[derive(Clone, Default)]
struct Filter {
    sql: String,
    args: Vec<Value>,
}

impl Filter {
    fn and<const N: usize>(&mut self, clause: &'static str, args: [Value; N]) {
        self.sql.push_str(" AND ");
        self.sql.push_str(clause);
        self.args.extend(args);
    }

    fn scope(command: &LifeCommand, access: Access) -> Result<Self> {
        let mut filter = Self::default();
        if let Some(kinds) = &command.kind {
            // 列表页按用途成组展示，用逗号列出多个分类，逐个核对权限。
            let kinds: Vec<_> = kinds.split(',').collect();
            for kind in &kinds {
                access.check(kind)?;
            }
            // 单个分类沿用分类时间索引的顺序，多个才需要归并。
            if let [kind] = kinds[..] {
                filter.and("kind = ?", [kind.to_owned().into()]);
            } else {
                filter.and(
                    "kind IN (SELECT value FROM json_each(?))",
                    [serde_json::json!(kinds).to_string().into()],
                );
            }
        } else if !matches!(access, Access::Page | Access::Review) {
            filter.and(
                "kind IN (SELECT value FROM json_each(?))",
                [serde_json::json!(access.kinds()).to_string().into()],
            );
        }
        Ok(filter)
    }

    fn related(&mut self, db: &Connection, id: &str, access: Access) -> Result<()> {
        let base = referenced(db, id)?
            .filter(|item| access.allows(&item.kind))
            .ok_or_else(|| TurnError::busy("原记录已变化"))?;
        let peer = base.transfer_peer.as_ref();
        let links = [
            base.id.as_ref(),
            base.group.as_ref(),
            peer.map(|row| &row.id),
            peer.and_then(|row| row.group.as_ref()),
        ];
        let links = serde_json::json!(links).to_string();
        let mut tags = base.tags;
        if let Some(peer) = peer {
            tags.extend(peer.tags.iter().cloned());
        }
        self.and(
            "id <> ? AND (
                id = ? OR json_extract(entry, '$.refundOf') = ?
                OR EXISTS (SELECT 1 FROM json_each(?) WHERE value IN
                    (lifeEntries.id,peerId,json_extract(entry,'$.group'),json_extract(entry,'$.transferPeer.group')))
                OR assetDigest = ?
                OR json_extract(entry, '$.link') = ? OR json_extract(entry, '$.address') = ?
                OR EXISTS (SELECT 1 FROM json_each(?) WHERE value IN
                    (SELECT value FROM json_each(entry,'$.tags')
                     UNION ALL SELECT value FROM json_each(entry,'$.transferPeer.tags')))
            )",
            [
                base.id.ok_or_else(super::serviceError)?.into(),
                base.refund_of.map_or(Value::Null, Value::Text),
                id.to_owned().into(),
                links.into(),
                base.asset
                    .map_or(Value::Null, |asset| Value::Text(asset.digest)),
                base.link.map_or(Value::Null, Value::Text),
                base.address
                    .filter(|s| !s.is_empty())
                    .map_or(Value::Null, Value::Text),
                serde_json::json!(tags).to_string().into(),
            ],
        );
        Ok(())
    }

    // SQLite 内置 lower 只转换 ASCII。按需投影可检索字段，用 Rust 处理 Unicode。
    fn search(&self, db: &Connection, terms: &[&str]) -> Result<Vec<i64>> {
        let fields = if terms.is_empty() {
            ""
        } else if terms.iter().all(|term| term.starts_with('#')) {
            ", json_extract(entry, '$.tags'), json_extract(entry, '$.transferPeer.tags')"
        } else {
            ", json_extract(entry, '$.tags'), json_extract(entry, '$.transferPeer.tags'),
               json_extract(entry, '$.title'), json_extract(entry, '$.body'),
               json_extract(entry, '$.source'), category, account, json_extract(entry, '$.destination'),
               json_extract(entry, '$.subcategory'), json_extract(entry, '$.categoryId'),
               json_extract(entry, '$.merchant'), json_extract(entry, '$.counterparty'),
               json_extract(entry, '$.direction'), json_extract(entry, '$.purpose'),
               json_extract(entry, '$.transactionId'), json_extract(entry, '$.channel'),
               json_extract(entry, '$.group'), json_extract(entry, '$.link'), json_extract(entry, '$.code'),
               json_extract(entry, '$.address'), json_extract(entry, '$.asset.name'), id,
               json_extract(entry, '$.transferPeer.id'), json_extract(entry, '$.transferPeer.title'),
               json_extract(entry, '$.transferPeer.body'), json_extract(entry, '$.transferPeer.source'),
               json_extract(entry, '$.transferPeer.channel'), json_extract(entry, '$.transferPeer.transactionId'),
               json_extract(entry, '$.transferPeer.group'), json_extract(entry, '$.transferPeer.merchant'),
               json_extract(entry, '$.transferPeer.counterparty'), json_extract(entry, '$.transferPeer.purpose')"
        };
        let sql = format!("SELECT rowid{fields} FROM lifeEntries WHERE 1{}", self.sql);
        let mut statement = db.prepare(&sql).map_err(error)?;
        let mut rows = statement
            .query(params_from_iter(&self.args))
            .map_err(error)?;
        let mut ids = Vec::<i64>::new();
        while let Some(row) = rows.next().map_err(error)? {
            if terms.is_empty() || matchesText(row, terms).map_err(error)? {
                ids.push(row.get(0).map_err(error)?);
            }
        }
        Ok(ids)
    }
}

fn matchesText(row: &rusqlite::Row<'_>, terms: &[&str]) -> rusqlite::Result<bool> {
    let mut tags = Vec::<String>::new();
    for index in 1..=2 {
        let Some(text) = row.get::<_, Option<String>>(index)? else {
            continue;
        };
        let values: Vec<String> = serde_json::from_str(&text).map_err(|cause| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(cause),
            )
        })?;
        tags.extend(values.iter().map(|tag| tag.to_lowercase()));
    }
    let mut remaining = terms.to_vec();
    remaining.retain(|term| {
        if let Some(tag) = term.strip_prefix('#') {
            !tags.iter().any(|value| value == tag)
        } else {
            !tags.iter().any(|value| value.contains(*term))
        }
    });
    if remaining.iter().any(|term| term.starts_with('#')) {
        return Ok(false);
    }
    for index in 3..row.as_ref().column_count() {
        if remaining.is_empty() {
            break;
        }
        if let Some(text) = row.get::<_, Option<String>>(index)? {
            let text = text.to_lowercase();
            remaining.retain(|term| !text.contains(*term));
        }
    }
    Ok(remaining.is_empty())
}

// 期限跨入本期的旧记录按原时间排序。周期记录只占一个列表位置，金额按命中次数计。
fn period(
    db: &Connection,
    filter: &mut Filter,
    start: i64,
    end: i64,
    expand: bool,
    result: &mut LifeResult,
) -> Result<Vec<i64>> {
    let mut extra = Vec::new();
    if expand {
        let sql = format!(
            "SELECT rowid, at, json_extract(entry, '$.anchor'), cycle, kind, cents,
                    conflict, pending OR NOT resolved
             FROM lifeAmounts WHERE cycle IS NOT NULL AND at < ?{}",
            filter.sql
        );
        let mut statement = db.prepare(&sql).map_err(error)?;
        let endValue = Value::Integer(end);
        let args = std::iter::once(&endValue).chain(&filter.args);
        let mut rows = statement.query(params_from_iter(args)).map_err(error)?;
        while let Some(row) = rows.next().map_err(error)? {
            let at = row.get(1).map_err(error)?;
            if end - start.max(at) > 3660 * 86_400_000 {
                return Err(TurnError::bad("周期统计每次最多查询十年"));
            }
            let anchor = row.get(2).map_err(error)?;
            let cycle: String = row.get(3).map_err(error)?;
            let mut dates = calendar::dates(at, anchor, Some(&cycle), start, end);
            if dates.next().is_none() {
                continue;
            }
            extra.push(row.get::<_, i64>(0).map_err(error)?);
            if row.get::<_, bool>(6).map_err(error)? {
                continue;
            }
            let cents: Option<i64> = row.get(5).map_err(error)?;
            if row.get::<_, bool>(7).map_err(error)? {
                // 待确认按命中的原账计一次，确认后再按周期展开收支。
                result.pending_count += 1;
                review::add(&mut result.pending_cents, cents.unwrap_or_default())?;
                continue;
            }
            let Some(cents) = cents else { continue };
            let kind: String = row.get(4).map_err(error)?;
            let (total, delta) = match kind.as_str() {
                "income" => (&mut result.income, cents),
                "expense" => (&mut result.expense, cents),
                "refund" => (&mut result.expense, -cents),
                "budget" => (&mut result.budget, cents),
                _ => continue,
            };
            review::add(total, delta * (1 + dates.count() as i64))?;
        }
        filter.and("cycle IS NULL", []);
    }
    if start > 0 {
        let sql = format!(
            "SELECT rowid FROM lifeEntries
             WHERE kind IN ('parking','parcel','belonging') AND until >= ? AND until < ? AND at < ?{}",
            filter.sql
        );
        let mut statement = db.prepare(&sql).map_err(error)?;
        let bounds = [
            Value::Integer(start),
            Value::Integer(end),
            Value::Integer(start),
        ];
        let args = bounds.iter().chain(&filter.args);
        let rows = statement
            .query_map(params_from_iter(args), |row| row.get::<_, i64>(0))
            .map_err(error)?;
        for row in rows {
            extra.push(row.map_err(error)?);
        }
    }
    if start > 0 || expand {
        filter.and("at >= ? AND at < ?", [start.into(), end.into()]);
    }
    Ok(extra)
}

fn page(
    db: &Connection,
    mut filter: Filter,
    extra: &[i64],
    offset: i64,
    limit: i64,
    result: &mut LifeResult,
) -> Result<()> {
    let totals = format!(
        "SELECT COUNT(*),
                COALESCE(SUM(cents) FILTER (WHERE conflict = 0 AND pending = 0 AND kind = 'income'), 0),
                COALESCE(SUM(CASE kind WHEN 'expense' THEN cents WHEN 'refund' THEN -cents END)
                         FILTER (WHERE conflict = 0 AND pending = 0 AND resolved), 0),
                COALESCE(SUM(cents) FILTER (WHERE conflict = 0 AND pending = 0 AND kind = 'budget'), 0),
                COUNT(*) FILTER (WHERE conflict = 0 AND (pending = 1 OR NOT resolved)),
                COALESCE(SUM(cents) FILTER (WHERE conflict = 0 AND (pending = 1 OR NOT resolved)), 0)
         FROM lifeAmounts WHERE 1{}",
        filter.sql
    );
    let [count, income, expense, budget, pendingCount, pendingCents] = db
        .query_row(&totals, params_from_iter(&filter.args), |row| {
            Ok([
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ])
        })
        .map_err(error)?;
    result.total = count + extra.len() as i64;
    review::add(&mut result.income, income)?;
    review::add(&mut result.expense, expense)?;
    review::add(&mut result.budget, budget)?;
    result.pending_count += pendingCount;
    review::add(&mut result.pending_cents, pendingCents)?;
    if offset >= result.total {
        return Ok(());
    }

    // 按置顶两档分别定位时间范围，按标识打破同刻并列，分页后才取正文。
    let mut keys = format!(
        "SELECT rowid AS record, pinned, at, id FROM lifeEntries WHERE pinned IN (0, 1){}",
        filter.sql
    );
    if !extra.is_empty() {
        keys.push_str(
            " UNION ALL SELECT rowid, pinned, at, id FROM lifeEntries
              WHERE rowid IN (SELECT value FROM json_each(?))",
        );
        filter
            .args
            .push(serde_json::json!(extra).to_string().into());
    }
    let sql = format!(
        "WITH page AS ({keys} ORDER BY pinned DESC, at DESC, id LIMIT ? OFFSET ?)
         SELECT e.entry,e.conflict FROM page JOIN lifeEntries e ON e.rowid = page.record
         ORDER BY page.pinned DESC, page.at DESC, page.id"
    );
    filter
        .args
        .extend([Value::Integer(limit), Value::Integer(offset)]);
    let mut statement = db.prepare(&sql).map_err(error)?;
    result.items = statement
        .query_map(params_from_iter(&filter.args), visibleEntry)
        .map_err(error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(error)?;
    Ok(())
}

fn reminders(
    db: &Connection,
    filter: Filter,
    start: i64,
    end: i64,
    offset: i64,
    limit: i64,
    result: &mut LifeResult,
) -> Result<()> {
    let sql = format!(
        "SELECT record, ahead, due, cycle, anchor FROM (
             SELECT rowid AS record, id, COALESCE(alert, 0) * 60000 AS ahead, cycle,
                    CASE WHEN kind IN ('parking','parcel','belonging') THEN until ELSE at END AS due,
                    CASE WHEN cycle IS NOT NULL THEN json_extract(entry, '$.anchor') END AS anchor
             FROM lifeEntries WHERE 1{}
         ) WHERE due - ahead < ? AND (cycle IS NOT NULL OR due - ahead >= ?)
         ORDER BY id",
        filter.sql
    );
    let mut statement = db.prepare(&sql).map_err(error)?;
    let bounds = [Value::Integer(end), Value::Integer(start)];
    let mut rows = statement
        .query(params_from_iter(filter.args.iter().chain(&bounds)))
        .map_err(error)?;
    // 周期提醒可能一次产生很多时刻。按触发时间保留前 offset + limit 项，同刻按标识排序。
    let mut earliest = BinaryHeap::new();
    let capacity = offset.saturating_add(limit) as usize;
    while let Some(row) = rows.next().map_err(error)? {
        let key: i64 = row.get(0).map_err(error)?;
        let ahead: i64 = row.get(1).map_err(error)?;
        let due = row.get(2).map_err(error)?;
        let cycle: Option<String> = row.get(3).map_err(error)?;
        let anchor = row.get(4).map_err(error)?;
        let dates = calendar::dates(due, anchor, cycle.as_deref(), start + ahead, end + ahead);
        for at in dates.take(limit as usize) {
            earliest.push((at - ahead, result.total, key, at));
            result.total += 1;
            if earliest.len() > capacity {
                earliest.pop();
            }
        }
    }
    let mut lookup = db
        .prepare("SELECT entry FROM lifeEntries WHERE rowid = ?")
        .map_err(error)?;
    for (_, _, key, at) in earliest.into_sorted_vec().into_iter().skip(offset as usize) {
        let mut item = lookup
            .query_row([key], |row| decode(row.get(0)?))
            .map_err(error)?;
        calendar::shift(&mut item, at);
        result.items.push(item);
    }
    Ok(())
}

pub(super) fn list(
    db: &Connection,
    book: &Book,
    command: &LifeCommand,
    access: Access,
) -> Result<LifeResult> {
    let start = command.start.unwrap_or(0);
    let end = command.end.unwrap_or(4_102_444_800_000);
    let offset = command.offset.unwrap_or(0);
    let maxLimit = if access == Access::Page { 1000 } else { 50 };
    let limit = command.limit.unwrap_or(maxLimit);
    if start < 0
        || start >= end
        || end > 4_102_444_800_000
        || offset < 0
        || !(1..=maxLimit).contains(&limit)
    {
        return Err(TurnError::bad("请核对时间范围和分页参数"));
    }
    let alerts = command.action == "alerts";
    if alerts && (access != Access::Page || end - start > 366 * 86_400_000) {
        return Err(TurnError::bad("请指定本机提醒的起止时间"));
    }
    let query = command.query.as_deref().unwrap_or_default().to_lowercase();
    let terms: Vec<_> = query.split_whitespace().collect();
    if terms.len() > 16 {
        return Err(TurnError::bad("搜索关键词过多"));
    }

    let mut filter = Filter::scope(command, access)?;
    if alerts {
        filter.and(
            "done = 0 AND conflict = 0 AND pending = 0 AND (alert IS NOT NULL OR kind = 'reminder')",
            [],
        );
    } else if let Some(pending) = command.pending {
        filter.and("(pending = 1 OR (kind='refund' AND id IN (SELECT id FROM lifeRefunds WHERE NOT valid))) = ?", [i64::from(pending).into()]);
        if pending {
            filter.and("conflict = 0", []);
        }
    }
    if let Some(done) = command.done {
        filter.and("done = ?", [i64::from(done).into()]);
    }
    if !terms.is_empty() || command.action == "related" {
        let mut candidates = filter.clone();
        if command.action == "related" {
            candidates.related(db, command.text.as_deref().unwrap_or_default(), access)?;
        }
        if !alerts && (start > 0 || command.end.is_some()) {
            candidates.and(
                "at < ? AND (at >= ? OR until >= ? OR cycle IS NOT NULL)",
                [end.into(), start.into(), start.into()],
            );
        }
        // 汇总和分页复用同一批命中行，并保留分类和提醒权限条件。
        let ids = candidates.search(db, &terms)?;
        filter.and(
            "rowid IN (SELECT value FROM json_each(?))",
            [serde_json::json!(ids).to_string().into()],
        );
    }

    let mut result = result(book, access, Vec::new());
    if alerts {
        reminders(db, filter, start, end, offset, limit, &mut result)?;
    } else {
        let extra = period(
            db,
            &mut filter,
            start,
            end,
            command.end.is_some(),
            &mut result,
        )?;
        page(db, filter, &extra, offset, limit, &mut result)?;
        for item in &mut result.items {
            super::wallet::resolveRefund(db, item)?;
        }
    }
    Ok(result)
}
