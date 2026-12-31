//! 本机个人记录。页面、系统入口和经审查的分类工具共用同一事务。
#![allow(non_snake_case, non_upper_case_globals)]
mod apple;
pub(crate) mod assets;
mod calendar;
mod capture;
mod category;
pub(crate) mod cloud;
mod cloudData;
mod collect;
mod daily;
mod database;
mod exchange;
pub(crate) mod frame;
mod query;
mod receipt;
mod review;
mod spoken;
pub(crate) mod sync;
mod transfers;
mod wallet;

use crate::turn::TurnError;
use axum::http::StatusCode;
use coda_contracts::{LifeCommand, LifeEntry, LifeResult};
use coda_core::storage::{ScopedFiles, StorageError, WriteMode};
use coda_kernel::embedded::CancellationToken;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(crate) static remindersChanged: tokio::sync::Notify = tokio::sync::Notify::const_new();
type Result<T> = std::result::Result<T, TurnError>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    Page,
    Ledger,
    Notes,
    Agenda,
    Inbox,
    Plans,
    Errands,
    Places,
    Belongings,
    Collection,
    Review,
}

impl Access {
    pub(crate) fn kinds(self) -> &'static [&'static str] {
        match self {
            Self::Ledger => &["expense", "income", "refund", "transfer", "budget"],
            Self::Notes => &["note"],
            Self::Agenda => &["reminder", "event"],
            Self::Inbox => &["later"],
            Self::Plans => &["subscription", "deadline"],
            Self::Errands => &["shopping", "parcel"],
            Self::Places => &["parking", "place"],
            Self::Belongings => &["belonging"],
            Self::Collection => &["voice", "scan"],
            Self::Page | Self::Review => &[],
        }
    }

    fn allows(self, kind: &str) -> bool {
        matches!(self, Self::Page | Self::Review) || self.kinds().contains(&kind)
    }

    fn check(self, kind: &str) -> Result<()> {
        if ![
            Self::Ledger,
            Self::Notes,
            Self::Agenda,
            Self::Inbox,
            Self::Plans,
            Self::Errands,
            Self::Places,
            Self::Belongings,
            Self::Collection,
        ]
        .iter()
        .any(|group| group.allows(kind))
        {
            return Err(TurnError::bad("未知的生活记录类型"));
        }
        if !self.allows(kind) {
            return Err(TurnError::forbidden("请使用对应分类的生活工具"));
        }
        Ok(())
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Book {
    #[serde(default)]
    peers: BTreeMap<String, sync::Sharing>,
    stamp: String,
    entries: BTreeMap<String, LifeEntry>,
    deleted: BTreeMap<String, String>,
    requests: BTreeMap<String, String>,
    undo: Option<Undo>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Undo {
    id: String,
    before: BTreeMap<String, Option<LifeEntry>>,
}

fn serviceError() -> TurnError {
    TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "生活记录暂时不可用")
}

fn storageError(error: StorageError) -> TurnError {
    match error.code() {
        "EBUSY" | "ESTALE" | "EEXIST" => TurnError::busy("记录正在更新，请刷新后重试"),
        "EFBIG" => TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "生活记录超出本机存储上限"),
        _ => serviceError(),
    }
}

fn newId() -> String {
    Uuid::new_v4().to_string()
}

pub(crate) fn validId(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

pub(crate) fn agendaCopy(data: &Path, item: &LifeEntry) -> Result<LifeEntry> {
    let store = database::open(data, true)?;
    database::get(&store.db, item.id.as_deref().unwrap_or_default())?
        .filter(|row| {
            row.revision == item.revision
                && Access::Agenda.allows(&row.kind)
                && row.conflict != Some(true)
                && row.done != Some(true)
        })
        .ok_or_else(|| TurnError::busy("请刷新后选择待办提醒或日程"))
}

pub(crate) fn validateDrop(upload: &coda_contracts::LifeUpload) -> Result<()> {
    assets::Attachment::decode(upload).map(|_| ())
}

pub(crate) use database::{ClearSummary, clearChecked, clearSummary};

fn checkWalletEntry(db: &rusqlite::Connection, item: &LifeEntry, access: Access) -> Result<()> {
    if access != Access::Page
        && let Some(id) = &item.id
        && database::transferPeerId(db, id)?.is_some()
    {
        transfers::checkPage(access)?;
    }
    // 同步尚未收齐时，转入侧原文仍在库里，只能按合并后的主账调整归属。
    for id in item.id.iter().chain(&item.refund_of) {
        if database::linked(db, id)? {
            return Err(TurnError::busy("流水已关联本人互转，请刷新后核对主账"));
        }
        if database::visible(db, id)?.is_some_and(|row| row.conflict == Some(true)) {
            return Err(TurnError::busy("请先核对冲突账单，再调整钱包归属"));
        }
    }
    // 恢复跟随规则的预览去掉了主账标识。先核对提交的两侧资料和已生效的关联。
    if item.id.is_none()
        && item.revision.is_none()
        && let Some(peer) = &item.transfer_peer
    {
        transfers::validateDetails(item, peer)?;
        if !database::linked(db, &peer.id)? {
            return Err(TurnError::busy("本人互转已变化，请刷新后核对主账"));
        }
    }
    Ok(())
}

fn validate(entry: &mut LifeEntry) -> Result<()> {
    daily::validate(entry)?;
    category::validate(entry)?;
    if entry.id.is_none()
        && entry.revision.is_none()
        && let Some(peer) = &entry.transfer_peer
    {
        // 仅 walletMatch 会传入已由 checkWalletEntry 核对的无标识互转草稿。
        // 还原自动分类前的确认状态。实际合并和同步都强制核对标识和修订。
        entry.pending = None;
        transfers::validateDetails(entry, peer)?;
    } else {
        transfers::validate(entry)?;
    }
    wallet::validateRefund(entry)?;
    receipt::validate(entry)?;
    if entry.kind == "later" {
        if !matches!(
            entry.target.as_deref(),
            Some("desktop" | "harness" | "work")
        ) {
            return Err(TurnError::bad("请选择处理位置"));
        }
    } else if entry.target.is_some() {
        return Err(TurnError::bad("仅稍后处理支持指定桌面入口"));
    }
    if let Some(link) = &entry.link {
        let url = url::Url::parse(link).map_err(|_| TurnError::bad("请检查网页链接"))?;
        if link.len() > 4096
            || !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(TurnError::bad("请提供有效的 HTTP 或 HTTPS 网页链接"));
        }
    }
    entry.title = entry.title.trim().to_owned();
    if entry.title.is_empty()
        || entry
            .source
            .as_deref()
            .is_some_and(|value| value.len() > 80 || value.chars().any(char::is_control))
        || entry.title.chars().count() > 300
        || entry.body.as_ref().is_some_and(|s| s.len() > 64 * 1024)
        || entry.tags.len() > 32
        || entry
            .tags
            .iter()
            .chain(entry.category.iter())
            .chain(entry.account.iter())
            .chain(entry.destination.iter())
            .chain(entry.group.iter())
            .any(|s| s.trim().is_empty() || s.chars().count() > 100 || s.contains('\0'))
    {
        return Err(TurnError::bad("请检查标题、正文、标签和账户长度"));
    }
    if Access::Ledger.allows(&entry.kind) || entry.kind == "subscription" {
        let unknown = entry.cents.is_none()
            && entry.pending == Some(true)
            && matches!(
                entry.kind.as_str(),
                "expense" | "income" | "refund" | "transfer"
            )
            && (entry.image_digest.is_some()
                || entry.source.as_deref() == Some(exchange::importSource));
        if !unknown && !matches!(entry.cents, Some(1..=999_999_999_999)) {
            return Err(TurnError::bad("金额需大于零，最多保留两位小数"));
        }
        if entry.kind == "transfer"
            && entry.pending != Some(true)
            && (entry.account.is_none()
                || entry.destination.is_none()
                || entry.account.as_deref().map(str::trim)
                    == entry.destination.as_deref().map(str::trim))
        {
            return Err(TurnError::bad("转账需要不同的转出和转入账户"));
        }
    } else if entry.cents.is_some() {
        return Err(TurnError::bad("该分类无需金额"));
    }
    calendar::validate(entry)
}

fn checkCancel(cancel: Option<&CancellationToken>) -> Result<()> {
    if cancel.is_some_and(CancellationToken::is_cancelled) {
        return Err(TurnError::ended());
    }
    Ok(())
}

pub(crate) async fn run(
    data: PathBuf,
    command: LifeCommand,
    access: Access,
    cancel: Option<CancellationToken>,
) -> Result<LifeResult> {
    tokio::task::spawn_blocking(move || {
        checkCancel(cancel.as_ref())?;
        transact(&data, command, access, cancel.as_ref())
    })
    .await
    .map_err(|_| serviceError())?
}

fn transact(
    data: &Path,
    mut command: LifeCommand,
    access: Access,
    cancel: Option<&CancellationToken>,
) -> Result<LifeResult> {
    let action = command.action.as_str();
    let walletAction = wallet::reading(&command, access)?;
    let special = category::reading(action).or(walletAction);
    let paired = command
        .items
        .iter()
        .any(|item| item.transfer_peer.is_some());
    if paired || command.transfer_for.is_some() {
        transfers::checkPage(access)?;
        if paired && !matches!(action, "save" | "delete" | "walletMatch" | "walletChoose")
            || command.transfer_for.is_some() && action != "list"
        {
            return Err(TurnError::bad("请单独核对本人互转"));
        }
    }
    let settingsAction = action == "receiptSettings";
    let screenshot = action == "receipt";
    if access != Access::Page
        && (settingsAction
            || screenshot
            || command.receipt.is_some()
            || command.receipt_settings.is_some())
    {
        return Err(TurnError::forbidden("智能记账和设置仅限本机生活页面与系统入口"));
    }
    if command.receipt.is_some() && !screenshot
        || command.receipt_settings.is_some() && !settingsAction
        || settingsAction
            && (command.origin.is_some()
                || !command.items.is_empty()
                || command.upload.is_some()
                || command.text.is_some()
                || command.pending.is_some())
    {
        return Err(TurnError::bad("请单独提交智能记账或设置操作"));
    }
    if access == Access::Review
        && special != Some(true)
        && !matches!(action, "list" | "report" | "related")
    {
        return Err(TurnError::forbidden("回顾工具仅能查阅生活记录"));
    }
    if matches!(action, "report" | "related") && !matches!(access, Access::Page | Access::Review) {
        return Err(TurnError::forbidden("请使用生活回顾查询关联记录"));
    }
    if access == Access::Page && matches!(action, "scan" | "table") {
        return daily::document(command);
    }
    if !command.pages.is_empty() {
        return Err(TurnError::bad("请使用扫描入口"));
    }
    let reading = special == Some(true)
        || settingsAction && command.receipt_settings.is_none()
        || matches!(
            action,
            "list"
                | "preview"
                | "alerts"
                | "export"
                | "importPreview"
                | "suggest"
                | "attachment"
                | "report"
                | "related"
        );
    if !reading
        && special.is_none()
        && !screenshot
        && !settingsAction
        && !matches!(action, "save" | "capture" | "delete" | "complete" | "undo")
    {
        return Err(TurnError::bad("未知生活操作"));
    }
    // 只有列表可以一次查询多个分类，由查询条件逐个核对。
    if action != "list"
        && let Some(kind) = &command.kind
    {
        access.check(kind)?;
    }
    if command.query.as_ref().is_some_and(|s| s.len() > 1024) || command.items.len() > 1000 {
        return Err(TurnError::bad("请缩短查询或分批处理记录"));
    }
    if access != Access::Page
        && (command.upload.is_some()
            || command.origin.is_some()
            || matches!(action, "suggest" | "attachment"))
    {
        return Err(TurnError::forbidden("附件请在生活页面处理"));
    }
    let confirmed = command.confirmed == Some(true)
        && !matches!(action, "clearPreferences" | "forgetPreference");
    let remember = command.remember == Some(true);
    let confirmedRows: HashSet<_> = command.confirmed_rows.iter().copied().collect();
    let importing = command.origin.as_deref() == Some("import");
    let shortcut = command.origin.as_deref() == Some("shortcut") && action == "save";
    if importing
        && (action != "save"
            || command.upload.is_some()
            || command.items.iter().any(|item| {
                item.id.is_some() || item.revision.is_some() || !Access::Ledger.allows(&item.kind)
            }))
    {
        return Err(TurnError::bad("请单独导入账本记录"));
    }
    if shortcut
        && (command.items.len() != 1
            || command.items[0].id.is_some()
            || command.upload.is_some())
        || (shortcut || importing) && (confirmed || remember || !confirmedRows.is_empty())
    {
        return Err(TurnError::bad("快捷指令与导入不能代替逐笔确认"));
    }
    if !confirmedRows.is_empty()
        && (access != Access::Page
            || action != "save"
            || confirmed
            || remember
            || confirmedRows.len() != command.confirmed_rows.len()
            || confirmedRows.iter().any(|&index| {
                usize::try_from(index)
                    .ok()
                    .and_then(|i| command.items.get(i))
                    .is_none_or(|row| {
                        row.pending == Some(true)
                            || !matches!(
                                row.kind.as_str(),
                                "expense" | "income" | "transfer" | "refund"
                            )
                    })
            }))
    {
        return Err(TurnError::bad("请核对本批次中已确认的账单"));
    }
    if (confirmed || remember)
        && (!confirmed
            || !matches!(access, Access::Page | Access::Ledger)
            || action != "save"
            || command.items.len() != 1
            || !matches!(
                command.items[0].kind.as_str(),
                "expense" | "income" | "refund" | "transfer"
            )
            || command.items[0].pending == Some(true)
            || remember
                && (!category::hasSelection(&command.items[0]) || command.items[0].kind == "refund"))
    {
        return Err(TurnError::bad("请逐笔确认账单及记忆选项"));
    }
    let mut attachment = command
        .upload
        .as_ref()
        .map(assets::Attachment::decode)
        .transpose()?;
    if attachment.is_some() && !matches!(action, "save" | "suggest" | "receipt") {
        return Err(TurnError::bad("请先确认附件"));
    }
    let request = command.request_id.as_deref().unwrap_or_default();
    if !reading && (request.trim().is_empty() || request.len() > 160) {
        return Err(TurnError::bad("缺少有效的请求标识"));
    }
    let collection = attachment.is_some() || command.origin.as_deref() == Some("share");
    if action == "save" {
        for item in command.items.iter().filter(|item| item.id.is_none()) {
            if item.image_digest.is_some()
                || item.receipt_page.is_some()
                || item.receipt_issue.is_some()
                || item.asset.is_some()
                || item.source.as_deref() == Some("智能记账")
            {
                return Err(TurnError::bad("请通过智能记账或附件收纳提交原件"));
            }
            if shortcut || importing || item.transaction_id.is_none() {
                continue;
            }
            // 主动收纳保留由原文提取的流水号，普通录入不能自行指定交易键。
            let body = item.body.as_deref().unwrap_or_default();
            if !collection || body.len() > 64 * 1024
                || receipt::fromText(body)?.is_none_or(|bill| {
                    category::transactionKey(&bill) != category::transactionKey(item)
                })
            {
                return Err(TurnError::bad("请从原始凭证、快捷指令或账单导入交易标识"));
            }
        }
    }
    let digest = if reading {
        String::new()
    } else {
        let input = if shortcut && request.starts_with("shortcut-") {
            // 同一钱包交易重投时，快捷指令生成的接收时间会发生变化。
            let mut stable = command.clone();
            stable.items[0].at = 0;
            serde_json::to_vec(&stable)
        } else {
            serde_json::to_vec(&command)
        }
        .map_err(|_| serviceError())?;
        format!("{:x}", Sha256::digest(input))
    };
    // 字框重排、文本解析和大图摘要全部在获取数据库锁之前完成。
    let mut refundTransaction = None;
    if screenshot {
        if let Some((item, original)) = receipt::recognize(&command, attachment.as_ref())? {
            command.items.push(item);
            refundTransaction = original;
        }
    } else if action == "suggest" {
        let name = attachment.as_ref().map(|a| a.meta.name.as_str());
        command.items = collect::suggestions(command.text.as_deref().unwrap_or_default(), name)?;
    }
    checkCancel(cancel)?;
    let mut store = database::open(data, reading)?;
    // 只有明确选择保留的原件才登记回收候选。取得 SQLite 写锁后再复核一次授权。
    checkCancel(cancel)?;
    if screenshot
        && attachment.is_some()
        && (command.items.is_empty() || !receipt::settings(&store.db)?.keep_image)
    {
        attachment = None;
    }
    let (tx, files) = store.begin(reading, attachment.as_ref())?;
    let mut book = database::state(&tx, access, action == "undo")?;
    if let Some(id) = &command.transfer_for {
        let rows = transfers::candidates(&tx, id)?;
        return Ok(query::result(&book, access, rows));
    }
    let settings = (settingsAction || screenshot)
        .then(|| receipt::settings(&tx))
        .transpose()?;
    if settingsAction && reading {
        let mut response = query::result(&book, access, Vec::new());
        response.receipt_settings = settings;
        return Ok(response);
    }
    let runSpecial = || -> Result<LifeResult> {
        let mut response = query::result(&book, access, Vec::new());
        if walletAction.is_some() {
            if matches!(action, "walletMatch" | "walletChoose")
                && let [item] = command.items.as_slice()
            {
                checkWalletEntry(&tx, item, access)?;
            }
            wallet::run(&tx, &command, access, &mut response, cancel)?;
        } else {
            category::handle(&tx, &command, access, &mut response)?;
        }
        Ok(response)
    };
    if special == Some(true) {
        return runSpecial();
    }
    if action == "report" {
        return review::report(&tx, &book, command, access);
    }
    if matches!(action, "list" | "alerts" | "related") {
        return query::list(&tx, &book, &command, access);
    }
    if action == "attachment" {
        let id = command.text.as_deref().unwrap_or_default();
        if let Some(row) = database::referenced(&tx, id)?
            && (row.id.as_deref() == Some(id)
                || row
                    .transfer_peer
                    .as_ref()
                    .is_some_and(|p| p.asset_digest.is_some()))
        {
            book.entries.insert(id.to_owned(), row);
        }
        return assets::read(files, &book, &command);
    }
    if action == "suggest" {
        for row in &mut command.items {
            category::classify(&tx, row, false)?;
        }
        let mut response = query::result(&book, access, command.items);
        if let Some(file) = &attachment {
            let mut stmt = tx
                .prepare("select entry from lifeEntries where assetDigest=?1
                    or (json_extract(entry,'$.imageDigest')=?1 and conflict=0)
                    or (json_extract(entry,'$.transferPeer.imageDigest')=?1 and conflict=0)
                    order by id limit 10")
                .map_err(database::error)?;
            response.conflicts = stmt
                .query_map([&file.meta.digest], |r| {
                    Ok(database::decode(r.get(0)?)?.title)
                })
                .map_err(database::error)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(database::error)?;
        }
        for row in &response.items {
            if let Some(reason) = database::duplicate(&tx, row)? {
                response.conflicts.push(reason.into());
            } else if receipt::similar(&tx, row)? {
                response.conflicts.push(receipt::possibleDuplicate.into());
            }
        }
        return Ok(response);
    }
    if matches!(action, "export" | "importPreview") {
        if access != Access::Page {
            return Err(TurnError::forbidden("请在生活页面导入导出"));
        }
        let sql = if command.format.as_deref() == Some("ics") {
            "select entry from lifeEntries where kind='event' and done=0 and conflict=0"
        } else {
            "select entry from lifeEntries where conflict=0 and kind in ('expense','refund','income','budget','transfer')"
        };
        database::loadRows(&tx, &mut book, sql)?;
        return exchange::transfer(&book, &command);
    }
    if shortcut
        && request.starts_with("shortcut-")
        && let Some(transaction) = &command.items[0].transaction_id
    {
        // 旧快捷指令仅按流水号登记请求，原账没有渠道。补填渠道重投时仍核对旧请求。
        let legacyId = format!("shortcut-{:x}", Sha256::digest(transaction.trim().as_bytes()));
        if let Some(previous) = database::requestDigest(&tx, &legacyId)? {
            let mut legacy = command.clone();
            legacy.request_id = Some(legacyId);
            legacy.items[0].at = 0;
            legacy.items[0].channel = None;
            legacy.items[0].transaction_id = None;
            let bytes = serde_json::to_vec(&legacy).map_err(|_| serviceError())?;
            if previous == format!("{:x}", Sha256::digest(bytes)) {
                let mut response = query::result(&book, access, Vec::new());
                response.undo_id = None;
                return Ok(response);
            }
            if legacy.request_id != command.request_id {
                return Err(TurnError::busy("原快捷指令处理过该流水号，请先核对原账"));
            }
        }
    }
    if action != "preview"
        && let Some(previous) = database::requestDigest(&tx, request)?
    {
        if previous != digest {
            return Err(TurnError::busy("请求已处理，请刷新后核对"));
        }
        let mut response = query::result(&book, access, Vec::new());
        if screenshot || settingsAction || shortcut {
            response.receipt_settings = settings;
            response.undo_id = None;
        }
        return Ok(response);
    }
    if let Some(update) = &command.receipt_settings {
        receipt::updateSettings(&tx, update)?;
        let mut response = query::result(&book, access, Vec::new());
        response.receipt_settings = Some(update.clone());
        response.stamp = newId();
        database::recordRequest(&tx, request, &digest)?;
        database::commit(tx, files, &response.stamp, None, None, cancel)?;
        return Ok(response);
    }
    if screenshot || shortcut {
        let skipped = match command.items.first() {
            Some(item) => database::duplicate(&tx, item)?,
            None => Some("未识别到完成的交易，请核对截图或补全文字"),
        };
        if let Some(reason) = skipped {
            let mut response = query::result(&book, access, Vec::new());
            response.receipt_settings = settings;
            response.conflicts.push(reason.into());
            response.undo_id = None;
            return Ok(response);
        }
    }
    if special == Some(false) {
        let mut result = runSpecial()?;
        if action != "backfillCategory" {
            result.stamp = newId();
            database::recordRequest(&tx, request, &digest)?;
            database::commit(tx, files, &result.stamp, None, None, cancel)?;
            return Ok(result);
        }
        command.items = result.items;
    }
    if matches!(action, "capture" | "preview") {
        let text = command.text.as_deref().unwrap_or_default();
        let now = chrono::Local::now();
        command.items = match command.kind.as_deref() {
            // 「记一笔」的口述整句只记账，收支方向以原话为准。
            Some("expense") if command.origin.as_deref() == Some("voice") => {
                spoken::bills(text, &spoken::accounts(&tx)?, now)?
            }
            // 对话工具传来的原文可能不是本人的话，只在页面入口补认账单。
            None if access == Access::Page => {
                spoken::promote(capture::parse(text, None)?, &spoken::accounts(&tx)?, now)
            }
            kind => capture::parse(text, kind)?,
        };
    }
    let mut changed = Vec::new();
    let mut expenses = HashSet::new();
    let mut conflicts = Vec::new();
    if action == "undo" {
        let undo = book
            .undo
            .take()
            .filter(|undo| Some(&undo.id) == command.text.as_ref())
            .ok_or_else(|| TurnError::busy("只能撤销最新一次操作"))?;
        // 普通批次撤销只传批次号。通知还须在同一写事务中核对本笔和通知签发时的修订。
        if !command.items.is_empty() {
            let stale = || TurnError::busy("账单或撤销批次已变化，请核对原账");
            let [item] = command.items.as_slice() else {
                return Err(stale());
            };
            let id = item.id.as_ref().ok_or_else(stale)?;
            let current = book.entries.get(id).ok_or_else(stale)?;
            if undo.before.len() != 1
                || !undo.before.contains_key(id)
                || current.id.as_ref() != Some(id)
                || item.revision.is_none()
                || item.revision != current.revision
            {
                return Err(stale());
            }
        }
        // 先还原转出账，释放转入侧交易键。两条原账的 UUID 顺序不固定。
        let mut restore: Vec<_> = undo.before.into_iter().collect();
        restore.sort_by_key(|(id, _)| {
            book.entries
                .get(id)
                .is_none_or(|row| row.transfer_peer.is_none())
        });
        for (id, before) in restore {
            let current = book.entries.remove(&id);
            for item in current.iter().chain(before.iter()) {
                access.check(&item.kind)?;
                if item.kind == "expense" {
                    expenses.insert(id.clone());
                }
            }
            if let Some(mut item) = before {
                item.revision = Some(newId());
                wallet::restore(&tx, &undo.id, &id)?;
                cloudData::restore(&tx, &undo.id, &id)?;
                cloudData::revise(&tx, &mut item)?;
                database::restore(&tx, &item)?;
                category::feedback(&tx, current.as_ref(), Some(&item), category::Feedback::Undo)?;
                item = database::visible(&tx, &id)?.ok_or_else(serviceError)?;
                book.entries.insert(id, item.clone());
                changed.push(item);
            } else {
                database::remove(&tx, &id, &newId())?;
                category::feedback(&tx, current.as_ref(), None, category::Feedback::Undo)?;
            }
        }
    } else {
        if command.items.is_empty() || command.items.len() > 1000 {
            return Err(TurnError::bad("请提交 1 至 1000 条记录"));
        }
        if access == Access::Page && command.items.iter().any(|row| row.kind == "event") {
            database::loadRows(
                &tx,
                &mut book,
                "select entry from lifeEntries where kind='event' and done=0",
            )?;
        }
        let mut before = BTreeMap::new();
        let undoId = newId();
        if paired && action == "save" {
            let (outgoing, incoming) = transfers::merge(&tx, &command, access)?;
            let id = incoming.id.clone().ok_or_else(serviceError)?;
            wallet::snapshot(&tx, &undoId, &id)?;
            cloudData::snapshot(&tx, &undoId, &id)?;
            database::remove(&tx, &id, &newId())?;
            category::feedback(&tx, Some(&incoming), None, category::Feedback::Update)?;
            before.insert(id, Some(incoming));
            command.items = vec![outgoing];
        }
        let mut ids = HashSet::new();
        let group = (command.items.len() > 1).then(newId);
        for (index, mut item) in command.items.into_iter().enumerate() {
            let confirmed = confirmed || confirmedRows.contains(&(index as i64));
            access.check(&item.kind)?;
            let id = item.id.clone().unwrap_or_else(|| category::entryId(&item));
            if item.id.is_none() && item.transaction_id.is_some() && database::linked(&tx, &id)? {
                return Err(TurnError::busy("该笔转入流水已随本人互转记账，请核对原账"));
            }
            if !ids.insert(id.clone()) {
                return Err(TurnError::bad("同一批次中有重复记录"));
            }
            let original = database::get(&tx, &id)?;
            let old = original.as_ref();
            if let Some(old) = old {
                access.check(&old.kind)?;
                if item.id.is_none() {
                    return Err(TurnError::busy("相同渠道和交易号的记录已存在，请核对原账"));
                }
                if old.revision != item.revision {
                    return Err(TurnError::busy("记录已修改，请刷新后核对"));
                }
                if old.kind == "expense" {
                    expenses.insert(id.clone());
                }
            } else if item.id.is_some()
                || item.revision.is_some()
                || matches!(action, "delete" | "complete")
            {
                return Err(TurnError::busy("原记录已不存在，请刷新"));
            }
            // 同渠道重投可重建已合并的转入标识，只有同步允许两侧短暂重叠。
            if old.is_some_and(|row| row.transfer_peer.is_some()) || database::linked(&tx, &id)? {
                transfers::checkPage(access)?;
                if action != "delete" {
                    return Err(TurnError::busy(
                        "已关联的流水请先核对主账，撤销合并后再修改",
                    ));
                }
            }
            before.insert(id.clone(), old.cloned());
            if action != "preview" && old.is_some_and(wallet::isRoot) {
                wallet::snapshot(&tx, &undoId, &id)?;
            }
            if action != "preview" && old.is_some_and(|row| Access::Ledger.allows(&row.kind)) {
                cloudData::snapshot(&tx, &undoId, &id)?;
            }
            if action == "delete" {
                book.entries.remove(&id);
                database::remove(&tx, &id, &newId())?;
                category::feedback(&tx, old, None, category::Feedback::Update)?;
                continue;
            }
            if action == "complete" && access != Access::Page {
                item = old.cloned().ok_or_else(serviceError)?;
            }
            item.conflict = if action == "save" && access == Access::Page {
                None
            } else {
                old.and_then(|entry| entry.conflict)
            };
            // 快捷录入的首次跨月推进已由宿主计算，外部提交的锚点一律从旧记录恢复。
            if !matches!(action, "capture" | "preview") {
                item.anchor = old
                    .filter(|row| row.at == item.at && row.cycle == item.cycle)
                    .and_then(|row| row.anchor);
            }
            if let Some(original) = old {
                receipt::preserve(&mut item, original, attachment.is_some())?;
                // 仅本人可给普通待确认流水补填缺失的交易号和渠道。
                let supplement = access == Access::Page
                    && action == "save"
                    && original.pending == Some(true)
                    && original.conflict != Some(true)
                    && (original.transaction_id.is_none()
                        || original.channel.is_none() && original.transaction_id == item.transaction_id)
                    && item.channel.is_some();
                if !supplement && category::transactionKey(original) != category::transactionKey(&item) {
                    return Err(TurnError::bad("已有流水标识与渠道需沿用原账，请核对交易"));
                }
            }
            // 合并后的原件由宿主从两侧原账选取，其他保存只认本次上传或原件。
            if item.transfer_peer.is_none() {
                item.asset = attachment
                    .as_ref()
                    .map(|file| file.meta.clone())
                    .or_else(|| old.and_then(|row| row.asset.clone()));
            }
            item.source = old.and_then(|row| row.source.clone()).or_else(|| {
                Some(
                    match access {
                        Access::Page if screenshot => "智能记账",
                        Access::Page if importing => item.source.as_deref().unwrap_or(exchange::importSource),
                        Access::Page if command.origin.as_deref() == Some("share") => "系统分享",
                        Access::Page if command.origin.as_deref() == Some("shortcut") => "快捷指令",
                        Access::Page if command.origin.as_deref() == Some("voice") => "语音",
                        Access::Page if attachment.is_some() => "附件收纳",
                        Access::Page if matches!(action, "capture" | "preview") => "快捷录入",
                        Access::Page => "生活",
                        _ => "对话工具",
                    }
                    .into(),
                )
            });
            if action != "backfillCategory" {
                item.group = item.group.or_else(|| group.clone());
            }
            if old.is_some_and(|old| old.pending == Some(true))
                && item.pending != Some(true)
                && !confirmed
            {
                return Err(TurnError::bad("请先确认本笔金额、方向和用途"));
            }
            let selected = category::hasSelection(&item);
            if screenshot {
                let policy = settings.as_ref().ok_or_else(serviceError)?;
                if attachment.is_some() && !policy.keep_image {
                    return Err(TurnError::busy("截图保留设置已变更，请重新提交"));
                }
                receipt::decide(
                    &tx,
                    &mut item,
                    refundTransaction.as_deref(),
                    policy,
                    &mut conflicts,
                )?;
            } else if !matches!(action, "backfillCategory" | "complete") {
                if !importing
                    && item.category.is_some()
                    && !selected
                    && item.category.as_deref() != Some("待分类")
                    && matches!(
                        item.kind.as_str(),
                        "expense" | "income" | "refund" | "transfer"
                    )
                    && old.is_none_or(|row| row.category != item.category || row.kind != item.kind)
                {
                    return Err(TurnError::bad("请选择与收支方向一致的固定一级分类"));
                }
                if !old.is_some_and(|old| category::sameBill(old, &item)) {
                    category::classify(&tx, &mut item, confirmed)?;
                }
            }
            validate(&mut item)?;
            if shortcut && !confirmed && receipt::similar(&tx, &item)? {
                item.pending = Some(true);
                conflicts.push(receipt::possibleDuplicate.into());
            }
            if action == "complete" {
                if item.kind == "subscription" && access == Access::Page {
                    if item.conflict == Some(true) {
                        return Err(TurnError::bad("请先确认冲突副本"));
                    }
                    // 同一订阅同一期在不同设备离线记账时，合并器必须能识别为同一笔。
                    let due = item.at;
                    let key = Sha256::digest(format!("subscription:{id}:{due}").as_bytes());
                    let mut identity = [0; 16];
                    identity.copy_from_slice(&key[..16]);
                    let billId = Uuid::from_bytes(identity).to_string();
                    if !ids.insert(billId.clone()) || database::get(&tx, &billId)?.is_some() {
                        return Err(TurnError::busy("本期已经记账，请核对账本"));
                    }
                    let mut bill = capture::base(
                        "expense",
                        &item.title,
                        chrono::Local::now().timestamp_millis(),
                    )?;
                    bill.cents = item.cents;
                    bill.category = Some("订阅".into());
                    bill.account = item.account.clone();
                    bill.group = Some(item.group.get_or_insert_with(newId).clone());
                    bill.source = Some("订阅续费".into());
                    bill.id = Some(billId.clone());
                    bill.revision = Some(newId());
                    category::classify(&tx, &mut bill, true)?;
                    validate(&mut bill)?;
                    before.insert(billId.clone(), None);
                    database::put(&tx, &bill)?;
                    book.entries.insert(billId, bill.clone());
                    changed.push(bill);
                }
                calendar::complete(&mut item)?;
                calendar::validate(&item)?;
            }
            if access == Access::Page && item.kind == "event" && item.done != Some(true) {
                conflicts.extend(calendar::conflicts(&book, &item));
            }
            if action != "preview" {
                item.id = Some(id.clone());
                item.revision = Some(newId());
                if matches!(action, "save" | "capture") {
                    cloudData::rememberEdit(&tx, &item, old, collection)?;
                }
                cloudData::revise(&tx, &mut item)?;
                wallet::choose(&tx, &item, &command.wallet_choices)?;
                if item.transfer_peer.is_some() {
                    // 两侧均已从生效原账核对。移除转入账后，原来遮蔽的异机截图可能暂时生效。
                    database::restore(&tx, &item)?;
                } else {
                    database::put(&tx, &item)?;
                }
                let feedback = if remember {
                    category::Feedback::Remember
                } else if confirmed && selected {
                    category::Feedback::Confirm
                } else {
                    category::Feedback::Update
                };
                category::feedback(&tx, old, Some(&item), feedback)?;
                book.entries.insert(id, item.clone());
            }
            changed.push(item);
        }
        if action != "preview" {
            book.undo = Some(Undo { id: undoId, before });
        }
    }
    if action != "preview" {
        wallet::validateRefunds(&tx, expenses, &changed)?;
        for item in &mut changed {
            wallet::resolveRefund(&tx, item)?;
        }
        book.stamp = newId();
        database::replaceUndo(&tx, book.undo.as_ref())?;
        database::recordRequest(&tx, request, &digest)?;
        database::commit(tx, files, &book.stamp, attachment.as_ref(), None, cancel)?;
    }
    let mut response = query::result(&book, access, changed);
    response.conflicts = conflicts;
    response.receipt_settings = settings;
    Ok(response)
}
