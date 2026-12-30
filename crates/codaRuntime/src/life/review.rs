//! 日报与连续六个自然月的收支使用本机时区。
use super::{
    Access, Book, LifeCommand, LifeResult, Result, TurnError, calendar, database::error, query,
};
use chrono::{DateTime, Datelike, Local, Months, NaiveDate, TimeZone};
use coda_contracts::{LifeBucket, LifeOverview, LifeReport};
use rusqlite::Connection;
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

fn pendingTasks(db: &Connection, day: i64, nextDay: i64) -> Result<i64> {
    // 快递、停车在记录日和到期日都可待办，物品只在保修到期日待办。
    db.query_row(
        "SELECT COUNT(*) FROM lifeEntries
         WHERE cycle IS NULL AND done = 0 AND conflict = 0 AND pending = 0 AND (
             (at >= ?1 AND at < ?2 AND kind IN (
                 'reminder','event','later','shopping','parcel','deadline','subscription','parking'
             ))
             OR (until >= ?1 AND until < ?2 AND kind IN ('parking','parcel','belonging'))
         )",
        [day, nextDay],
        |row| row.get(0),
    )
    .map_err(error)
}

fn accumulate(
    report: &mut LifeReport,
    categories: &mut BTreeMap<String, LifeBucket>,
    index: usize,
    kind: &str,
    category: Option<&str>,
    cents: i64,
    count: i64,
) -> Result<()> {
    let current = index + 1 == report.months.len();
    if matches!(kind, "expense" | "refund") {
        let delta = if kind == "refund" { -cents } else { cents };
        let total = &mut report.months[index];
        add(&mut total.cents, delta)?;
        total.count += count;
        if current {
            let name = super::category::expenseLabel(category.unwrap_or("待分类"));
            let group = categories
                .entry(name.to_owned())
                .or_insert_with(|| bucket(name.to_owned(), None));
            add(&mut group.cents, delta)?;
            group.count += count;
        }
    } else if current {
        match kind {
            "income" => add(&mut report.monthly_income, cents)?,
            "budget" => add(&mut report.budget, cents)?,
            "subscription" => add(&mut report.recurring, cents)?,
            _ => (),
        }
    }
    Ok(())
}

// 前五个月只取净支出和笔数，逐月走互不重叠的时间范围。
fn history(db: &Connection, months: &mut [LifeBucket], mut until: i64) -> Result<i64> {
    let mut statement = db
        .prepare(
            "SELECT COALESCE(SUM(CASE WHEN kind = 'refund' THEN -cents ELSE cents END), 0), COUNT(*)
             FROM lifeAmounts WHERE at >= ? AND at < ? AND cycle IS NULL AND conflict = 0 AND pending = 0
               AND resolved
               AND kind IN ('expense','refund') AND cents IS NOT NULL",
        )
        .map_err(error)?;
    for month in months.iter_mut().rev().skip(1) {
        let start = month.start.ok_or_else(badDate)?;
        let (cents, count) = statement
            .query_row([start, until], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(error)?;
        add(&mut month.cents, cents)?;
        month.count = count;
        until = start;
    }
    Ok(until)
}

fn summarize(db: &Connection, report: &mut LifeReport, nextDay: i64, end: i64) -> Result<()> {
    let current = report.months.len() - 1;
    let month = report.months[current].start.ok_or_else(badDate)?;
    let since = history(db, &mut report.months, month)?;
    let mut categories = BTreeMap::new();
    let mut statement = db
        .prepare(
            "SELECT CASE WHEN kind = 'refund' THEN 'expense' ELSE kind END AS direction,
                    CASE WHEN kind IN ('expense','refund') THEN expenseCategory END AS label,
                    SUM(CASE WHEN kind = 'refund' THEN -cents ELSE cents END), COUNT(*)
             FROM lifeAmounts
             WHERE at >= ? AND at < ? AND cycle IS NULL AND conflict = 0 AND pending = 0
               AND resolved AND cents IS NOT NULL
               AND (kind IN ('expense','refund','income','budget') OR (kind = 'subscription' AND done = 0))
             GROUP BY direction, label",
        )
        .map_err(error)?;
    let mut rows = statement.query([month, end]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let kind: String = row.get(0).map_err(error)?;
        let category: Option<String> = row.get(1).map_err(error)?;
        accumulate(
            report,
            &mut categories,
            current,
            &kind,
            category.as_deref(),
            row.get(2).map_err(error)?,
            row.get(3).map_err(error)?,
        )?;
    }

    let day = report.overview.day;
    let mut cycles = db
        .prepare(
            "SELECT at, json_extract(entry, '$.anchor'), cycle, kind, expenseCategory, cents
             FROM lifeAmounts WHERE cycle IS NOT NULL AND at < ? AND conflict = 0 AND pending = 0
               AND resolved
               AND (kind IN ('income','expense','refund','budget')
                    OR (done = 0 AND kind IN ('reminder','event','deadline','subscription')))",
        )
        .map_err(error)?;
    let mut rows = cycles.query([end]).map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        let at = row.get(0).map_err(error)?;
        let anchor = row.get(1).map_err(error)?;
        let cycle: String = row.get(2).map_err(error)?;
        let kind: String = row.get(3).map_err(error)?;
        if matches!(
            kind.as_str(),
            "reminder" | "event" | "deadline" | "subscription"
        ) && calendar::dates(at, anchor, Some(&cycle), day, nextDay)
            .next()
            .is_some()
        {
            report.overview.pending += 1;
        }
        let Some(cents) = row.get::<_, Option<i64>>(5).map_err(error)? else {
            continue;
        };
        let category: Option<String> = row.get(4).map_err(error)?;
        for date in calendar::dates(at, anchor, Some(&cycle), since, end) {
            let index = report
                .months
                .partition_point(|m| m.start.is_some_and(|start| start <= date))
                .saturating_sub(1);
            accumulate(
                report,
                &mut categories,
                index,
                &kind,
                category.as_deref(),
                cents,
                1,
            )?;
        }
    }
    report.monthly_expense = report.months[current].cents;
    report.categories = categories.into_values().collect();
    report
        .categories
        .sort_by_key(|bucket| std::cmp::Reverse(bucket.cents));
    Ok(())
}

pub(super) fn report(
    db: &Connection,
    book: &Book,
    mut command: LifeCommand,
    access: Access,
) -> Result<LifeResult> {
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
    let end = midnight(
        first
            .checked_add_months(Months::new(1))
            .ok_or_else(badDate)?,
    )?;
    command.kind = None;
    command.query = None;
    command.pending = Some(false);
    command.start = Some(day);
    command.end = Some(nextDay);
    let mut result = query::list(db, book, &command, access)?;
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
    let mut report = LifeReport {
        overview: LifeOverview {
            day,
            expense: result.expense,
            income: result.income,
            count: result.total,
            pending: pendingTasks(db, day, nextDay)?,
        },
        monthly_expense: 0,
        monthly_income: 0,
        budget: 0,
        recurring: 0,
        months,
        categories: Vec::new(),
    };
    summarize(db, &mut report, nextDay, end)?;
    result.report = Some(report);
    Ok(result)
}
