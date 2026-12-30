//! 日报、连续六个自然月的收支和关联记录都使用本机时区。
use super::{Access, Book, LifeCommand, LifeEntry, LifeResult, Result, TurnError, calendar, query};
use chrono::{DateTime, Datelike, Local, Months, NaiveDate, TimeZone};
use coda_contracts::{LifeBucket, LifeOverview, LifeReport};
use std::collections::BTreeMap;

fn badDate() -> TurnError {
    TurnError::bad("请选择有效日期")
}

fn midnight(date: NaiveDate) -> Result<i64> {
    let instant = date.and_hms_opt(0, 0, 0).ok_or_else(badDate)?;
    // 夏令时可能在零点跳过一段本地时间，取当日最早可表示的分钟。
    (0..=1440)
        .find_map(|minute| {
            Local
                .from_local_datetime(&(instant + chrono::Duration::minutes(minute)))
                .earliest()
        })
        .map(|d| d.timestamp_millis())
        .ok_or_else(badDate)
}

pub(super) fn add(sum: &mut i64, delta: i64) -> Result<()> {
    *sum = sum
        .checked_add(delta)
        .filter(|amount| amount.unsigned_abs() <= 9_007_199_254_740_991)
        .ok_or_else(|| TurnError::bad("合计金额过大，请缩短统计时间"))?;
    Ok(())
}

fn bucket(label: String, start: Option<i64>) -> LifeBucket {
    LifeBucket {
        label,
        start,
        cents: 0,
        count: 0,
    }
}

fn pending(item: &LifeEntry) -> bool {
    item.done != Some(true)
        && item.conflict != Some(true)
        && (matches!(
            item.kind.as_str(),
            "reminder"
                | "event"
                | "later"
                | "shopping"
                | "parcel"
                | "deadline"
                | "subscription"
                | "parking"
        ) || item.kind == "belonging" && item.until.is_some())
}

pub(super) fn report(book: &Book, mut command: LifeCommand, access: Access) -> Result<LifeResult> {
    let at = command
        .start
        .unwrap_or_else(|| Local::now().timestamp_millis());
    if !(0..4_102_444_800_000).contains(&at) {
        return Err(badDate());
    }
    let date = DateTime::from_timestamp_millis(at)
        .ok_or_else(badDate)?
        .with_timezone(&Local)
        .date_naive();
    let day = midnight(date)?.max(0);
    let nextDay = midnight(date.succ_opt().ok_or_else(badDate)?)?.min(4_102_444_800_000);
    let first = date.with_day(1).ok_or_else(badDate)?;
    let month = midnight(first)?;
    let end = midnight(
        first
            .checked_add_months(Months::new(1))
            .ok_or_else(badDate)?,
    )?;
    command.kind = None;
    command.query = None;
    command.start = Some(day);
    command.end = Some(nextDay);
    let mut result = query::list(book, &command, access)?;
    let mut months = Vec::new();
    for n in (0..6).rev() {
        let start = first
            .checked_sub_months(Months::new(n))
            .ok_or_else(badDate)?;
        months.push(bucket(
            start.format("%Y-%m").to_string(),
            Some(midnight(start)?),
        ));
    }
    let mut categories = BTreeMap::<String, LifeBucket>::new();
    let mut report = LifeReport {
        overview: LifeOverview {
            day,
            expense: result.expense,
            income: result.income,
            count: result.total,
            pending: 0,
        },
        monthly_expense: 0,
        monthly_income: 0,
        budget: 0,
        recurring: 0,
        months,
        categories: Vec::new(),
    };
    let since = report.months[0].start.ok_or_else(badDate)?;
    for item in book
        .entries
        .values()
        .filter(|row| row.conflict != Some(true))
    {
        let due = if item.kind == "belonging" {
            item.until
                .is_some_and(|until| (day..nextDay).contains(&until))
        } else {
            query::count(item, day, nextDay, true)? > 0
        };
        if pending(item) && due {
            report.overview.pending += 1;
        }
        let Some(cents) = item.cents else { continue };
        if item.kind == "subscription" && item.done == Some(true) {
            continue;
        }
        for date in calendar::occurrences(item, since, end) {
            if matches!(item.kind.as_str(), "expense" | "refund") {
                let delta = if item.kind == "refund" { -cents } else { cents };
                let index = report
                    .months
                    .partition_point(|m| m.start.is_some_and(|start| start <= date))
                    .saturating_sub(1);
                let total = &mut report.months[index];
                add(&mut total.cents, delta)?;
                total.count += 1;
                if date >= month {
                    let name = item.category.as_deref().unwrap_or("其他");
                    let group = categories
                        .entry(name.to_owned())
                        .or_insert_with(|| bucket(name.to_owned(), None));
                    add(&mut group.cents, delta)?;
                    group.count += 1;
                    add(&mut report.monthly_expense, delta)?;
                }
            } else if date >= month {
                match item.kind.as_str() {
                    "income" => add(&mut report.monthly_income, cents)?,
                    "budget" => add(&mut report.budget, cents)?,
                    "subscription" => add(&mut report.recurring, cents)?,
                    _ => (),
                }
            }
        }
    }
    report.categories = categories.into_values().collect();
    report
        .categories
        .sort_by_key(|bucket| std::cmp::Reverse(bucket.cents));
    result.report = Some(report);
    Ok(result)
}

pub(super) fn related(item: &LifeEntry, other: &LifeEntry) -> bool {
    if item.id == other.id {
        return false;
    }
    item.group
        .as_ref()
        .is_some_and(|id| other.group.as_ref() == Some(id) || other.id.as_ref() == Some(id))
        || other
            .group
            .as_ref()
            .is_some_and(|id| item.id.as_ref() == Some(id))
        || item.asset.as_ref().is_some_and(|asset| {
            other
                .asset
                .as_ref()
                .is_some_and(|b| b.digest == asset.digest)
        })
        || item.tags.iter().any(|tag| other.tags.contains(tag))
        || item
            .link
            .as_ref()
            .is_some_and(|link| other.link.as_ref() == Some(link))
        || item
            .address
            .as_ref()
            .is_some_and(|address| !address.is_empty() && other.address.as_ref() == Some(address))
}
