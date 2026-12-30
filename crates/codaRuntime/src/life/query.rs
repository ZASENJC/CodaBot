use super::{
    Access, Book, LifeCommand, LifeEntry, LifeResult, Result, TurnError, calendar, review,
};
use std::cmp::Reverse;

pub(super) fn result(book: &Book, access: Access, items: Vec<LifeEntry>) -> LifeResult {
    let undo = book.undo.as_ref().filter(|undo| {
        undo.before.iter().all(|(id, old)| {
            old.iter()
                .chain(book.entries.get(id))
                .all(|item| access.allows(&item.kind))
        })
    });
    LifeResult {
        report: None,
        total: items.len() as i64,
        items,
        income: 0,
        expense: 0,
        budget: 0,
        file: None,
        peers: Vec::new(),
        conflicts: Vec::new(),
        stamp: book.stamp.clone(),
        undo_id: undo.map(|u| u.id.clone()),
    }
}

fn matchesText(item: &LifeEntry, query: &str) -> bool {
    if let Some(tag) = query.strip_prefix('#') {
        return item.tags.iter().any(|value| value.to_lowercase() == tag);
    }
    query.is_empty()
        || std::iter::once(&item.title)
            .chain(item.body.iter())
            .chain(item.source.iter())
            .chain(item.category.iter())
            .chain(item.account.iter())
            .chain(item.destination.iter())
            .chain(item.tags.iter())
            .chain(item.group.iter())
            .chain(item.link.iter())
            .chain(item.code.iter())
            .chain(item.address.iter())
            .chain(item.asset.iter().map(|file| &file.name))
            .chain(item.id.iter())
            .any(|s| s.to_lowercase().contains(query))
}

pub(super) fn count(item: &LifeEntry, start: i64, end: i64, expand: bool) -> Result<i64> {
    if item.cycle.is_some() && expand {
        let since = start.max(item.at);
        if end - since > 3660 * 86_400_000 {
            return Err(TurnError::bad("周期统计每次最多查询十年"));
        }
        return Ok(calendar::occurrences(item, since, end).count() as i64);
    }
    let expiry = matches!(item.kind.as_str(), "parking" | "parcel" | "belonging")
        && item
            .until
            .is_some_and(|until| (start..end).contains(&until));
    Ok(i64::from(expiry || (start..end).contains(&item.at)))
}

pub(super) fn list(book: &Book, command: &LifeCommand, access: Access) -> Result<LifeResult> {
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
    let query = command
        .query
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let mut result = result(book, access, Vec::new());
    let terms: Vec<_> = query.split_whitespace().collect();
    if terms.len() > 16 {
        return Err(TurnError::bad("搜索关键词过多"));
    }
    let reference = if command.action == "related" {
        Some(
            book.entries
                .get(command.text.as_deref().unwrap_or_default())
                .filter(|row| access.allows(&row.kind))
                .ok_or_else(|| TurnError::busy("原记录已变化"))?,
        )
    } else {
        None
    };
    let mut rows = Vec::new();
    for item in book.entries.values() {
        if !access.allows(&item.kind)
            || command.kind.as_ref().is_some_and(|kind| kind != &item.kind)
            || !terms.iter().all(|term| matchesText(item, term))
            || reference.is_some_and(|base| !review::related(base, item))
        {
            continue;
        }
        if alerts {
            let Some(minutes) = item
                .alert
                .or_else(|| (item.kind == "reminder").then_some(0))
            else {
                continue;
            };
            if item.done == Some(true) || item.conflict == Some(true) {
                continue;
            }
            let ahead = minutes * 60_000;
            if matches!(item.kind.as_str(), "belonging" | "parking" | "parcel") {
                if let Some(endAt) = item.until
                    && (start..end).contains(&(endAt - ahead))
                {
                    rows.push((endAt - ahead, item));
                }
                continue;
            }
            for at in calendar::occurrences(item, start + ahead, end + ahead).take(limit as usize) {
                rows.push((at - ahead, item));
            }
            continue;
        }
        let count = count(item, start, end, command.end.is_some())?;
        if count == 0 {
            continue;
        }
        let value = item
            .cents
            .filter(|_| item.conflict != Some(true))
            .unwrap_or_default()
            * count;
        let (sum, delta) = match item.kind.as_str() {
            "income" => (&mut result.income, value),
            "refund" => (&mut result.expense, -value),
            "expense" => (&mut result.expense, value),
            "budget" => (&mut result.budget, value),
            _ => {
                rows.push((item.at, item));
                continue;
            }
        };
        review::add(sum, delta)?;
        rows.push((item.at, item));
    }
    if alerts {
        rows.sort_by_key(|(at, _)| *at);
    } else {
        rows.sort_by_key(|(at, item)| Reverse((item.pinned.unwrap_or(false), *at)));
    }
    result.total = rows.len() as i64;
    result.items = rows
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|(at, item)| {
            let mut row = item.clone();
            if alerts {
                calendar::shift(&mut row, at + item.alert.unwrap_or_default() * 60_000);
            }
            row
        })
        .collect();
    Ok(result)
}
