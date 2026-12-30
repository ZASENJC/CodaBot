use super::{
    Access, Book, LifeCommand, LifeEntry, LifeResult, Result, TurnError, assets, capture, query,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{Days, Local};
use coda_docs::excel::csv;
use regex::Regex;
use std::sync::LazyLock;

static pickupCode: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:取件码|提货码|取货码|取餐号)[：:\s]*([a-zA-Z0-9-]{3,30})").expect("pickup")
});
static expires: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([0-9]{1,4})\s*天(后|免费试用|试用)").expect("expiry"));

pub(super) fn pickup(text: &str) -> Option<String> {
    pickupCode.captures(text).map(|parts| parts[1].to_owned())
}

pub(super) fn validate(item: &LifeEntry) -> Result<()> {
    if item.code.as_ref().is_some_and(|s| {
        s.trim().is_empty() || s.chars().count() > 80 || s.chars().any(char::is_control)
    }) || item
        .address
        .as_ref()
        .is_some_and(|s| s.chars().count() > 500)
    {
        return Err(TurnError::bad("请检查取件码与存放位置"));
    }
    if item.kind == "parcel" && item.code.is_none() {
        return Err(TurnError::bad("请填写取件码"));
    }
    if item.kind == "subscription" && item.cycle.is_none() {
        return Err(TurnError::bad("请选择续费周期"));
    }
    match (item.latitude, item.longitude) {
        (None, None) if item.accuracy.is_none() => (),
        (Some(-90_000_000..=90_000_000), Some(-180_000_000..=180_000_000))
            if Access::Places.allows(&item.kind)
                && item.accuracy.is_none_or(|n| (0..=20_000_000).contains(&n)) => {}
        _ => return Err(TurnError::bad("请检查经纬度和定位精度")),
    }
    if item.cycle.is_some()
        && ![Access::Agenda, Access::Ledger, Access::Plans]
            .iter()
            .any(|a| a.allows(&item.kind))
    {
        return Err(TurnError::bad("该分类不支持重复"));
    }
    Ok(())
}

pub(super) fn parse(
    text: &str,
    requested: Option<&str>,
    now: i64,
) -> Result<Option<Vec<LifeEntry>>> {
    let list = text
        .strip_prefix("购物清单")
        .or_else(|| text.strip_prefix("买菜清单"));
    if requested == Some("shopping") || requested.is_none() && list.is_some() {
        let items = list
            .unwrap_or(text)
            .trim_start_matches([':', '：', ' '])
            .split(['、', ',', '，', '\n', ';', '；'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|name| capture::base("shopping", name, now))
            .collect::<Result<Vec<_>>>()?;
        return Ok(Some(items));
    }
    let code = pickup(text);
    let inferred = if code.is_some() {
        Some("parcel")
    } else if text.starts_with("停车") || text.starts_with("车停在") {
        Some("parking")
    } else if text.starts_with("收藏地点") {
        Some("place")
    } else if text.contains("放在") && !text.contains("提醒我") {
        Some("belonging")
    } else if expires.is_match(text) && (text.contains("到期") || text.contains("试用")) {
        Some("deadline")
    } else {
        None
    };
    let Some(kind) = requested.or(inferred) else {
        return Ok(None);
    };
    if !matches!(
        kind,
        "parcel"
            | "parking"
            | "place"
            | "belonging"
            | "deadline"
            | "subscription"
            | "voice"
            | "scan"
    ) {
        return Ok(None);
    }
    if kind == "subscription" {
        return Err(TurnError::bad("请在订阅表单填写金额和续费周期"));
    }
    let title: String = text
        .lines()
        .next()
        .unwrap_or(text)
        .chars()
        .take(100)
        .collect();
    let mut item = capture::base(kind, &title, now)?;
    item.body = Some(text.to_owned());
    match kind {
        "parcel" => item.code = code.or_else(|| Some(text.to_owned())),
        "parking" | "place" => item.address = Some(title),
        "belonging" => {
            if let Some((name, position)) = text.split_once("放在") {
                item.title = name.trim().to_owned();
                item.address = Some(position.trim().to_owned());
            }
        }
        "deadline" => {
            let days = expires
                .captures(text)
                .and_then(|m| m[1].parse::<u64>().ok())
                .ok_or_else(|| TurnError::bad("请在到期表单选择日期"))?;
            let date = Local::now()
                .checked_add_days(Days::new(days))
                .ok_or_else(|| TurnError::bad("请核对到期时间"))?;
            item.at = date.timestamp_millis();
            item.alert = Some(if days > 1 { 1440 } else { 0 });
            item.category = Some(
                if text.contains("试用") {
                    "试用"
                } else {
                    "到期"
                }
                .into(),
            );
        }
        _ => (),
    }
    Ok(Some(vec![item]))
}

pub(super) fn document(command: LifeCommand) -> Result<LifeResult> {
    let mut response = query::result(&Book::default(), Access::Page, Vec::new());
    let text = command.text.unwrap_or_default();
    if command.action == "table" {
        if text.len() > 64 * 1024 {
            return Err(TurnError::bad("提取内容过长"));
        }
        let mut table = String::from("\u{feff}");
        let mut columns = 0;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let cells = if let Some(delimiter) = ['\t', '|', '，', ',']
                .into_iter()
                .find(|&ch| line.contains(ch))
            {
                csv::parseCsvRows(line, delimiter)
                    .into_iter()
                    .next()
                    .unwrap_or_default()
            } else {
                line.split("  ").map(str::to_owned).collect()
            };
            let fields: Vec<_> = cells
                .iter()
                .map(|v| v.trim())
                .map(|s| {
                    format!(
                        "\"{}\"",
                        csv::sanitizeCsvFormulaInjection(s, false).replace('"', "\"\"")
                    )
                })
                .collect();
            columns = columns.max(fields.len());
            table.push_str(&fields.join(","));
            table.push_str("\r\n");
        }
        if columns < 2 {
            return Err(TurnError::bad("未识别出分栏，请用制表符或连续空格分列"));
        }
        response.file = Some(STANDARD.encode(table.as_bytes()));
        return Ok(response);
    }
    if command.pages.len() > 20
        || command.pages.iter().map(|p| p.content.len()).sum::<usize>() > 45 * 1024 * 1024
    {
        return Err(TurnError::bad("最多 20 页，合计 32 MB"));
    }
    let pages = command
        .pages
        .iter()
        .map(|upload| assets::Attachment::decode(upload).map(|f| f.bytes))
        .collect::<Result<Vec<_>>>()?;
    let bytes =
        coda_docs::pdf::scan::scannedPages(&pages).map_err(|e| TurnError::bad(&e.message))?;
    let mut item = capture::base(
        "scan",
        &format!("扫描件 · {} 页", pages.len()),
        Local::now().timestamp_millis(),
    )?;
    if !text.is_empty() {
        item.body = Some(text[..text.floor_char_boundary(64 * 1024)].into());
    }
    response.items.push(item);
    response.total = 1;
    response.file = Some(STANDARD.encode(bytes));
    Ok(response)
}
