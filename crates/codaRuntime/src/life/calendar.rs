use super::{Access, Book, LifeEntry, Result, TurnError};
use chrono::{DateTime, Days, Local, Months};

pub(super) fn validate(item: &LifeEntry) -> Result<()> {
    if !(0..=4_102_444_799_999).contains(&item.at)
        || item
            .until
            .is_some_and(|end| end <= item.at || end > 4_102_444_799_999)
        || item
            .alert
            .is_some_and(|minutes| !(0..=525600).contains(&minutes))
        || !matches!(
            item.cycle.as_deref(),
            None | Some("daily" | "weekly" | "monthly" | "yearly")
        )
    {
        return Err(TurnError::bad("请核对日期、结束时间、提前分钟数及重复周期"));
    }
    if item.kind == "event" && item.until.is_none() {
        return Err(TurnError::bad("请填写日程结束时间"));
    }
    let expires = matches!(item.kind.as_str(), "belonging" | "parking" | "parcel");
    if item.kind != "event" && !expires && item.until.is_some()
        || expires && item.alert.is_some() && item.until.is_none()
        || !expires
            && !Access::Agenda.allows(&item.kind)
            && !Access::Plans.allows(&item.kind)
            && item.alert.is_some()
    {
        return Err(TurnError::bad("此类型不支持指定的时间设置"));
    }
    Ok(())
}

// 使用本地日历运算，跨夏令时保留钟面时间。按原始日期推月，避免月底逐次漂移。
fn occurrence(anchor: i64, cycle: Option<&str>, n: u32) -> Option<i64> {
    if n == 0 {
        return Some(anchor);
    }
    let at = DateTime::from_timestamp_millis(anchor)?.with_timezone(&Local);
    let next = match cycle? {
        "daily" => at.checked_add_days(Days::new(n.into())),
        "weekly" => at.checked_add_days(Days::new(u64::from(n) * 7)),
        "monthly" => at.checked_add_months(Months::new(n)),
        "yearly" => at.checked_add_months(Months::new(n * 12)),
        _ => None,
    }?;
    Some(next.timestamp_millis())
}

fn firstIndex(anchor: i64, cycle: Option<&str>, start: i64) -> u32 {
    let elapsed = start.saturating_sub(anchor).max(0) as u64;
    let days = elapsed / 86_400_000;
    let period = match cycle {
        Some("daily") => 1,
        Some("weekly") => 7,
        Some("monthly") => 31,
        Some("yearly") => 366,
        _ => return 0,
    };
    (days / period).saturating_sub(1).min(50000) as u32
}

pub(super) fn occurrences(
    item: &LifeEntry,
    start: i64,
    end: i64,
) -> impl Iterator<Item = i64> + '_ {
    dates(item.at, item.anchor, item.cycle.as_deref(), start, end)
}

pub(super) fn dates(
    at: i64,
    anchor: Option<i64>,
    cycle: Option<&str>,
    start: i64,
    end: i64,
) -> impl Iterator<Item = i64> + '_ {
    let start = start.max(at);
    let anchor = anchor.unwrap_or(at);
    (firstIndex(anchor, cycle, start)..=50000)
        .map_while(move |n| occurrence(anchor, cycle, n))
        .skip_while(move |&at| at < start)
        .take_while(move |&at| at < end)
}

pub(super) fn shift(item: &mut LifeEntry, at: i64) {
    item.until = item.until.map(|end| end - item.at + at);
    item.at = at;
}

pub(super) fn complete(item: &mut LifeEntry) -> Result<()> {
    if item.cycle.is_some()
        && (Access::Agenda.allows(&item.kind) || Access::Plans.allows(&item.kind))
    {
        let start = item.at.max(Local::now().timestamp_millis()) + 1;
        let next = occurrences(item, start, 4_102_444_800_000)
            .next()
            .ok_or_else(|| TurnError::bad("找不到下一次提醒时间"))?;
        item.anchor.get_or_insert(item.at);
        shift(item, next);
        item.done = Some(false);
    } else {
        item.done = Some(!item.done.unwrap_or(false));
    }
    Ok(())
}

pub(super) fn conflicts(book: &Book, item: &LifeEntry) -> Vec<String> {
    let duration = item.until.unwrap_or(item.at) - item.at;
    book.entries
        .values()
        .filter(|other| {
            if other.kind != "event" || other.id == item.id || other.done == Some(true) {
                return false;
            }
            let otherDuration = other.until.unwrap_or(other.at) - other.at;
            let later = item.at.max(other.at);
            // ACT: 两个周期从共同生效日向后查四年，覆盖闰年。更长的排期可延长此窗口。
            let horizon = (later + 1462 * 86_400_000).min(4_102_444_800_000);
            let mut theirs = occurrences(other, later - otherDuration + 1, horizon).peekable();
            for start in occurrences(item, later - duration + 1, horizon) {
                while theirs.next_if(|at| *at + otherDuration <= start).is_some() {}
                let Some(next) = theirs.peek() else { break };
                if *next < start + duration {
                    return true;
                }
            }
            false
        })
        .take(20)
        .map(|other| other.title.clone())
        .collect()
}
