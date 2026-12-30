//! 用户选中的分享内容和 OCR 文本。只提取字段，不跟随链接、不执行原文中的操作。
use super::{LifeEntry, Result, TurnError, capture};
use chrono::{Local, NaiveDateTime, TimeZone};
use regex::Regex;
use std::sync::LazyLock;

static amount: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:实付金额|退款金额|实付款|支付金额|付款金额|交易金额|合计|金额|实付|[¥￥])\s*[:：]?\s*[-¥￥]*\s*([0-9]+(?:,[0-9]{3})*(?:\.[0-9]{1,2})?)(?:\s|元|[，、。]|$)"
).expect("receipt")
});
static time: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([0-9]{4}[-年/.][0-9]{1,2}[-月/.][0-9]{1,2})日?\s+([0-9]{1,2}:[0-9]{2})")
        .expect("ticket time")
});

pub(super) fn suggestions(text: &str, name: Option<&str>) -> Result<Vec<LifeEntry>> {
    let text = text.trim();
    // 附件完整保存，正文仅收纳可检索的前 64 KiB。
    let text = if name.is_some() && text.len() > 64 * 1024 {
        &text[..text.floor_char_boundary(64 * 1024)]
    } else {
        text
    };
    if text.len() > 64 * 1024 || (text.is_empty() && name.is_none()) {
        return Err(TurnError::bad("请检查分享内容和识别文字长度"));
    }
    let now = Local::now().timestamp_millis();
    let mut rows = Vec::new();
    let first = text
        .lines()
        .find(|s| !s.trim().is_empty())
        .or(name)
        .unwrap_or("来源");
    let title: String = first.chars().take(100).collect();
    let has = |terms: &[&str]| terms.iter().any(|s| text.contains(s));
    let mut note = capture::base("note", &title, now)?;
    note.body = (!text.is_empty()).then(|| text.to_owned());
    let tag = if let Some(code) = super::daily::pickup(text) {
        note.kind = "parcel".into();
        note.title = format!("取件码 {code}");
        note.code = Some(code);
        "快递"
    } else if has(&[
        "登机",
        "航班",
        "检票",
        "车次",
        "座位",
        "电影票",
        "影厅",
        "开车时间",
        "出发时间",
        "预约",
        "会议时间",
    ]) {
        let itinerary = [
            "出发时间",
            "开车时间",
            "起飞时间",
            "放映时间",
            "会议时间",
            "预约时间",
        ]
        .iter()
        .find_map(|label| {
            let (_, rest) = text.split_once(label)?;
            let rest = rest.trim_start_matches([' ', ':', '：', '\n', '\t']);
            time.captures(rest)
                .filter(|m| m.get(0).is_some_and(|s| s.start() == 0))
        });
        if let Some(parts) = itinerary.or_else(|| time.captures(text)) {
            let date = parts[1].replace(['年', '月', '.', '/'], "-");
            let local =
                NaiveDateTime::parse_from_str(&format!("{date} {}", &parts[2]), "%Y-%m-%d %H:%M");
            if let Some(at) = local
                .ok()
                .and_then(|d| Local.from_local_datetime(&d).single())
            {
                note.kind = "event".into();
                note.at = at.timestamp_millis();
                note.until = Some(note.at + 3_600_000);
                note.alert = Some(30);
            }
        }
        "行程"
    } else if has(&["订单号", "退款", "退货", "保修", "下单时间"]) {
        "订单"
    } else if has(&["地址：", "地址:", "营业时间", "地图导航"]) {
        note.kind = "place".into();
        note.address = text
            .lines()
            .find_map(|line| {
                line.strip_prefix("地址：")
                    .or_else(|| line.strip_prefix("地址:"))
            })
            .map(str::to_owned);
        "地点"
    } else if has(&["https://", "http://"]) {
        note.kind = "later".into();
        note.target = Some("desktop".into());
        note.link = text
            .split_whitespace()
            .find(|word| word.starts_with("https://") || word.starts_with("http://"))
            .map(str::to_owned);
        "稍后阅读"
    } else if has(&["提醒我"]) {
        if let Ok(mut parsed) = capture::parse(text, Some("reminder"))
            && parsed.len() == 1
        {
            note = parsed.remove(0);
        }
        "约定"
    } else {
        "待整理"
    };
    note.tags.push(tag.into());
    if has(&[
        "支付成功",
        "交易成功",
        "付款成功",
        "支付凭证",
        "实付",
        "已付款",
        "已支付",
        "已退款",
        "收款成功",
        "发票",
        "小票",
    ]) && let Some(parts) = amount.captures_iter(text).min_by_key(|parts| {
        let label = &parts[0];
        if label.starts_with("退款金额") && text.contains("已退款") {
            return -1;
        }
        if label.starts_with("实付") {
            0
        } else if label.starts_with("支付金额") || label.starts_with("付款金额") {
            1
        } else if label.starts_with("交易金额") || label.starts_with("合计") {
            2
        } else {
            3
        }
    }) {
        let value = parts[1].replace(',', "");
        let kind = if text.contains("已退款") {
            "refund"
        } else if text.contains("收款成功") {
            "income"
        } else {
            "expense"
        };
        if let Ok(mut parsed) = capture::parse(&format!("交易 {value}"), Some(kind))
            && let Some(mut bill) = parsed.pop()
            && bill.cents.is_some_and(|c| c > 0)
        {
            bill.title = title;
            bill.tags = vec!["票据".into()];
            bill.body = Some(text.into());
            rows.push(bill);
        }
    }
    if rows.is_empty() || tag != "待整理" {
        rows.push(note);
    }
    Ok(rows)
}
