use super::{Access, LifeEntry, Result, TurnError, category};
use chrono::{Datelike, Days, Local, NaiveDate, TimeZone};
use regex::Regex;
use serde_json::json;
use std::sync::LazyLock;

static money: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^(?P<title>[^0-9¥￥+.-]*?)(?:花了|消费|支出|收入|入账|退款|支付|买了|收了|挣了|付了)?\s*[¥￥]?\s*(?P<amount>[0-9]{1,10}(?:\.[0-9]{1,2})?)\s*(?:元|块钱|块)?$"
).expect("money")
});
static dateSpec: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[0-9]{4}-[0-9]{2}-[0-9]{2}|今天|明天|后天|每天|每周[一二三四五六日天]|每月[0-9]{1,2}号",
    )
    .expect("date")
});
static clock: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(早上|上午|中午|下午|晚上)?\s*([0-9]{1,2}|[一二两三四五六七八九十]{1,3})(?:点(半|[0-9]{1,2}分?)?|[:：]([0-9]{2}))"
).expect("clock")
});
static unknownDate: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"每周|每月|每年|每隔|星期|周[一二三四五六日天末]|下周|下月|大后天|明年|[0-9一二三四五六七八九十]+(月|号|日|天后|小时后|分钟后)").expect("unknown date")
});
// 分隔符后的数字也可能是下一条记录的开头，金额在此处结束时才检查千分位写得对不对。
static groupedNumber: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([0-9]+(?:,[0-9]+)+)((?:\.[0-9]+)?[ \t]*(?:元|块钱|块)?[ \t]*(?:[，,。；;\n]|$))")
        .expect("grouped number")
});
// 「花了3,500微信转的」中间写对了的千分位。
static thousands: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|[^0-9,])([0-9]{1,3}(?:,[0-9]{3})+)(?-u:\b)").expect("thousands")
});

const grouping: &str = "\u{e001}";

pub(super) fn base(kind: &str, title: &str, at: i64) -> Result<LifeEntry> {
    serde_json::from_value(json!({"kind":kind,"title":title,"at":at}))
        .map_err(|_| super::serviceError())
}

/// 原文留作备忘，标题取第一行。
pub(super) fn note(text: &str, at: i64) -> Result<LifeEntry> {
    let line = text.lines().next().unwrap_or(text);
    let mut item = base("note", &line.chars().take(100).collect::<String>(), at)?;
    item.body = Some(text.to_owned());
    Ok(item)
}

fn bill(text: &str, requested: Option<&str>, now: i64) -> Result<Option<LifeEntry>> {
    let Some(parts) = money.captures(text) else {
        return Ok(None);
    };
    let kind = requested.unwrap_or_else(|| category::billKind(text));
    let transfer =
        kind == "transfer" || matches!(kind, "expense" | "income") && category::transferText(text);
    let title = parts["title"].trim();
    if title.is_empty()
        || requested.is_none()
            && !transfer
            && category::semantic(kind, text).is_none()
            && ![
                "花了", "支付", "元", "块", "¥", "￥", "收入", "退款", "消费", "入账", "支出",
            ]
            .iter()
            .any(|key| text.contains(key))
    {
        return Ok(None);
    }
    let mut item = base(kind, title, now)?;
    let (whole, fraction) = parts["amount"]
        .split_once('.')
        .unwrap_or((&parts["amount"], ""));
    let cents = format!("{whole}{fraction:0<2}")
        .parse::<i64>()
        .map_err(|_| TurnError::bad("金额错误"))?;
    item.cents = Some(cents);
    // 快捷文本没有核实账户与对方，保留方向线索供本笔确认。普通收支交给事务内偏好匹配。
    if transfer {
        item.pending = Some(true);
        item.direction = match requested {
            Some("expense" | "income") => Some(kind.into()),
            _ if ["转入", "转出", "转给", "收到", "支付", "收入", "支出"]
                .iter()
                .any(|word| text.contains(word)) =>
            {
                Some(category::billKind(text).into())
            }
            _ => None,
        };
    }
    item.body = Some(text.to_owned());
    Ok(Some(item))
}

fn hour(value: &str) -> Option<u32> {
    if let Ok(hour) = value.parse() {
        return Some(hour);
    }
    let digit = |s: &str| {
        if s == "两" {
            Some(2)
        } else {
            "零一二三四五六七八九".find(s).map(|i| (i / 3) as u32)
        }
    };
    if let Some((tens, units)) = value.split_once('十') {
        let tens = if tens.is_empty() { 1 } else { digit(tens)? };
        return Some(tens * 10 + if units.is_empty() { 0 } else { digit(units)? });
    }
    digit(value)
}

fn agenda(text: &str, kind: &str) -> Result<LifeEntry> {
    let invalid = || TurnError::bad("请填写明确的日期和时间");
    let day = dateSpec.find(text).map(|m| m.as_str()).unwrap_or_default();
    let rest = dateSpec.replace(text, "");
    if dateSpec.is_match(&rest)
        || unknownDate.is_match(&rest)
        || text.contains("大后天")
        || clock.find_iter(&rest).count() != 1
    {
        return Err(invalid());
    }
    let parts = clock.captures(&rest).ok_or_else(invalid)?;
    let now = Local::now();
    let mut date = now.date_naive();
    let mut cycle = None;
    match day {
        "明天" => date = date.checked_add_days(Days::new(1)).ok_or_else(invalid)?,
        "后天" => date = date.checked_add_days(Days::new(2)).ok_or_else(invalid)?,
        "每天" => cycle = Some("daily".to_owned()),
        s if s.starts_with("每周") => {
            let target = "一二三四五六日天"
                .chars()
                .position(|c| s.ends_with(c))
                .ok_or_else(invalid)?
                .min(6);
            let current = date.weekday().num_days_from_monday() as usize;
            date = date
                .checked_add_days(Days::new(((target + 7 - current) % 7) as u64))
                .ok_or_else(invalid)?;
            cycle = Some("weekly".to_owned());
        }
        "今天" | "" => (),
        s if s.starts_with("每月") => {
            date = date
                .with_day(
                    s.trim_start_matches("每月")
                        .trim_end_matches('号')
                        .parse()
                        .map_err(|_| invalid())?,
                )
                .ok_or_else(invalid)?;
            cycle = Some("monthly".into());
        }
        s => date = NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| invalid())?,
    }
    let mut hour = hour(&parts[2]).ok_or_else(invalid)?;
    if matches!(
        parts.get(1).map(|m| m.as_str()),
        Some("下午" | "晚上" | "中午")
    ) && hour < 12
    {
        hour += 12;
    }
    let minute = match parts.get(3).or_else(|| parts.get(4)).map(|m| m.as_str()) {
        Some("半") => 30,
        Some(m) => m.trim_end_matches('分').parse().map_err(|_| invalid())?,
        None => 0,
    };
    let local = date.and_hms_opt(hour, minute, 0).ok_or_else(invalid)?;
    let at = Local
        .from_local_datetime(&local)
        .single()
        .ok_or_else(invalid)?
        .timestamp_millis();
    let title = clock
        .replace(&rest, "")
        .replace("提醒我", "")
        .replace("添加日程", "");
    let mut item = base(kind, title.trim(), at)?;
    item.cycle = cycle;
    item.body = Some(text.into());
    item.alert = Some(0);
    if kind == "event" {
        item.until = Some(at + 3_600_000);
    }
    if at < now.timestamp_millis() && (day.is_empty() || item.cycle.is_some()) {
        if item.cycle.is_none() {
            item.cycle = Some("daily".into());
        }
        super::calendar::complete(&mut item)?;
        if day.is_empty() {
            item.cycle = None;
            item.anchor = None;
        }
    }
    Ok(item)
}

pub(super) fn parse(text: &str, requested: Option<&str>) -> Result<Vec<LifeEntry>> {
    let text = text.trim();
    if text.is_empty() || text.len() > 64 * 1024 {
        return Err(TurnError::bad("请填写有效的记录内容"));
    }
    let now = Local::now().timestamp_millis();
    if (requested.is_some() || text.starts_with("购物清单") || text.starts_with("买菜清单"))
        && let Some(items) = super::daily::parse(text, requested, now)?
    {
        return Ok(items);
    }
    if requested == Some("later") {
        let target = if text.contains("Harness") || text.contains("编程时") {
            "harness"
        } else if text.contains("Work") {
            "work"
        } else {
            "desktop"
        };
        let mut item = base("later", &text.chars().take(100).collect::<String>(), now)?;
        item.body = Some(text.to_owned());
        item.target = Some(target.into());
        item.link = text
            .split_whitespace()
            .find(|word| word.starts_with("https://") || word.starts_with("http://"))
            .map(str::to_owned);
        return Ok(vec![item]);
    }
    let mut output = Vec::new();
    let mut normalized = text.to_string();
    if requested != Some("note") {
        for number in groupedNumber.captures_iter(text) {
            let mut groups = number[1].split(',');
            if groups.next().is_none_or(|part| part.len() > 3) || groups.any(|part| part.len() != 3)
            {
                return Err(TurnError::bad("请检查金额的千位分隔符"));
            }
        }
        // 千分位的逗号先换成占位符，不在这里断句。账单去掉它，备忘还原成逗号。
        normalized = thousands
            .replace_all(text, |parts: &regex::Captures<'_>| {
                parts[1].to_owned() + &parts[2].replace(',', grouping)
            })
            .into_owned();
    }
    let pieces = if requested == Some("note") {
        vec![text]
    } else {
        normalized
            .split(['，', ',', '。', '；', ';', '\n'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    };
    for piece in pieces {
        let part = &*piece.replace(grouping, "");
        if output.len() >= 100 {
            return Err(TurnError::bad("一次最多解析 100 条记录"));
        }
        if requested.is_none()
            && [
                "回到电脑",
                "回电脑",
                "打开电脑",
                "打开 Harness",
                "打开 Work",
                "稍后处理",
            ]
            .iter()
            .any(|phrase| part.contains(phrase))
        {
            output.extend(parse(part, Some("later"))?);
            continue;
        }
        if requested.is_some_and(|s| Access::Agenda.allows(s))
            || requested.is_none() && part.contains("提醒我")
        {
            output.push(agenda(part, requested.unwrap_or("reminder"))?);
            continue;
        }
        if requested.is_none()
            && ["停车位", "车位号", "车停在", "停车场", "停在"]
                .iter()
                .any(|label| part.starts_with(label))
            && !["停车费", "花了", "支付", "元", "块钱"]
                .iter()
                .any(|label| part.contains(label))
            && let Some(items) = super::daily::parse(part, Some("parking"), now)?
        {
            output.extend(items);
            continue;
        }
        if requested.is_none_or(|s| Access::Ledger.allows(s)) {
            if let Some(entry) = bill(part, requested, now)? {
                output.push(entry);
                continue;
            }
            if requested.is_some() {
                return Err(TurnError::bad("请填写项目和金额，或使用分类表单"));
            }
        }
        if requested.is_none()
            && let Some(items) = super::daily::parse(part, None, now)?
        {
            output.extend(items);
            continue;
        }
        output.push(note(&piece.replace(grouping, ","), now)?);
    }
    if output.len() > 1 && output.iter().all(|item| item.kind == "note") {
        let mut item = base("note", &text.chars().take(100).collect::<String>(), now)?;
        item.body = Some(text.to_owned());
        return Ok(vec![item]);
    }
    Ok(output)
}
