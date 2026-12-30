//! 本机个人记录。页面、系统入口和经审查的分类工具共用同一事务。
#![allow(non_snake_case, non_upper_case_globals)]
pub(crate) mod assets;
mod calendar;
mod capture;
mod collect;
mod daily;
mod exchange;
mod query;
mod review;
pub(crate) mod sync;

use crate::turn::TurnError;
use axum::http::StatusCode;
use coda_contracts::{LifeCommand, LifeEntry, LifeResult};
use coda_core::storage::{LockKind, ScopedFiles, StorageError, WriteGuard, WriteMode, WriteQueue};
use coda_kernel::embedded::CancellationToken;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const fileName: &str = "life.json";
pub(crate) static remindersChanged: tokio::sync::Notify = tokio::sync::Notify::const_new();
// ACT: 个人记录采用 32 MiB 原子快照，附件独立保存。超出时先导出，扩容可迁至分表存储。
const maxBytes: usize = 32 * 1024 * 1024;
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

pub(crate) fn agendaCopy(data: &Path, item: &LifeEntry) -> Result<LifeEntry> {
    let (_guard, _, book) = open(data, true)?;
    let original = book
        .entries
        .get(item.id.as_deref().unwrap_or_default())
        .filter(|row| {
            row.revision == item.revision
                && Access::Agenda.allows(&row.kind)
                && row.conflict != Some(true)
                && row.done != Some(true)
        })
        .ok_or_else(|| TurnError::busy("请刷新后选择待办提醒或日程"))?;
    Ok(original.clone())
}

pub(crate) fn validateDrop(upload: &coda_contracts::LifeUpload) -> Result<()> {
    assets::Attachment::decode(upload).map(|_| ())
}

pub(crate) fn clearLocal(data: &Path) -> Result<()> {
    let scope = newId();
    let scoped = ScopedFiles::openUnleasedScoped(data, &scope).map_err(storageError)?;
    let key = scoped.rootKey().joinParts(&[fileName]);
    let _guard = WriteQueue::global()
        .acquireLocal(&[key], LockKind::Write, false, Some(&scope), None)
        .map_err(storageError)?;
    match scoped.remove(fileName, false) {
        Ok(()) => (),
        Err(error) if error.code() == "ENOENT" => (),
        Err(error) => return Err(storageError(error)),
    }
    assets::clear(&scoped)
}

fn validate(entry: &mut LifeEntry) -> Result<()> {
    daily::validate(entry)?;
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
        if !matches!(entry.cents, Some(1..=999_999_999_999)) {
            return Err(TurnError::bad("金额需大于零，最多保留两位小数"));
        }
        if entry.kind == "transfer"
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
    if access == Access::Review && !matches!(action, "list" | "report" | "related") {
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
    let reading = matches!(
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
    if !reading && !matches!(action, "save" | "capture" | "delete" | "complete" | "undo") {
        return Err(TurnError::bad("未知生活操作"));
    }
    if let Some(kind) = &command.kind {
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
    let attachment = command
        .upload
        .as_ref()
        .map(assets::Attachment::decode)
        .transpose()?;
    if attachment.is_some() && !matches!(action, "save" | "suggest") {
        return Err(TurnError::bad("请先确认附件"));
    }
    let (_guard, files, mut book) = open(data, reading)?;
    checkCancel(cancel)?;
    if action == "report" {
        return review::report(&book, command, access);
    }
    if matches!(action, "list" | "alerts" | "related") {
        return query::list(&book, &command, access);
    }
    if action == "attachment" {
        return assets::read(&files, &book, &command);
    }
    if action == "suggest" {
        let name = attachment.as_ref().map(|a| a.meta.name.as_str());
        let text = command.text.as_deref().unwrap_or_default();
        let rows = collect::suggestions(text, name)?;
        let mut response = query::result(&book, access, rows);
        if let Some(file) = &attachment {
            response.conflicts = book
                .entries
                .values()
                .filter(|row| {
                    row.asset
                        .as_ref()
                        .is_some_and(|a| a.digest == file.meta.digest)
                })
                .take(10)
                .map(|row| row.title.clone())
                .collect();
        }
        return Ok(response);
    }
    if matches!(action, "export" | "importPreview") {
        if access != Access::Page {
            return Err(TurnError::forbidden("请在生活页面导入导出"));
        }
        return exchange::transfer(&book, &command);
    }
    let request = command.request_id.as_deref().unwrap_or_default();
    if action != "preview" && (request.is_empty() || request.len() > 160) {
        return Err(TurnError::bad("缺少有效的请求标识"));
    }
    let input = if command.origin.as_deref() == Some("shortcut")
        && request.starts_with("shortcut-")
        && action == "save"
        && command.items.len() == 1
        && command.items[0].id.is_none()
    {
        // 同一钱包交易重投时，快捷指令生成的接收时间会发生变化。
        let mut stable = command.clone();
        stable.items[0].at = 0;
        serde_json::to_vec(&stable)
    } else {
        serde_json::to_vec(&command)
    }
    .map_err(|_| serviceError())?;
    let digest = format!("{:x}", Sha256::digest(input));
    if action != "preview"
        && let Some(previous) = book.requests.get(request)
    {
        if previous != &digest {
            return Err(TurnError::busy("请求已处理，请刷新后核对"));
        }
        return Ok(query::result(&book, access, Vec::new()));
    }
    if matches!(action, "capture" | "preview") {
        command.items = capture::parse(
            command.text.as_deref().unwrap_or_default(),
            command.kind.as_deref(),
        )?;
    }
    let mut changed = Vec::new();
    let previousAssets = assets::referenced(&book);
    let mut conflicts = Vec::new();
    if action == "undo" {
        let undo = book
            .undo
            .take()
            .filter(|undo| Some(&undo.id) == command.text.as_ref())
            .ok_or_else(|| TurnError::busy("只能撤销最新一次操作"))?;
        for (id, before) in undo.before {
            let current = book.entries.remove(&id);
            for item in current.iter().chain(before.iter()) {
                access.check(&item.kind)?;
            }
            if let Some(mut item) = before {
                item.revision = Some(newId());
                book.deleted.remove(&id);
                book.entries.insert(id, item.clone());
                changed.push(item);
            } else {
                book.deleted.insert(id, newId());
            }
        }
    } else {
        if command.items.is_empty() || command.items.len() > 1000 {
            return Err(TurnError::bad("请提交 1 至 1000 条记录"));
        }
        let mut before = BTreeMap::new();
        let mut ids = HashSet::new();
        let group = (command.items.len() > 1).then(newId);
        for mut item in command.items {
            access.check(&item.kind)?;
            let id = item.id.clone().unwrap_or_else(newId);
            if !ids.insert(id.clone()) {
                return Err(TurnError::bad("同一批次中有重复记录"));
            }
            let old = book.entries.get(&id);
            if let Some(old) = old {
                access.check(&old.kind)?;
                if old.revision != item.revision {
                    return Err(TurnError::busy("记录已修改，请刷新后核对"));
                }
            } else if item.id.is_some()
                || item.revision.is_some()
                || matches!(action, "delete" | "complete")
            {
                return Err(TurnError::busy("原记录已不存在，请刷新"));
            }
            before.insert(id.clone(), old.cloned());
            if action == "delete" {
                book.entries.remove(&id);
                book.deleted.insert(id, newId());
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
            item.asset = attachment
                .as_ref()
                .map(|file| file.meta.clone())
                .or_else(|| old.and_then(|row| row.asset.clone()));
            item.source = old.and_then(|row| row.source.clone()).or_else(|| {
                Some(
                    match access {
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
            item.group = item.group.or_else(|| group.clone());
            validate(&mut item)?;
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
                    if book.entries.contains_key(&billId) {
                        return Err(TurnError::busy("本期已经记账，请核对账本"));
                    }
                    book.deleted.remove(&billId);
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
                    validate(&mut bill)?;
                    before.insert(billId.clone(), None);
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
                book.entries.insert(id, item.clone());
            }
            changed.push(item);
        }
        if action != "preview" {
            book.undo = Some(Undo {
                id: newId(),
                before,
            });
        }
    }
    if action != "preview" {
        book.stamp = newId();
        book.requests.insert(request.to_owned(), digest);
        save(&files, &book, attachment.as_ref(), previousAssets, cancel)?;
    }
    let mut response = query::result(&book, access, changed);
    response.conflicts = conflicts;
    Ok(response)
}

fn open(data: &Path, reading: bool) -> Result<(WriteGuard, ScopedFiles, Book)> {
    let scope = newId();
    let files = ScopedFiles::openUnleasedScoped(data, &scope).map_err(storageError)?;
    let key = files.rootKey().joinParts(&[fileName]);
    let kind = if reading {
        LockKind::Read
    } else {
        LockKind::Write
    };
    let guard = WriteQueue::global()
        .acquireLocal(&[key], kind, reading, Some(&scope), None)
        .map_err(storageError)?;
    let book = match files.read(fileName, maxBytes) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| serviceError())?,
        Err(error) if error.code() == "ENOENT" => Book::default(),
        Err(error) => return Err(storageError(error)),
    };
    Ok((guard, files, book))
}

fn save(
    files: &ScopedFiles,
    book: &Book,
    attachment: Option<&assets::Attachment>,
    previous: HashSet<String>,
    cancel: Option<&CancellationToken>,
) -> Result<()> {
    let bytes = serde_json::to_vec(book).map_err(|_| serviceError())?;
    if bytes.len() > maxBytes {
        return Err(storageError(StorageError::TooLarge));
    }
    checkCancel(cancel)?;
    if let Some(asset) = attachment {
        asset.save(files)?;
    }
    let commit = checkCancel(cancel).and_then(|()| {
        files
            .write(fileName, &bytes, WriteMode::Atomic, None)
            .map_err(storageError)
    });
    if let Err(error) = commit {
        if let Some(asset) = attachment
            && !previous.contains(&asset.meta.digest)
        {
            assets::remove(files, &asset.meta.digest);
        }
        return Err(error);
    }
    assets::discardUnused(files, book, previous);
    remindersChanged.notify_one();
    Ok(())
}
