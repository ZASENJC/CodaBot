use super::{
    Access, Book, LifeCommand, LifeEntry, LifeResult, Result, TurnError, category, query,
    receipt, transfers, validate,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use coda_docs::excel::{csv, openWorkbookBytes, xlsxReader, xlsxWriter};
use serde_json::{Value, json};

const legacyColumns: usize = 10;
const categoryColumns: usize = 19;
pub(super) const importSource: &str = "账单导入";
const transferColumns: usize = 20;
const headers: [&str; 21] = [
    "类型",
    "项目",
    "金额",
    "时间",
    "分类",
    "账户",
    "转入账户",
    "备注",
    "周期",
    "标签",
    "二级分类",
    "分类标识",
    "商户",
    "交易对方",
    "收付方向",
    "用途",
    "交易标识",
    "渠道",
    "待确认",
    "转入流水",
    "采集来源",
];
const types: [&str; 5] = ["支出", "收入", "退款", "转账", "预算"];

fn invalid() -> TurnError {
    TurnError::bad("请使用生活账本导出的列格式，核对项目、时间和正数金额")
}

fn columns(item: &LifeEntry) -> Result<Vec<String>> {
    let index = Access::Ledger
        .kinds()
        .iter()
        .position(|&k| k == item.kind)
        .ok_or_else(invalid)?;
    let amount = match item.cents {
        Some(cents) => format!("{}.{:02}", cents / 100, cents % 100),
        None if item.pending == Some(true) => String::new(),
        None => return Err(invalid()),
    };
    let at = DateTime::from_timestamp_millis(item.at)
        .ok_or_else(invalid)?
        .to_rfc3339();
    // 文件只携带交易资料，原件由账本按记录授权读取。
    let mut peer = item.transfer_peer.clone();
    if let Some(peer) = &mut peer {
        peer.asset_digest = None;
        peer.image_digest = None;
        peer.receipt_page = None;
        peer.receipt_issue = None;
    }
    let columns = vec![
        types[index].into(),
        item.title.clone(),
        amount,
        at,
        item.category.clone().unwrap_or_default(),
        item.account.clone().unwrap_or_default(),
        item.destination.clone().unwrap_or_default(),
        item.body.clone().unwrap_or_default(),
        item.cycle.clone().unwrap_or_default(),
        serde_json::to_string(&item.tags).map_err(|_| invalid())?,
        item.subcategory.clone().unwrap_or_default(),
        item.category_id.clone().unwrap_or_default(),
        item.merchant.clone().unwrap_or_default(),
        item.counterparty.clone().unwrap_or_default(),
        item.direction.clone().unwrap_or_default(),
        item.purpose.clone().unwrap_or_default(),
        item.transaction_id.clone().unwrap_or_default(),
        item.channel.clone().unwrap_or_default(),
        item.pending
            .map(|value| value.to_string())
            .unwrap_or_default(),
        peer.map(|row| serde_json::to_string(&row))
            .transpose()
            .map_err(|_| invalid())?
            .unwrap_or_default(),
        item.source.clone().unwrap_or_default(),
    ];
    Ok(columns
        .iter()
        .map(|s| {
            if s.starts_with('\'') {
                format!("'{s}")
            } else {
                csv::sanitizeCsvFormulaInjection(s, false)
            }
        })
        .collect())
}

fn amount(value: &str) -> Result<i64> {
    let (major, minor) = value.split_once('.').unwrap_or((value, ""));
    if major.is_empty()
        || minor.len() > 2
        || !major
            .bytes()
            .chain(minor.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(invalid());
    }
    format!("{major}{minor:0<2}")
        .parse::<i64>()
        .map_err(|_| invalid())
}

fn entry(row: &[String]) -> Result<LifeEntry> {
    let get = |n: usize| row.get(n).map(String::as_str).unwrap_or("");
    let index = types
        .iter()
        .position(|&name| name == get(0))
        .ok_or_else(invalid)?;
    let at = DateTime::parse_from_rfc3339(get(3))
        .map_err(|_| invalid())?
        .timestamp_millis();
    let field = |n| (!get(n).is_empty()).then(|| get(n));
    let cents = field(2).map(amount).transpose()?;
    let mut item: LifeEntry = serde_json::from_value(json!({
        "kind":Access::Ledger.kinds()[index], "title":get(1), "cents":cents, "at":at,
        "category":field(4), "account":field(5), "destination":field(6), "body":field(7), "cycle":field(8),
        "subcategory":field(10), "categoryId":field(11), "merchant":field(12), "counterparty":field(13),
        "direction":field(14), "purpose":field(15), "transactionId":field(16), "channel":field(17),
        "source":field(20),
    })).map_err(|_| invalid())?;
    if let Some(tags) = field(9) {
        item.tags = serde_json::from_str(tags).map_err(|_| invalid())?;
    }
    item.pending = field(18)
        .map(str::parse)
        .transpose()
        .map_err(|_| invalid())?;
    // 金额空白只表示待补录，文件不传递截图身份和原件权限。
    if item.cents.is_none() || item.source.as_deref() == Some("智能记账") {
        item.source = Some(importSource.into());
    }
    category::migrate(&mut item);
    validate(&mut item)?;
    Ok(item)
}

// 导入不能代替逐笔核对。只恢复两侧的待确认交易，不采用文件给出的记录标识、修订或附件。
fn splitTransfer(outgoing: &mut LifeEntry, text: &str) -> Result<LifeEntry> {
    let mut peer: coda_contracts::LifeTransferPeer =
        serde_json::from_str(text).map_err(|_| invalid())?;
    if peer.image_digest.is_some() || peer.receipt_page.is_some() || peer.receipt_issue.is_some() {
        return Err(invalid());
    }
    if peer.source.as_deref() == Some("智能记账") {
        peer.source = Some(importSource.into());
    }
    transfers::validateDetails(outgoing, &peer)?;
    let mut incoming = transfers::incoming(peer, None)?;
    incoming.group = Some(super::newId());
    outgoing.group.clone_from(&incoming.group);
    outgoing.pending = Some(true);
    outgoing.destination = None;
    validate(&mut incoming)?;
    Ok(incoming)
}

fn decode(format: &str, input: &str) -> Result<Vec<LifeEntry>> {
    if input.len() > 4 * 1024 * 1024 {
        return Err(TurnError::bad("导入文件最多 3 MB"));
    }
    let bytes = STANDARD.decode(input).map_err(|_| invalid())?;
    let csvText = match format {
        "csv" => {
            csv::decodeCsvTextWithEncoding(&bytes)
                .map_err(|_| invalid())?
                .0
        }
        "xlsx" => {
            let mut model = openWorkbookBytes(&bytes, "ledger.xlsx").map_err(|_| invalid())?;
            if model.sheets.len() != 1 {
                return Err(invalid());
            }
            xlsxReader::ensureSheetLoaded(&mut model, 0).map_err(|_| invalid())?;
            let mut outside = false;
            model.sheets[0].iterAllNonEmpty(|row, col, _| {
                outside |= row > 1000 || col >= headers.len() as u32;
            });
            if outside {
                return Err(invalid());
            }
            csv::serializeSheetToCsvWithOptions(&model, 0, ',', false, true)
        }
        _ => return Err(invalid()),
    };
    let mut rows = csv::parseCsvRows(csvText.trim_start_matches('\u{feff}'), ',');
    let header = rows.first().ok_or_else(invalid)?;
    let current = header.as_slice() == headers || header.as_slice() == &headers[..transferColumns];
    if (!current
        && header.as_slice() != &headers[..categoryColumns]
        && header.as_slice() != &headers[..legacyColumns])
        || !(2..=1001).contains(&rows.len())
        || rows[1..].iter().any(|row| row.len() > header.len())
    {
        return Err(invalid());
    }
    let mut items = Vec::new();
    for row in &mut rows[1..] {
        if current {
            // 反解导出时添加的防公式前缀，保留流水号本身的引号及正负号。
            for field in row.iter_mut() {
                if let Some(raw) = field.strip_prefix('\'')
                    && (raw.starts_with('\'')
                        || csv::sanitizeCsvFormulaInjection(raw, false) == *field)
                {
                    field.remove(0);
                }
            }
        }
        let mut item = entry(row)?;
        if let Some(text) = row.get(categoryColumns).filter(|text| !text.is_empty()) {
            let incoming = splitTransfer(&mut item, text)?;
            items.push(item);
            items.push(incoming);
        } else {
            items.push(item);
        }
        if items.len() > 1000 {
            return Err(TurnError::bad("两侧流水分别核对，每次最多导入 1000 条记录"));
        }
    }
    Ok(items)
}

fn ical(book: &Book) -> Result<Vec<u8>> {
    let mut output =
        String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Coda Bot//Life//ZH\r\n");
    let stamp = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let date = |at| {
        DateTime::from_timestamp_millis(at)
            .map(|d| d.format("%Y%m%dT%H%M%SZ").to_string())
            .ok_or_else(invalid)
    };
    for (id, item) in &book.entries {
        if item.kind != "event" || item.done == Some(true) || item.conflict == Some(true) {
            continue;
        }
        let title = item
            .title
            .replace('\\', "\\\\")
            .replace(',', "\\,")
            .replace(';', "\\;")
            .replace('\r', "")
            .replace('\n', "\\n");
        let start = date(item.at)?;
        let end = date(item.until.ok_or_else(invalid)?)?;
        output.push_str(&format!("BEGIN:VEVENT\r\nUID:{id}@coda\r\nDTSTAMP:{stamp}\r\nDTSTART:{start}\r\nDTEND:{end}\r\nSUMMARY:{title}\r\n"));
        if let Some(cycle) = &item.cycle {
            output.push_str(&format!("RRULE:FREQ={}\r\n", cycle.to_ascii_uppercase()));
        }
        if let Some(minutes) = item.alert {
            output.push_str(&format!("BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:{title}\r\nTRIGGER:-PT{minutes}M\r\nEND:VALARM\r\n"));
        }
        output.push_str("END:VEVENT\r\n");
    }
    output.push_str("END:VCALENDAR\r\n");
    Ok(output.into_bytes())
}

fn encode(book: &Book, format: &str) -> Result<Vec<u8>> {
    if format == "ics" {
        return ical(book);
    }
    let mut items: Vec<_> = book
        .entries
        .values()
        .filter(|i| Access::Ledger.allows(&i.kind) && i.conflict != Some(true))
        .collect();
    items.sort_by_key(|i| i.at);
    let rows = items.into_iter().map(columns).collect::<Result<Vec<_>>>()?;
    match format {
        "csv" => {
            let mut text = format!("\u{feff}{}\r\n", headers.join(","));
            for row in rows {
                let cells: Vec<_> = row
                    .iter()
                    .map(|s| format!("\"{}\"", s.replace('"', "\"\"")))
                    .collect();
                text.push_str(&cells.join(","));
                text.push_str("\r\n");
            }
            Ok(text.into_bytes())
        }
        "xlsx" => {
            if rows.iter().flatten().any(|cell| {
                cell.encode_utf16().count() > 32767 || cell.trim_start().starts_with('=')
            }) {
                return Err(TurnError::bad("请用 CSV 导出长文本或公式样式的备注"));
            }
            let sheet = xlsxWriter::CreateSheetSpec {
                name: "账本".into(),
                headers: headers.iter().map(|s| s.to_string()).collect(),
                rows: rows
                    .into_iter()
                    .map(|r| r.into_iter().map(Value::String).collect())
                    .collect(),
                freezeHeader: true,
                columnFormats: Vec::new(),
            };
            xlsxWriter::buildStructuredXlsx(&xlsxWriter::CreateWorkbookSpec {
                sheets: vec![sheet],
            })
            .map_err(|_| invalid())
        }
        _ => Err(invalid()),
    }
}

pub(super) fn transfer(book: &Book, command: &LifeCommand) -> Result<LifeResult> {
    let format = command.format.as_deref().unwrap_or_default();
    let mut result = query::result(book, Access::Page, Vec::new());
    if command.action == "export" {
        result.file = Some(STANDARD.encode(encode(book, format)?));
    } else {
        result.items = decode(format, command.text.as_deref().unwrap_or_default())?;
        result.total = result.items.len() as i64;
        let mut seen = std::collections::HashSet::new();
        let mut transactions = std::collections::HashSet::new();
        let mut similar = std::collections::HashSet::new();
        for old in book.entries.values().filter(|item| item.conflict != Some(true)) {
            if let Some(key) = receipt::similarKey(old) {
                similar.insert(key);
            }
            seen.insert((old.at, &old.title, old.cents, &old.kind));
            transactions.extend(category::transactionKey(old));
            transactions.extend(old.transfer_peer.as_ref().map(transfers::peerKey));
        }
        for item in &result.items {
            let duplicate =
                category::transactionKey(item).is_some_and(|key| !transactions.insert(key));
            let possible = receipt::similarKey(item).is_some_and(|key| !similar.insert(key));
            if !seen.insert((item.at, &item.title, item.cents, &item.kind)) || duplicate || possible {
                result.conflicts.push(item.title.clone());
            }
        }
    }
    Ok(result)
}
