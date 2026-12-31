//! 同步用的业务投影，iCloud 与设备直连共用。权限、版本基线和提交边界由 cloud 持有，所有访问共用调用者的事务。
mod attachment;
mod configuration;
mod index;
mod ledger;
mod outline;

use super::{
    LifeEntry, Result, TurnError, assets, category, cloud::Item, database, database::error, newId,
    serviceError, storageError, transfers, validate, wallet,
};
use coda_contracts::LifeCloudSettings;
use coda_core::storage::ScopedFiles;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(super) use attachment::{
    BillSource, billSource, receiveSource, rememberEdit, restore, revise, snapshot,
};
pub(super) use index::{clear, clearPreferences, initialize, refresh};
pub(super) use outline::outline;

pub(super) const jsonLimit: usize = 512 * 1024;
pub(super) const fileLimit: usize = 16 * 1024 * 1024;

// 首个半字节区分同一授权下的业务对象，余下 252 位绑定类型和稳定本机键。
// 顺序使规则先于历史、原账先于单笔选择、引用先于原件。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Kind {
    Preference = 0,
    Account = 1,
    Category = 2,
    Wallet = 3,
    History = 4,
    Entry = 5,
    Choice = 6,
    Reference = 7,
    File = 8,
    Alias = 9,
}

const kinds: [Kind; 10] = [
    Kind::Preference,
    Kind::Account,
    Kind::Category,
    Kind::Wallet,
    Kind::History,
    Kind::Entry,
    Kind::Choice,
    Kind::Reference,
    Kind::File,
    Kind::Alias,
];

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Preference => "preference",
            Self::Account => "account",
            Self::Category => "category",
            Self::Wallet => "wallet",
            Self::History => "history",
            Self::Entry => "entry",
            Self::Choice => "choice",
            Self::Reference => "reference",
            Self::File => "file",
            Self::Alias => "alias",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::Preference | Self::Alias => "preferences",
            Self::Account | Self::Category | Self::Wallet | Self::History => "wallets",
            Self::Entry | Self::Choice => "entries",
            Self::Reference | Self::File => "attachments",
        }
    }

    fn id(self, key: &str) -> String {
        let mut digest = Sha256::new();
        digest.update(self.name());
        digest.update([0]);
        digest.update(key);
        let hash = format!("{:x}", digest.finalize());
        format!("{}{}", self as u8, &hash[1..])
    }

    fn fromId(id: &str) -> Option<Self> {
        let tag = id.as_bytes().first()?.checked_sub(b'0')?;
        kinds.get(usize::from(tag)).copied()
    }

    fn fromName(name: &str) -> Result<Self> {
        kinds
            .into_iter()
            .find(|kind| kind.name() == name)
            .ok_or_else(serviceError)
    }
}

fn invalid() -> TurnError {
    TurnError::bad("生活同步内容、标识或修订无效")
}

fn stale() -> TurnError {
    TurnError::busy("本机生活数据已变化，请重新同步")
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn uuid(value: &str) -> bool {
    Uuid::try_parse(value).is_ok_and(|id| id.to_string() == value)
}

fn required(value: &Option<String>) -> Result<&str> {
    value.as_deref().filter(|id| uuid(id)).ok_or_else(invalid)
}

fn text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    // 大小在云端读写边界检查。本机录入、撤销与迁移不依赖渠道的传输上限。
    serde_json::to_vec(value).map_err(|_| serviceError())
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|_| invalid())
}

pub(super) fn isFile(id: &str) -> bool {
    Kind::fromId(id) == Some(Kind::File)
}

fn authorized(settings: &LifeCloudSettings, scope: &str) -> bool {
    super::cloud::enabled(settings).any(|active| active == scope)
}

/// 合并器在读取远端正文前也按此条件过滤索引。
pub(super) fn accepts(settings: &LifeCloudSettings, scope: &str, id: &str) -> bool {
    authorized(settings, scope)
        && hex(id)
        && Kind::fromId(id).is_some_and(|kind| {
            kind.scope() == scope
                && (kind != Kind::Choice || settings.wallets)
                && (kind != Kind::Entry || !direct(settings))
        })
}

/// 直连的账单、备忘与原件由记录交换传送，这里只收发单笔归属。
fn direct(settings: &LifeCloudSettings) -> bool {
    settings.provider == super::cloud::direct::provider
}

fn check(db: &Connection, settings: &LifeCloudSettings, scope: &str) -> Result<()> {
    if db.is_autocommit() {
        return Err(serviceError());
    }
    if !authorized(settings, scope) {
        return Err(TurnError::forbidden("该类生活数据尚未授权同步"));
    }
    let dirty: bool = db
        .query_row("SELECT EXISTS(SELECT 1 FROM lifeCloudDirty)", [], |r| r.get(0))
        .map_err(error)?;
    if dirty {
        return Err(stale());
    }
    Ok(())
}

impl Item {
    pub(super) fn validate(&self, scope: &str) -> Result<()> {
        let limit = if isFile(&self.id) { fileLimit } else { jsonLimit };
        if !hex(&self.id)
            || Kind::fromId(&self.id).is_none_or(|kind| kind.scope() != scope)
            || !(hex(&self.revision) || uuid(&self.revision))
            || !(0..=limit as i64).contains(&self.size)
            || self.deleted != (self.size == 0)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

fn checkedKind(settings: &LifeCloudSettings, scope: &str, item: &Item) -> Result<Kind> {
    item.validate(scope)?;
    if !accepts(settings, scope, &item.id) {
        return Err(TurnError::forbidden("该类生活数据尚未授权同步"));
    }
    Kind::fromId(&item.id).ok_or_else(invalid)
}

pub(super) fn list(
    db: &Connection,
    files: &ScopedFiles,
    settings: &LifeCloudSettings,
    scope: &str,
    preview: bool,
) -> Result<BTreeMap<String, Item>> {
    check(db, settings, scope)?;
    index::list(db, files, settings, scope, preview)
}

pub(super) struct FileSource {
    pub digest: Option<String>,
    pub reference: Item,
}

/// 没有已确认关联的原件禁止独立收发。关联删除后仍需借原键同步原件墓碑。
pub(super) fn fileSources(db: &Connection, owner: &str) -> Result<BTreeMap<String, FileSource>> {
    let mut stmt = db
        .prepare(
            "SELECT f.id,f.hash,r.id,v.remoteRevision,r.size FROM lifeCloudObjects f
             JOIN lifeCloudObjects r ON r.kind='reference' AND r.localKey=f.localKey
             JOIN lifeCloudVersions v ON v.owner=? AND v.scope='attachments'
                AND v.id=r.id AND v.localRevision=r.revision
             WHERE f.kind='file'",
        )
        .map_err(error)?;
    stmt.query_map([owner], |row| {
        let size = row.get(4)?;
        let reference = Item {
            id: row.get(2)?,
            revision: row.get(3)?,
            size,
            deleted: size == 0,
            details: Vec::new(),
        };
        Ok((row.get(0)?, FileSource { digest: row.get(1)?, reference }))
    })
        .map_err(error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(error)
}

fn checkDeletion(db: &Connection, scope: &str, item: &Item) -> Result<()> {
    let matches: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM lifeCloudObjects WHERE id=? AND scope=?
             AND revision=? AND size=0 AND hash IS NULL)",
            params![item.id, scope, item.revision],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !matches {
        return Err(stale());
    }
    Ok(())
}

pub(super) fn read(
    db: &Connection,
    files: &ScopedFiles,
    settings: &LifeCloudSettings,
    scope: &str,
    item: &Item,
) -> Result<Option<Vec<u8>>> {
    check(db, settings, scope)?;
    let kind = checkedKind(settings, scope, item)?;
    if item.deleted {
        checkDeletion(db, scope, item)?;
        return Ok(None);
    }
    let (key, hash) = index::lookup(db, item)?.ok_or_else(stale)?;
    if configuration::objectId(db, kind, &key)? != item.id
        || hex(&item.revision) && item.revision != hash
    {
        return Err(stale());
    }
    let bytes = if kind == Kind::File {
        if !attachment::owns(db, &key, &hash)? {
            return Err(stale());
        }
        attachment::read(files, &hash)?
    } else {
        let bytes = project(db, kind, &key)?.ok_or_else(stale)?;
        if digest(&bytes) != hash {
            return Err(stale());
        }
        bytes
    };
    if bytes.len() != item.size as usize {
        return Err(stale());
    }
    Ok(Some(bytes))
}

fn project(db: &Connection, kind: Kind, key: &str) -> Result<Option<Vec<u8>>> {
    match kind {
        Kind::Entry => ledger::entry(db, key),
        Kind::Choice => ledger::choice(db, key),
        Kind::Reference => attachment::reference(db, key)?
            .as_ref()
            .map(encode)
            .transpose(),
        Kind::File => Err(serviceError()),
        _ => configuration::project(db, kind, key),
    }
}

fn remove(db: &Connection, kind: Kind, key: &str, revision: &str) -> Result<()> {
    match kind {
        Kind::Entry => ledger::remove(db, key, revision),
        Kind::Choice => ledger::removeChoice(db, key),
        Kind::Reference | Kind::File => attachment::remove(db, key, kind),
        _ => configuration::remove(db, kind, key),
    }
}

/// 这项依赖的内容还没对齐时先不接收，等对齐后再取。
pub(super) fn ready(
    db: &Connection,
    settings: &LifeCloudSettings,
    item: &Item,
    content: Option<&[u8]>,
) -> Result<bool> {
    let Some((kind, bytes)) = Kind::fromId(&item.id).zip(content) else {
        return Ok(true);
    };
    match kind {
        Kind::History => configuration::attached(db, bytes),
        Kind::Preference | Kind::Alias if direct(settings) => {
            configuration::settled(db, kind, bytes)
        }
        _ => Ok(true),
    }
}

/// 直连时两端都改过的一项，能不经本人选择就合上的情况。
pub(super) enum Blend {
    /// 只差所引用分类的名称，等分类自己对齐。
    Later,
    Merged(Item, Vec<u8>),
}

pub(super) fn blend(
    id: &str,
    local: Option<&[u8]>,
    remote: Option<&[u8]>,
) -> Result<Option<Blend>> {
    let Some((local, remote)) = local.zip(remote) else {
        return Ok(None);
    };
    Ok(match Kind::fromId(id) {
        Some(Kind::Preference) if configuration::alike(local, remote)? => Some(Blend::Later),
        Some(Kind::Alias) => {
            let bytes = configuration::unite(local, remote)?;
            let item = Item {
                id: id.to_owned(),
                revision: digest(&bytes),
                deleted: false,
                size: bytes.len() as i64,
                details: Vec::new(),
            };
            Some(Blend::Merged(item, bytes))
        }
        _ => None,
    })
}

pub(super) fn isWallet(id: &str) -> bool {
    Kind::fromId(id) == Some(Kind::Wallet)
}

/// 历史规则和单笔归属随子钱包一起消失。返回它们各自的子钱包，两者都是协议标识。
pub(super) fn dependents(db: &Connection, scope: &str) -> Result<BTreeMap<String, String>> {
    db.prepare(
        "SELECT id,CASE kind WHEN 'history' THEN substr(localKey,1,36) ELSE substr(localKey,38) END
         FROM lifeCloudObjects WHERE scope=? AND kind IN ('history','choice') AND localKey IS NOT NULL",
    )
    .map_err(error)?
    .query_map([scope], |row| {
        Ok((row.get(0)?, Kind::Wallet.id(&row.get::<_, String>(1)?)))
    })
    .map_err(error)?
    .collect::<rusqlite::Result<_>>()
    .map_err(error)
}

/// 删掉的账单又从另一端恢复时调用，返回是否有单笔归属要由另一端补回。
pub(super) fn revive(db: &Connection, entryId: &str) -> Result<bool> {
    index::revive(db, Kind::Entry, entryId)
}

/// 返回除本项外是否还引出了其他配置变化。
pub(super) fn apply(
    db: &Connection,
    files: &ScopedFiles,
    settings: &LifeCloudSettings,
    scope: &str,
    item: &Item,
    content: Option<&[u8]>,
) -> Result<bool> {
    check(db, settings, scope)?;
    let kind = checkedKind(settings, scope, item)?;
    if item.deleted != content.is_none() || content.is_some_and(|b| b.len() != item.size as usize) {
        return Err(invalid());
    }
    let hash = content.map(digest);
    if let Some(hash) = &hash
        && hex(&item.revision)
        && item.revision != *hash
    {
        return Err(invalid());
    }
    if index::replay(db, files, item, hash.as_deref())? {
        return Ok(false);
    }
    let previous = index::activeKey(db, &item.id)?;
    match content {
        None => {
            // 无正文的墓碑只能命中本机曾登记的同类对象。未知墓碑仍保留版本。
            if let Some(key) = previous.clone() {
                if configuration::objectId(db, kind, &key)? != item.id {
                    return Err(stale());
                }
                remove(db, kind, &key, &item.revision)?;
            }
        }
        Some(bytes) => match kind {
            Kind::Entry => ledger::apply(db, item, bytes)?,
            Kind::Choice => ledger::applyChoice(db, item, bytes)?,
            Kind::Reference => attachment::applyReference(db, files, item, bytes)?,
            Kind::File => attachment::applyFile(db, files, item, bytes)?,
            _ => configuration::apply(db, kind, item, bytes)?,
        },
    }
    let mut changed = refresh(db)?;
    index::accepted(db, kind, item, hash.as_deref())?;
    let active = index::activeKey(db, &item.id)?;
    let revived = match &active {
        Some(key) if previous.is_none() => index::revive(db, kind, key)?,
        _ => false,
    };
    for key in previous.into_iter().chain(active) {
        changed.remove(&(kind, key));
    }
    Ok(revived || !changed.is_empty())
}

/// 对端按当前修订条件写入前核对。墓碑也返回，未登记过的标识返回空。
pub(super) fn current(db: &Connection, id: &str) -> Result<Option<Item>> {
    db.query_row(
        "SELECT revision,size,hash IS NULL FROM lifeCloudObjects WHERE id=?",
        [id],
        |row| {
            Ok(Item {
                id: id.to_owned(),
                revision: row.get(0)?,
                size: row.get(1)?,
                deleted: row.get(2)?,
                details: Vec::new(),
            })
        },
    )
    .optional()
    .map_err(error)
}

/// 按对端给出的冲突清单调整本归属暂停的规则，返回是否有变化。清单为空即全部恢复。
pub(super) fn hold(db: &Connection, owner: &str, ids: &[String]) -> Result<bool> {
    let mut wanted = BTreeMap::new();
    for id in ids {
        let Some(kind @ (Kind::Wallet | Kind::Preference | Kind::Alias)) = Kind::fromId(id) else {
            continue;
        };
        if let Some(key) = index::activeKey(db, id)? {
            wanted.insert((kind.name().to_owned(), key), kind);
        }
    }
    let held = db
        .prepare("SELECT kind,localKey FROM lifeCloudPaused WHERE owner=?")
        .map_err(error)?
        .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(error)?
        .collect::<rusqlite::Result<Vec<(String, String)>>>()
        .map_err(error)?;
    let mut changed = false;
    for entry in held {
        if wanted.remove(&entry).is_none() {
            configuration::conflict(db, owner, Kind::fromName(&entry.0)?, &entry.1, false)?;
            changed = true;
        }
    }
    for ((_, key), kind) in wanted {
        configuration::conflict(db, owner, kind, &key, true)?;
        changed = true;
    }
    Ok(changed)
}

/// 规则按归属暂停。同一条规则在另一个渠道仍有冲突时，解除本归属不会恢复它。
pub(super) fn conflict(
    db: &Connection,
    owner: &str,
    scope: &str,
    id: &str,
    paused: bool,
) -> Result<()> {
    if db.is_autocommit() {
        return Err(serviceError());
    }
    let Some(kind @ (Kind::Wallet | Kind::Preference | Kind::Alias)) = Kind::fromId(id) else {
        return Ok(());
    };
    if kind.scope() != scope || !hex(id) {
        return Err(invalid());
    }
    let key: Option<String> = db
        .query_row(
            "SELECT localKey FROM lifeCloudObjects WHERE id=? AND localKey IS NOT NULL",
            [id],
            |row| row.get(0),
        )
        .optional()
        .map_err(error)?;
    if let Some(key) = key {
        configuration::conflict(db, owner, kind, &key, paused)?;
    }
    Ok(())
}
