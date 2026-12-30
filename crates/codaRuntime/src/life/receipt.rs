//! 截图只产生一笔主账候选。自动入账资格、重复判定和原件保留由主账事务复核。
use super::{LifeCommand, LifeEntry, Result, TurnError, assets::Attachment, capture, category, database};
use chrono::{Local, NaiveDateTime, TimeZone};
use coda_contracts::{LifeReceipt, LifeReceiptSettings};
use regex::Regex;
use rusqlite::{Connection, params};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

// 只登记经过独立样本验收的版式。实测沿用 receipt，逐笔看 receiptPage 和 receiptIssue。
const acceptedPages: &[&str] = &[];
pub(super) const possibleDuplicate: &str = "疑似重复，请核对是否为另一笔交易";
const knownPages: &[&str] = &["wechatDetail", "wechatResult", "alipayDetail", "alipayResult"];

pub(super) fn settings(db: &Connection) -> Result<LifeReceiptSettings> {
    db.query_row(
        "select receiptAutomatic,receiptHideAmount,receiptKeepImage from lifeState where singleton=1",
        [],
        |row| {
            Ok(LifeReceiptSettings {
                automatic: row.get(0)?,
                hide_amount: row.get(1)?,
                keep_image: row.get(2)?,
            })
        },
    )
    .map_err(database::error)
}

pub(super) fn updateSettings(db: &Connection, settings: &LifeReceiptSettings) -> Result<()> {
    db.execute(
        "update lifeState set receiptAutomatic=?,receiptHideAmount=?,receiptKeepImage=? where singleton=1",
        params![settings.automatic, settings.hide_amount, settings.keep_image],
    )
    .map_err(database::error)?;
    Ok(())
}

const failed: &[&str] = &[
    "支付失败", "付款失败", "转账失败", "交易失败", "收款失败", "退款失败", "扣款失败",
    "未成功", "不成功", "支付异常", "已拒绝", "未到账", "等待收款", "待确认支付", "待扣款",
    "转账待收款", "支付结果查询中", "待处理", "等待对方确认", "未领取", "未扣款",
    "未支付", "未付款", "待付款", "待支付", "等待付款", "等待支付", "待收款", "待对方收款",
    "待对方确认", "等待对方收款", "未收款", "已取消", "交易关闭", "订单关闭", "支付取消",
    "交易取消", "订单取消", "已关闭", "已撤销", "已过期", "未完成", "待确认收款",
    "支付中", "处理中", "退款中", "退款申请中", "转账中", "待到账",
    "等待买家付款", "支付超时", "立即支付", "确认付款", "确认支付", "请付款", "尚未到账",
];
const paid: &[&str] = &["支付成功", "付款成功", "扣款成功", "支付完成", "已付款", "已支付"];
const received: &[&str] = &["收款成功", "收钱到账", "收款到账", "已收款", "收款完成", "收款入账"];
const refunded: &[&str] = &[
    "退款成功", "退款到账", "已退款", "已全额退款", "已部分退款", "退款完成", "退款已到账",
];
const transfers: &[&str] = &[
    "转账成功", "转账给", "转账金额", "转账说明", "转账单号", "转账备注", "向你转账",
    "转账用途", "转入成功", "转出成功", "转账至", "转账人", "转给", "转自", "汇款",
    "转账到账", "收到转账", "微信转账", "已转账", "个人转账", "对方已收款", "转账到",
    "交易类型转账", "交易类型:转账", "转账-转给", "转账-来自", "转账收款",
];
const statusLabels: &[&str] = &["当前状态", "交易状态", "支付状态", "退款状态", "转账状态"];
const merchantLabels: &[&str] = &[
    "商户名称", "商户全称", "收款商户", "商家名称", "商家全称", "收款方", "商家", "商户",
];
const purposeLabels: &[&str] = &["商品说明", "商品名称", "商品详情", "商品信息", "交易说明", "商品", "用途"];
const transferLabels: &[&str] = &["转账说明", "转账备注", "转账用途", "付款备注", "备注", "用途"];
const accountLabels: &[&str] = &["支付方式", "付款方式", "收款方式", "扣款方式", "付款账户", "收款账户", "到账账户"];
const refundAccounts: &[&str] = &["退款去向", "退款方式", "到账账户", "退回账户"];
const timeLabels: &[&str] = &["支付时间", "付款时间", "交易时间", "收款时间", "到账时间", "转账时间"];
const refundTimes: &[&str] = &["退款时间", "退款成功时间", "退款到账时间", "到账时间"];
const refundIds: &[&str] = &["退款单号", "退款交易号", "退款流水号"];
const originalIds: &[&str] = &[
    "原交易单号", "原交易号", "原支付单号", "原交易流水号", "原微信支付单号", "原支付宝交易号",
];
const partyLabels: &[&str] = &[
    "交易对方", "转账给", "转账到", "转账至", "转账-转给", "转账-来自", "收款人", "付款人", "对方账户", "付款方",
];
const idLabels: &[&str] = &[
    "微信支付单号", "支付宝交易号", "交易单号", "交易订单号", "转账单号", "交易流水号", "交易号",
];

fn contains(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

fn normalize(text: &str) -> String {
    text.nfkc()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{200b}' | '\u{feff}'))
        .map(|c| if c == '−' { '-' } else { c })
        .collect()
}

struct Row {
    text: String,
    y: i64,
    height: i64,
    center: i64,
    reliable: bool,
}

impl Row {
    fn prominent(&self) -> bool {
        self.y < 4800 && self.height >= 170 && (2400..=7600).contains(&self.center)
    }
}

// 先按字框中心恢复同一行的左右两列，避免把下一行的余额、优惠拼到实付上。
fn layout(input: &LifeReceipt) -> Result<Vec<Row>> {
    let invalid = || TurnError::bad("截图识别数据无效，请重新选择图片");
    if input.digest.len() != 64
        || !input.digest.bytes().all(|b| b.is_ascii_hexdigit())
        || input.lines.len() > 256
    {
        return Err(invalid());
    }
    let mut lines = Vec::new();
    let mut bytes = 0;
    for line in &input.lines {
        if !(1..=10_000).contains(&line.height)
            || !(1..=10_000).contains(&line.width)
            || !(0..=10_000 - line.width).contains(&line.x)
            || !(0..=10_000 - line.height).contains(&line.y)
            || !(1..=3).contains(&line.candidates.len())
        {
            return Err(invalid());
        }
        for candidate in &line.candidates {
            bytes += candidate.text.len();
            if bytes > 192 * 1024
                || candidate.text.len() > 2048
                || candidate.text.trim().is_empty()
                || candidate.text.chars().any(char::is_control)
                || !(0..=10_000).contains(&candidate.confidence)
            {
                return Err(invalid());
            }
        }
        lines.push(line);
    }
    lines.sort_by_key(|line| line.y + line.height / 2);
    let mut rows = Vec::new();
    let mut rest = lines.as_mut_slice();
    while let Some(&first) = rest.first() {
        let mid = first.y + first.height / 2;
        let count = rest
            .iter()
            .take_while(|line| (line.y + line.height / 2 - mid) * 2 <= first.height.min(line.height))
            .count();
        let (group, tail) = rest.split_at_mut(count);
        rest = tail;
        group.sort_by_key(|line| line.x);
        let left = group[0].x;
        let mut right = left;
        let mut row = Row {
            text: String::new(),
            y: first.y,
            height: first.height,
            center: 0,
            reliable: true,
        };
        for line in group {
            let best = &line.candidates[0];
            let value = normalize(&best.text);
            // 同分或近分的不同读法不能仅靠首选裁决，尤其是符号、小数点和流水号。
            if best.confidence < 8500 || line.candidates[1..].iter().any(|other| {
                other.confidence + 1000 >= best.confidence && normalize(&other.text) != value
            }) {
                row.reliable = false;
            }
            if right < line.x - 240
                && row.text.ends_with(|c: char| c.is_ascii_digit())
                && value.starts_with(|c: char| c.is_ascii_digit())
            {
                row.text.push(' ');
                row.reliable = false;
            }
            row.text.push_str(&value);
            right = right.max(line.x + line.width);
            row.height = row.height.max(line.height);
        }
        row.center = (left + right) / 2;
        rows.push(row);
    }
    Ok(rows)
}

fn stripLabel<'a>(text: &'a str, labels: &[&str]) -> Option<&'a str> {
    labels.iter().find_map(|label| {
        let rest = text.strip_prefix(*label)?;
        // “付款方式”和“商品金额”分别以“付款方”“商品”开头。
        if matches!(*label, "付款方" | "收款方") && rest.starts_with('式')
            || matches!(*label, "商户" | "商家") && !rest.is_empty() && !rest.starts_with(':')
            || *label == "商品" && rest.starts_with("金额")
            || *label == "转账到" && rest.starts_with('账')
        {
            return None;
        }
        Some(rest.trim_start_matches(':'))
    })
}

fn fields<'a>(rows: &'a [Row], labels: &'a [&str]) -> impl Iterator<Item = (&'a str, bool)> {
    rows.iter().enumerate().filter_map(move |(index, row)| {
        let mut value = stripLabel(&row.text, labels)?;
        let mut reliable = row.reliable;
        if value.is_empty() {
            let next = rows.get(index + 1)?;
            if next.y - row.y > 650 || next.text.contains(':') && !timestamp.is_match(&next.text)
                || role(&next.text).is_some()
                || [accountLabels, timeLabels, idLabels, merchantLabels, partyLabels, purposeLabels,
                    statusLabels, refundAccounts, refundTimes, refundIds, originalIds, transferLabels]
                    .iter().any(|keys| stripLabel(&next.text, keys).is_some())
            {
                return None;
            }
            value = &next.text;
            reliable &= next.reliable;
        }
        let value = value.trim_end_matches(['>', '›']);
        if value.is_empty() || value.chars().count() > 100 || value.contains(['¥', '\0']) {
            return None;
        }
        Some((value, reliable))
    })
}

fn field(rows: &[Row], labels: &[&str]) -> Option<String> {
    fields(rows, labels).next().map(|(value, _)| value.to_owned())
}

fn conflicting(rows: &[Row], labels: &[&str]) -> bool {
    let mut values = fields(rows, labels);
    let Some((first, _)) = values.next() else {
        return false;
    };
    values.any(|(value, _)| value != first)
}

fn transactionId(rows: &[Row], labels: &[&str]) -> Option<String> {
    let mut numbers = fields(rows, labels);
    let (id, reliable) = numbers.next()?;
    let id = id.trim_end_matches("复制");
    if !reliable || !(8..=64).contains(&id.len())
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || !id.bytes().any(|b| b.is_ascii_digit())
        || numbers.any(|(other, certain)| !certain || other.trim_end_matches("复制") != id)
    {
        return None;
    }
    Some(id.to_owned())
}

static timestamp: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:20[0-9]{2})[-年/.][0-9]{1,2}[-月/.][0-9]{1,2}日?([0-9]{2}:[0-9]{2}(?::[0-9]{2})?)$")
        .expect("receipt time")
});

fn localTime(value: &str) -> Option<i64> {
    let clock = timestamp.captures(value)?.get(1)?;
    let date = value[..clock.start()].trim_end_matches('日').replace(['年', '月', '.', '/'], "-");
    let pattern = if clock.len() == 5 { "%Y-%m-%d %H:%M" } else { "%Y-%m-%d %H:%M:%S" };
    let time = NaiveDateTime::parse_from_str(&format!("{date} {}", clock.as_str()), pattern).ok()?;
    Some(Local.from_local_datetime(&time).single()?.timestamp_millis())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Actual,
    Refund,
    Payment,
    Original,
    Discount,
    Balance,
    Display,
}

fn role(label: &str) -> Option<Role> {
    let label = label.trim_end_matches([':', '(', ')']);
    [
        (Role::Refund, &["退款金额", "退回金额", "已退款", "退款到账", "退款成功", "退款", "已退金额"][..]),
        (Role::Balance, &["可用余额", "账户余额", "剩余余额", "余额", "积分", "返现", "余额金额", "手续费"]),
        (Role::Discount, &["优惠金额", "优惠合计", "优惠券", "优惠", "立减", "减免", "抵扣", "红包", "已省", "折扣", "优惠券金额", "抵扣金额"]),
        (Role::Original, &["订单金额", "商品金额", "原价", "原金额", "原支付金额", "原交易金额", "优惠前金额"]),
        (Role::Actual, &["实际支付金额", "实付金额", "实付款", "实付", "实际付款", "实际支付", "实际到账", "实收金额", "实收"]),
        (Role::Payment, &["收款金额", "转账金额", "付款金额", "支付金额", "交易金额", "合计", "支出", "收入"]),
        (Role::Display, &["支付成功", "付款成功", "收款成功", "转账成功", "交易成功"]),
    ].into_iter().find_map(|(kind, labels)| labels.iter().any(|s| label.ends_with(s)).then_some(kind))
        .or_else(|| (label == "金额").then_some(Role::Payment))
}

static price: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[+¥-]{0,2}[0-9][0-9.,]*元?").expect("receipt price")
});

fn cents(token: &str) -> Option<i64> {
    let number = token.trim_start_matches(['+', '-', '¥']).trim_end_matches('元');
    let (whole, part) = number.split_once('.').unwrap_or((number, ""));
    if number.ends_with('.') || part.len() > 2 || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if whole.contains(',') {
        let mut groups = whole.split(',');
        if !matches!(groups.next()?.len(), 1..=3) || !groups.all(|g| g.len() == 3) {
            return None;
        }
    }
    let digits = whole.replace(',', "");
    if digits.len() > 10 {
        return None;
    }
    format!("{digits}{part:0<2}").parse().ok()
}

struct Amount {
    role: Role,
    value: i64,
    index: usize,
    sign: Option<&'static str>,
}

fn amounts(rows: &[Row]) -> (Vec<Amount>, bool) {
    let mut found = Vec::new();
    let mut ambiguous = false;
    for (index, row) in rows.iter().enumerate() {
        let mut start = 0;
        for part in price.find_iter(&row.text) {
            let token = part.as_str();
            let before = &row.text[start..part.start()];
            let after = &row.text[part.end()..];
            start = part.end();
            let mut label = role(before);
            if label.is_none() && part.start() == 0 && index > 0 {
                let previous = &rows[index - 1];
                if row.y - previous.y <= 600 {
                    label = role(&previous.text);
                }
            }
            let sign = if token.contains('+') {
                Some("in")
            } else if token.contains('-') {
                Some("out")
            } else {
                None
            };
            let standalone = part.start() == 0 && after.is_empty();
            let currency = token.contains(['¥', '元']);
            let display = standalone && (currency || sign.is_some() || token.contains('.') && row.prominent());
            let inline = currency && contains(before, &["成功", "到账", "已支付", "已付款", "合计", "发票", "小票", "支付凭证"]);
            if label.is_none() && !display && !inline {
                continue;
            }
            if after.starts_with([':', '/', '-']) || before.ends_with('.') && label.is_none() {
                continue;
            }
            if label == Some(Role::Display) && !currency && sign.is_none() && !token.contains('.') {
                continue;
            }
            let Some(value) = cents(token) else {
                ambiguous = true;
                continue;
            };
            ambiguous |= contains(token, &["+-", "-+", "--", "++", "¥¥"])
                || after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '%');
            found.push(Amount {
                role: label.unwrap_or(Role::Display),
                value,
                index,
                sign,
            });
        }
    }
    (found, ambiguous)
}

// 余额不能作实付，原价减优惠只用于校验。退款只取本次退回的金额。
fn selectAmount(values: &[Amount], refund: bool) -> (Option<&Amount>, bool) {
    let first = |kind| values.iter().find(|a| a.role == kind);
    let display = first(Role::Display);
    let original = first(Role::Original);
    let discounts: i64 = values.iter().filter(|a| a.role == Role::Discount).map(|a| a.value).sum();
    if refund {
        let amount = first(Role::Refund).or_else(|| display.filter(|a| a.sign == Some("in")));
        let conflict = values.iter().any(|a| {
            (a.role == Role::Refund || a.role == Role::Display && a.sign == Some("in"))
                && amount.is_some_and(|selected| a.value != selected.value)
        });
        return (amount, conflict);
    }
    let selected = first(Role::Actual).or(display).or_else(|| first(Role::Payment));
    let Some(amount) = selected else { return (None, true) };
    let conflict = values.iter().any(|a| match a.role {
        Role::Actual | Role::Display => a.value != amount.value,
        Role::Payment | Role::Original => a.value != amount.value && a.value - discounts != amount.value,
        Role::Refund => true,
        Role::Discount | Role::Balance => false,
    });
    let uncertainDiscount = discounts > 0 && match original {
        Some(gross) => gross.value - discounts != amount.value,
        None => amount.role != Role::Actual,
    };
    (Some(amount), conflict || uncertainDiscount)
}

fn channel(rows: &[Row]) -> Option<&'static str> {
    let mut wechat = false;
    let mut alipay = false;
    for row in rows {
        if [purposeLabels, transferLabels, merchantLabels, partyLabels]
            .iter()
            .any(|labels| stripLabel(&row.text, labels).is_some())
        {
            continue;
        }
        wechat |= row.text == "微信" || contains(&row.text, &[
            "微信支付", "微信收款", "微信转账", "微信付款", "微信零钱", "零钱通", "财付通",
        ]);
        alipay |= contains(&row.text, &["支付宝", "花呗", "余额宝"]);
    }
    match (wechat, alipay) {
        (true, false) => Some("微信"),
        (false, true) => Some("支付宝"),
        _ => None,
    }
}

fn completed(row: &Row) -> bool {
    let status = stripLabel(&row.text, statusLabels).unwrap_or(&row.text);
    if [purposeLabels, merchantLabels, timeLabels, refundTimes, accountLabels, idLabels]
        .iter()
        .any(|labels| stripLabel(status, labels).is_some())
    {
        return false;
    }
    contains(status, paid) || contains(status, received) || contains(status, refunded)
        || contains(status, &["交易成功", "转账成功", "转账到账", "收到转账", "已转账", "已到账"])
}

fn exactStatus(text: &str) -> bool {
    let state = stripLabel(text, statusLabels).unwrap_or(text);
    let state = match state {
        "微信支付成功" => "支付成功",
        _ => state.strip_prefix("微信支付").or_else(|| state.strip_prefix("支付宝")).unwrap_or(state),
    };
    paid.contains(&state) || received.contains(&state) || refunded.contains(&state)
        || matches!(state, "交易成功" | "转账成功" | "对方已收款" | "收到转账")
}

fn page(rows: &[Row], entry: &LifeEntry, status: usize, amount: &Amount) -> Option<&'static str> {
    let header = &rows[status];
    let total = &rows[amount.index];
    if header.height == 0 || !exactStatus(&header.text) {
        return None;
    }
    let title = rows.iter().find(|row| {
        row.y < 2000 && matches!(
            row.text.as_str(), "账单详情" | "交易详情" | "支付详情" | "退款详情" | "微信支付凭证" | "支付宝账单详情"
        )
    });
    let accounts = if entry.kind == "refund" { refundAccounts } else { accountLabels };
    let account = rows.iter().find(|r| stripLabel(&r.text, accounts).is_some())?;
    // 账户名称可以提示渠道，单凭花呗、零钱通等字样不能认定支付版式。
    let (detail, result) = match entry.channel.as_deref()? {
        "微信" if rows.iter().any(|row| {
            row.reliable && (matches!(row.text.as_str(), "微信支付" | "微信支付凭证" | "微信支付成功")
                || row.text.starts_with("微信支付单号"))
        }) => ("wechatDetail", "wechatResult"),
        "支付宝" if rows.iter().any(|row| {
            row.reliable && (matches!(row.text.as_str(), "支付宝" | "支付宝支付成功" | "支付宝账单详情")
                || row.text.starts_with("支付宝交易号"))
        }) => ("alipayDetail", "alipayResult"),
        _ => return None,
    };
    if let Some(title) = title {
        let labeled = stripLabel(&header.text, statusLabels).is_some()
            || status > 0 && stripLabel(&rows[status - 1].text, statusLabels).is_some();
        if !labeled || title.y >= header.y || title.y >= total.y || header.y >= account.y
            || entry.transaction_id.is_none()
            || !(total.prominent() || matches!(amount.role, Role::Actual | Role::Refund))
        {
            return None;
        }
        return Some(detail);
    }
    if header.prominent() && total.prominent() && total.y > header.y
        && total.y - header.y <= 2400 && account.y > total.y
    {
        return Some(result);
    }
    None
}

fn direction(rows: &[Row], values: &[Amount], refund: bool) -> Option<&'static str> {
    let mut incoming = refund;
    let mut outgoing = false;
    for row in rows {
        let text = row.text.as_str();
        if refund || [purposeLabels, transferLabels, merchantLabels, accountLabels, idLabels]
            .iter().any(|keys| stripLabel(text, keys).is_some()) {
            continue;
        }
        incoming |= contains(text, &["收到转账", "向你转账", "转账到账", "转账-来自", "转入成功", "收入", "收款金额", "实收"])
            || contains(text, received) && !text.contains("对方已收款");
        outgoing |= contains(text, paid)
            || contains(text, &["对方已收款", "转账给", "已转账", "转账-转给", "转账至", "转出成功", "支出", "付款金额", "实付"])
            || text.starts_with("转账到") && !text.starts_with("转账到账");
    }
    for amount in values {
        let relevant = if refund {
            amount.role == Role::Refund || amount.role == Role::Display && amount.sign == Some("in")
        } else {
            matches!(amount.role, Role::Actual | Role::Display | Role::Payment)
        };
        if relevant {
            incoming |= amount.sign == Some("in");
            outgoing |= amount.sign == Some("out");
        }
    }
    match (incoming, outgoing) {
        (true, false) => Some("in"),
        (false, true) => Some("out"),
        _ => None,
    }
}

fn parse(rows: &[Row], screenshot: bool) -> Result<Option<LifeEntry>> {
    let text = rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>().join("\n");
    if contains(&text, failed) {
        return Ok(None);
    }
    let status = rows.iter().position(completed);
    let detail = contains(&text, &["账单详情", "交易详情", "支付凭证", "退款详情"]);
    let manual = !screenshot && contains(&text, &["发票", "小票", "实付"]);
    let transfer = contains(&text, transfers)
        || rows.iter().any(|row| matches!(row.text.as_str(), "转账" | "转入" | "转出"));
    let platform = channel(rows);
    let payment = contains(&text, &["实付", "实收", "退款金额", "支付金额", "收款金额"]);
    if status.is_none() && !detail && !manual && !(screenshot && (transfer || payment)) {
        return Ok(None);
    }
    let refundCompleted = rows.iter().any(|row| completed(row) && contains(&row.text, refunded));
    let refundDetail = contains(&text, &["退款详情", "交易类型退款", "交易类型:退款"])
        || field(rows, refundIds).is_some();
    if !refundCompleted && !refundDetail && contains(&text, &["已退还", "已退回"]) {
        return Ok(None);
    }
    let refund = refundCompleted || refundDetail;
    let (values, ambiguous) = amounts(rows);
    let (selected, mismatch) = selectAmount(&values, refund);
    let value = selected.map(|a| a.value).filter(|v| *v > 0);
    // 普通消息、截图教程或孤立数字缺少交易字段，不能只凭平台字样建账。
    if screenshot {
        let hasField = rows.iter().any(|row| {
            [merchantLabels, partyLabels, accountLabels, idLabels, timeLabels, refundIds, refundTimes]
                .iter().any(|keys| stripLabel(&row.text, keys).is_some())
        });
        let summary = status.zip(selected).is_some_and(|(header, amount)| {
            exactStatus(&rows[header].text)
                && (platform.is_some() || rows[header].prominent() && rows[amount.index].prominent())
        });
        let labeledAmount = values.iter().any(|amount| {
            matches!(amount.role, Role::Actual | Role::Refund | Role::Payment)
        });
        let unknownAmount = status.is_some() && payment && platform.is_some();
        if !summary && !hasField && !labeledAmount && !unknownAmount
            || status.is_none() && !detail && (platform.is_none() || values.is_empty())
        {
            return Ok(None);
        }
    } else if value.is_none() {
        return Ok(None);
    }
    let movement = direction(rows, &values, refund);
    let (kind, fallback) = match (refund, movement) {
        (true, _) => ("refund", "退款"),
        (_, Some("in")) => ("income", "收款"),
        _ => ("expense", "支付"),
    };
    let party = field(rows, partyLabels);
    let merchant = field(rows, merchantLabels);
    let purposes = if transfer { transferLabels } else { purposeLabels };
    let purpose = field(rows, purposes);
    let title = purpose.as_ref().or(merchant.as_ref()).or(party.as_ref())
        .map(String::as_str).unwrap_or(if transfer { "转账" } else { fallback });
    let times = if refund { refundTimes } else { timeLabels };
    let mut timestamps = fields(rows, times);
    let time = timestamps.next().map(|(value, _)| value);
    let now = Local::now().timestamp_millis();
    let at = time.and_then(localTime);
    let timeConflict = timestamps.any(|(value, _)| localTime(value) != at);
    let mut entry = capture::base(kind, title, at.unwrap_or(now))?;
    entry.cents = value;
    entry.channel = platform.map(str::to_owned);
    entry.direction = movement.map(str::to_owned);
    entry.purpose = purpose;
    entry.account = field(rows, if refund { refundAccounts } else { accountLabels });
    let partyConflict = transfer && party.is_some() && merchant.is_some() && party != merchant;
    if transfer {
        entry.counterparty = party.or(merchant);
        entry.tags.push("个人转账".into());
    } else {
        entry.merchant = merchant;
        entry.counterparty = party;
    }
    entry.tags.push("票据".into());
    // 退款和原交易各有流水号，商户订单号也不能代替平台交易号。
    let ids = if refund { refundIds } else { idLabels };
    entry.transaction_id = transactionId(rows, ids);
    category::normalizeDirection(&mut entry);
    if !screenshot {
        return Ok(Some(entry));
    }
    entry.receipt_page = status.zip(selected)
        .and_then(|(status, amount)| page(rows, &entry, status, amount))
        .map(str::to_owned);
    let foreign = contains(&text.to_ascii_uppercase(), &[
        "美元", "港币", "港元", "日元", "日圆", "欧元", "英镑", "台币", "韩元",
        "USD", "HKD", "JPY", "GBP", "EUR", "TWD", "KRW", "$", "€", "£", "₩",
    ]);
    let unclearId = entry.transaction_id.is_none() && rows.iter().any(|r| stripLabel(&r.text, ids).is_some());
    let accounts = if refund { refundAccounts } else { accountLabels };
    let conflictingFields = [accounts, merchantLabels, partyLabels, purposes]
        .iter()
        .any(|labels| conflicting(rows, labels));
    let issue = if value.is_none() || mismatch || ambiguous || foreign {
        Some("请核对币种与实际金额")
    } else if status.is_none() {
        Some("请核对交易是否完成")
    } else if movement.is_none() {
        Some("请核对收付方向")
    } else if unclearId || conflictingFields || partyConflict || transfer && refund
        || rows.iter().any(|r| !r.reliable)
        || rows.iter().filter(|r| completed(r)).count() > 1 {
        Some("识别结果有歧义，请核对交易")
    } else if entry.receipt_page.is_none() {
        Some("请核对新的支付版面")
    } else if timeConflict || at.is_none_or(|t| t > now + 300_000) {
        Some("请核对交易时间")
    } else if transfer && (entry.counterparty.is_none() || entry.purpose.is_none()) {
        Some("请核对交易对方和转账用途")
    } else if entry.account.is_none() {
        Some("请核对收付账户")
    } else if entry.merchant.is_none() && entry.counterparty.is_none() && entry.purpose.is_none() {
        Some("请核对交易对方")
    } else {
        None
    };
    if foreign || mismatch || ambiguous {
        entry.cents = None;
    }
    entry.receipt_issue = issue.map(str::to_owned);
    entry.pending = issue.map(|_| true);
    Ok(Some(entry))
}

fn textRows(text: &str) -> Vec<Row> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| Row {
            text: normalize(line),
            y: 0,
            height: 0,
            center: 0,
            reliable: true,
        })
        .collect()
}

pub(super) fn recognize(
    command: &LifeCommand,
    attachment: Option<&Attachment>,
) -> Result<Option<(LifeEntry, Option<String>)>> {
    if !command.items.is_empty()
        || command.pending.is_some()
        || command.confirmed.is_some()
        || command.remember.is_some()
        || attachment.is_some_and(|file| !file.meta.mime.starts_with("image/"))
    {
        return Err(TurnError::bad("请单独提交一张支付截图"));
    }
    let (digest, rows) = if let Some(input) = &command.receipt {
        if command.text.is_some() || attachment.is_some_and(|file| {
            !file.meta.digest.eq_ignore_ascii_case(&input.digest)
        }) {
            return Err(TurnError::bad("截图与识别结果不一致"));
        }
        let rows = layout(input)?;
        (input.digest.to_ascii_lowercase(), rows)
    } else {
        // 旧版桌面 OCR 和手工补全只有文字，不能凭行序假定字框和置信度。
        let file = attachment.ok_or_else(|| TurnError::bad("请选择一张支付截图"))?;
        let text = command.text.as_deref().unwrap_or_default();
        if text.len() > 64 * 1024 || text.contains('\0') {
            return Err(TurnError::bad("请核对截图文字和长度"));
        }
        (file.meta.digest.clone(), textRows(text))
    };
    let Some(mut entry) = parse(&rows, true)? else {
        return Ok(None);
    };
    entry.image_digest = Some(digest);
    let original = if entry.kind == "refund" && entry.channel.is_some() {
        transactionId(&rows, originalIds).filter(|id| Some(id) != entry.transaction_id.as_ref())
    } else {
        None
    };
    Ok(Some((entry, original)))
}

// 用户主动收纳的 OCR 文本仍需本人确认，缺少位置时不推断受支持版面。
pub(super) fn fromText(text: &str) -> Result<Option<LifeEntry>> {
    parse(&textRows(text), false)
}

// 保存只允许修改账单字段，截图来源和版式由宿主延续。收纳附件走独立的主动选择流程。
pub(super) fn preserve(
    item: &mut LifeEntry,
    old: &LifeEntry,
    uploading: bool,
) -> Result<()> {
    if item.image_digest.is_some() && item.image_digest != old.image_digest
        || item.receipt_page.is_some() && item.receipt_page != old.receipt_page
        || item.receipt_issue.is_some() && item.receipt_issue != old.receipt_issue
        || uploading && old.image_digest.is_some()
    {
        return Err(TurnError::bad("请从智能记账提交截图，修改账单时保留原凭证"));
    }
    if old.cents.is_some() && item.cents.is_none() && item.pending == Some(true) {
        return Err(TurnError::bad("请核对原账金额"));
    }
    if old.image_digest.is_none() {
        return Ok(());
    }
    if item.transaction_id.is_none() {
        item.transaction_id.clone_from(&old.transaction_id);
    }
    if item.channel.is_none() {
        item.channel.clone_from(&old.channel);
    }
    item.image_digest.clone_from(&old.image_digest);
    item.receipt_page.clone_from(&old.receipt_page);
    item.receipt_issue = if item.pending == Some(true) {
        old.receipt_issue.clone()
    } else {
        None
    };
    Ok(())
}

pub(super) fn validate(entry: &LifeEntry) -> Result<()> {
    let invalid = || TurnError::bad("请核对截图来源、识别结果与账单状态");
    let Some(digest) = &entry.image_digest else {
        if entry.receipt_page.is_some() || entry.receipt_issue.is_some()
            || entry.source.as_deref() == Some("智能记账")
        {
            return Err(invalid());
        }
        return Ok(());
    };
    let wrongDirection = matches!(
        (entry.kind.as_str(), entry.direction.as_deref()),
        ("income" | "refund", Some("out" | "expense")) | ("expense", Some("in" | "income"))
    );
    if entry.source.as_deref() != Some("智能记账")
        || entry.pending != Some(true) && wrongDirection
        || entry.cents.is_none() && entry.receipt_issue.is_none()
        || !matches!(entry.kind.as_str(), "expense" | "income" | "refund" | "transfer")
        || digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || entry.receipt_page.as_deref().is_some_and(|page| !knownPages.contains(&page))
        || entry.receipt_issue.as_deref().is_some_and(|issue| {
            entry.pending != Some(true) || issue.trim().is_empty()
                || issue.chars().count() > 100 || issue.chars().any(char::is_control)
        })
        || entry.asset.as_ref().is_some_and(|asset| {
            // 合并时有可能只保留转入原件，其来源已由 transfers 单独核对。
            let belongsToPeer = &asset.digest != digest && entry.transfer_peer.as_ref()
                .and_then(|peer| peer.asset_digest.as_ref()) == Some(&asset.digest);
            !belongsToPeer && (&asset.digest != digest || !asset.mime.starts_with("image/"))
        })
    {
        return Err(invalid());
    }
    Ok(())
}

// 本地时间只显示到分钟的账单和带秒的付款结果可互相提示。此键永远不能用于覆盖原账。
pub(super) fn similarKey(entry: &LifeEntry) -> Option<(i64, i64, String, String)> {
    if entry.conflict == Some(true)
        || !matches!(entry.kind.as_str(), "expense" | "income" | "refund" | "transfer")
    {
        return None;
    }
    let subject = entry.merchant.as_ref().or(entry.counterparty.as_ref())
        .or_else(|| entry.image_digest.is_none().then_some(&entry.title))?;
    Some((
        entry.at.div_euclid(60_000),
        entry.cents?,
        normalize(subject),
        normalize(entry.account.as_deref()?),
    ))
}

pub(super) fn similar(db: &Connection, entry: &LifeEntry) -> Result<bool> {
    let Some(key) = similarKey(entry) else {
        return Ok(false);
    };
    let start = key.0 * 60_000;
    let mut statement = db.prepare_cached(
        "select entry from lifeEntries where at>=? and at<? and cents=? and conflict=0
            and account is not null and id is not ?",
    ).map_err(database::error)?;
    let mut rows = statement
        .query(params![start, start + 60_000, key.1, entry.id])
        .map_err(database::error)?;
    while let Some(row) = rows.next().map_err(database::error)? {
        let other = database::decode(row.get(0).map_err(database::error)?).map_err(database::error)?;
        if similarKey(&other).as_ref() == Some(&key) {
            return Ok(true);
        }
    }
    Ok(false)
}

// 退款只凭同渠道的原交易号关联唯一、已确认且仍有足额可退的原支出。
fn linkRefund(db: &Connection, entry: &mut LifeEntry, transaction: Option<&str>) -> Result<bool> {
    let (Some(channel), Some(transaction), Some(cents)) =
        (entry.channel.as_deref(), transaction, entry.cents)
    else {
        return Ok(false);
    };
    let keys = category::transactionKeys(Some(channel), transaction);
    let mut lookup = db.prepare_cached(
        "select entry, cents - (select coalesce(sum(cents),0) from lifeRefunds
                               where original=e.id and pending=0)
         from lifeEntries e where transactionKey=?1 and conflict=0 and pending=0 and kind='expense' and cycle is null
         and json_extract(entry,'$.refundOf') is null
         and not exists(select 1 from lifeRefunds where original=e.id and not valid)",
    ).map_err(database::error)?;
    let mut matched = None;
    for key in keys {
        let mut rows = lookup.query([key]).map_err(database::error)?;
        if let Some(row) = rows.next().map_err(database::error)? {
            if matched.is_some() || row.get::<_, i64>(1).map_err(database::error)? < cents {
                return Ok(false);
            }
            matched = Some(database::decode(row.get(0).map_err(database::error)?).map_err(database::error)?);
        }
    }
    let Some(original) = matched else { return Ok(false) };
    entry.refund_of = original.id;
    entry.category = original.category;
    entry.category_id = original.category_id;
    entry.subcategory = original.subcategory;
    Ok(entry.refund_of.is_some() && entry.category_id.is_some())
}

pub(super) fn decide(
    db: &Connection,
    entry: &mut LifeEntry,
    original: Option<&str>,
    settings: &LifeReceiptSettings,
    conflicts: &mut Vec<String>,
) -> Result<()> {
    let reliable = if entry.kind == "refund" {
        linkRefund(db, entry, original)?
    } else {
        category::classify(db, entry, false)?
    };
    let issue = if similar(db, entry)? {
        conflicts.push(possibleDuplicate.into());
        Some(possibleDuplicate)
    } else if let Some(issue) = entry.receipt_issue.as_deref() {
        Some(issue)
    } else if entry.kind == "refund" && entry.refund_of.is_none() {
        Some("请核对退款金额和原支出")
    } else if !reliable || entry.pending == Some(true) {
        Some(if entry.kind != "refund" && category::isTransfer(entry) {
            "请核对交易对方、收付方向、用途与本人固定规则"
        } else {
            "请核对本笔分类"
        })
    } else if !settings.automatic {
        Some("已选择逐笔确认")
    } else if entry.receipt_page.as_deref().is_none_or(|page| !acceptedPages.contains(&page)) {
        Some("该支付版式尚待验收，请核对本笔")
    } else {
        None
    };
    entry.pending = issue.map(|_| true);
    entry.receipt_issue = issue.map(str::to_owned);
    Ok(())
}
