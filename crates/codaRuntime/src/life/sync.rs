//! 只有两端分别允许的已绑定设备可交换记录。使用原有签名通道和分片暂存区。
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{LifePeer, LifeUpload};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

// 修改同步授权与签发、撤销设备共用这个互斥区。每次传输仍逐次检查本机授权。
pub(crate) static changes: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// 旧手机只能显示原有同步状态。电脑在本机设备列表提示本人，按已授权的账号和设备隔离。
static upgradePeers: parking_lot::Mutex<BTreeSet<String>> =
    parking_lot::Mutex::new(BTreeSet::new());
const upgradeRevision: &str = "upgrade";

fn permit(peer: &str) -> String {
    format!("lifePermit{peer}")
}

pub(crate) fn allowed(data: &Path, peer: &str) -> bool {
    crate::continuity::storage(data)
        .is_ok_and(|files| files.read(&permit(peer), 1).is_ok_and(|bytes| bytes == [1]))
}

#[derive(Serialize, Deserialize, Default)]
pub(super) struct Sharing {
    pub(super) confirmed: BTreeMap<String, String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Head {
    pub missing: bool,
    pub revision: String,
    pub deleted: bool,
    pub confirmed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained: Option<String>,
}

impl Head {
    // 旧协调端遇到缺项会反向上传。保留标识并声明整包不可用，非 UUID 修订使同名记录
    // 也无法通过读写、冲突分叉或确认校验。该标记只在旧索引中传递。
    fn deferred() -> Self {
        Self {
            missing: true,
            revision: upgradeRevision.to_owned(),
            deleted: false,
            confirmed: None,
            ledger: None,
            retained: None,
        }
    }

    pub(crate) fn needsUpgrade(&self) -> bool {
        self.missing && self.revision == upgradeRevision
    }

    pub(crate) fn completes(&self, other: &Self) -> bool {
        if self.deleted || other.deleted || self.retained.is_some() {
            return false;
        }
        if self.ledger.as_ref() == Some(&other.revision) {
            return true;
        }
        let Some(previous) = &other.retained else {
            return false;
        };
        other.ledger.as_ref() == Some(self.ledger.as_ref().unwrap_or(&self.revision))
            && (self.confirmed.as_ref() == Some(previous) || other.confirmed.as_ref() == Some(previous))
    }
}

pub(crate) type Index = BTreeMap<String, Head>;

/// 第六版索引另附配置类数据的同步范围。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    /// 与索引同一时刻的变更序号。
    pub stamp: i64,
    pub records: Index,
    pub offer: cloud::direct::Offer,
}

/// 第六版的记录不夹带原件，原件按内容摘要另行分块传送。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub entry: LifeEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<cloudData::BillSource>,
}

/// 接收端已有的原件，或上次中断前收到的位置。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Progress {
    pub ready: bool,
    pub offset: u64,
}

/// 一轮完整核对的结果，两端据此给出同样的提示。
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Round {
    /// 仍缺原件的记录数。
    pub missing: i64,
    /// 双方都还在同步固定偏好。
    pub preferences: bool,
}

pub(crate) const block: usize = 512 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Request {
    /// 只问进度。两端都没有新变化时到此为止，不传索引。
    Probe,
    /// 登记两端的序号和同步时间。只核对过进度、没有取索引时不带 `round`。
    Finish {
        stamp: i64,
        other: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        round: Option<Round>,
    },
    #[serde(rename = "indexV6")]
    Index,
    #[serde(rename = "indexV5")]
    SourceIndex,
    #[serde(rename = "indexV4")]
    TransferIndex,
    #[serde(rename = "indexV3")]
    ReceiptIndex,
    #[serde(rename = "indexV2")]
    WalletIndex,
    #[serde(rename = "index")]
    LegacyIndex,
    Read {
        id: String,
        revision: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sources: Option<bool>,
    },
    Apply {
        id: String,
        expected: Option<String>,
        digest: String,
    },
    Remove {
        id: String,
        expected: String,
        revision: String,
    },
    Confirm {
        id: String,
        revision: String,
    },
    Preserve {
        id: String,
        revision: String,
        other: String,
    },
    Record {
        id: String,
        revision: String,
    },
    Original {
        digest: String,
        offset: u64,
    },
    Staged {
        digest: String,
    },
    Stage {
        digest: String,
        offset: u64,
        data: String,
    },
    Store {
        id: String,
        expected: Option<String>,
        record: Box<Record>,
    },
    /// 配置类数据，动作与云同步相同。
    Config {
        request: Value,
    },
}

impl Request {
    /// 对端没有开启时以空结果答复的动作。
    fn indexing(&self) -> bool {
        matches!(
            self,
            Self::Probe
                | Self::Index
                | Self::SourceIndex
                | Self::TransferIndex
                | Self::ReceiptIndex
                | Self::WalletIndex
                | Self::LegacyIndex
        )
    }

    fn reading(&self) -> bool {
        self.indexing()
            || matches!(
                self,
                Self::Read { .. }
                    | Self::Record { .. }
                    | Self::Original { .. }
                    | Self::Staged { .. }
            )
            || matches!(self, Self::Config { request } if cloud::direct::reading(request))
    }
}

/// 每台设备只留一份没收完的原件，按内容摘要续传。换成另一份原件时从头接收。
struct Staging {
    files: ScopedFiles,
    body: String,
    label: String,
}

impl Staging {
    fn open(data: &Path, peer: &str) -> Result<Self> {
        Ok(Self {
            files: crate::continuity::storage(data)?,
            body: format!("lifeFile{peer}"),
            label: format!("lifeFileOf{peer}"),
        })
    }

    fn offset(&self, digest: &str) -> u64 {
        if self.files.read(&self.label, 64).is_ok_and(|saved| saved == digest.as_bytes()) {
            self.files.stat(&self.body).map_or(0, |file| file.size)
        } else {
            0
        }
    }

    fn append(&self, digest: &str, offset: u64, bytes: &[u8]) -> Result<()> {
        assets::path(digest)?;
        if bytes.is_empty() || bytes.len() > block || offset + bytes.len() as u64 > assets::limit as u64 {
            return Err(stale());
        }
        if offset != 0 {
            if self.offset(digest) != offset {
                return Err(stale());
            }
            return self
                .files
                .write(&self.body, bytes, WriteMode::Append, None)
                .map_err(storageError);
        }
        // 先撤下旧标记再换内容，中断后不会把两份原件拼在一起。
        self.clear();
        self.files
            .write(&self.body, bytes, WriteMode::Atomic, None)
            .and_then(|()| {
                self.files
                    .write(&self.label, digest.as_bytes(), WriteMode::Atomic, None)
            })
            .map_err(storageError)
    }

    fn take(&self, digest: &str) -> Result<Vec<u8>> {
        if self.offset(digest) == 0 {
            return Err(stale());
        }
        let bytes = self.files.read(&self.body, assets::limit).map_err(storageError)?;
        if cloudData::digest(&bytes) != digest {
            self.clear();
            return Err(stale());
        }
        Ok(bytes)
    }

    fn clear(&self) {
        let _ = self.files.remove(&self.label, false);
        let _ = self.files.remove(&self.body, false);
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    entry: LifeEntry,
    upload: Option<LifeUpload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<cloudData::BillSource>,
}

struct Received {
    entry: LifeEntry,
    attachment: Option<assets::Attachment>,
    source: Option<cloudData::BillSource>,
}

fn stale() -> TurnError {
    TurnError::busy("生活记录或授权已变化，下一次连接时继续同步")
}

pub(crate) fn settings(
    data: &Path,
    mut devices: Vec<LifePeer>,
    change: Option<(String, bool)>,
) -> Result<LifeResult> {
    let permits = crate::continuity::storage(data)?;
    if let Some((id, enabled)) = change {
        if !devices.iter().any(|device| device.id == id) {
            return Err(stale());
        }
        if enabled {
            if !allowed(data, &id) {
                let mut store = database::open(data, false)?;
                let tx = store
                    .db
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(database::error)?;
                tx.execute("insert or ignore into lifePeers values(?)", [&id])
                    .map_err(database::error)?;
                tx.execute("delete from lifeConfirmed where peer=?", [&id])
                    .map_err(database::error)?;
                cloud::direct::enable(&tx, &id)?;
                tx.commit().map_err(database::error)?;
                permits
                    .write(&permit(&id), &[1], WriteMode::Atomic, None)
                    .map_err(storageError)?;
                cloud::direct::announce();
            }
        } else {
            withdraw(data, &id)?;
        }
    }
    // 上次停用时清理没有完成的，在这里补做，恢复被暂停的规则。
    for peer in cloud::direct::registered(data)? {
        if !allowed(data, &peer) {
            withdraw(data, &peer)?;
        }
    }
    for device in &mut devices {
        device.enabled = allowed(data, &device.id);
        device.name = format!("{} · {}", device.name, &device.id[..8]);
    }
    cloud::direct::describe(data, &mut devices)?;
    for device in &mut devices {
        if device.enabled && upgradePeers.lock().contains(&device.id) {
            device.note = Some("请升级对端 Coda 以同步剩余生活记录".into());
        }
    }
    let mut result = query::result(&Book::default(), Access::Page, Vec::new());
    result.peers = devices;
    Ok(result)
}

/// 停用与一台设备的直连。许可先撤下，之后的清理失败也不会恢复传输。
pub(crate) async fn revoke(data: &Path, peer: &str) -> Result<()> {
    let data = data.to_owned();
    let peer = peer.to_owned();
    tokio::task::spawn_blocking(move || withdraw(&data, &peer))
        .await
        .map_err(|_| serviceError())?
}

fn withdraw(data: &Path, peer: &str) -> Result<()> {
    upgradePeers.lock().remove(peer);
    let files = crate::continuity::storage(data)?;
    let known = allowed(data, peer) || cloud::direct::registered(data)?.iter().any(|id| id == peer);
    match files.remove(&permit(peer), false) {
        Ok(()) => {}
        Err(error) if error.code() == "ENOENT" => {}
        Err(_) => files
            .write(&permit(peer), &[0], WriteMode::Atomic, None)
            .map_err(storageError)?,
    }
    Staging::open(data, peer)?.clear();
    if known {
        let mut store = database::open(data, false)?;
        let (tx, _) = store.begin(false, None)?;
        cloud::direct::withdraw(&tx, peer)?;
        tx.commit().map_err(database::error)?;
    }
    Ok(())
}

fn version(db: &Connection, id: &str) -> Result<Option<String>> {
    db.query_row("select revision from lifeEntries where id=?1 union all select revision from lifeDeleted where id=?1",
        [id], |r| r.get(0)).optional().map_err(database::error)
}

fn checkId(id: &str) -> Result<()> {
    if validId(id) { Ok(()) } else { Err(stale()) }
}

fn inventory(db: &Connection, files: &ScopedFiles, peer: &str, version: i64) -> Result<Vec<u8>> {
    let records = heads(db, files, peer, version)?;
    serde_json::to_vec(&records).map_err(|_| serviceError())
}

fn heads(db: &Connection, files: &ScopedFiles, peer: &str, version: i64) -> Result<Index> {
    let mut index = Index::new();
    let mut upgrade = false;
    // 第二版可还原关联退款，第三版支持主账截图，第四版支持转入侧截图。
    let mut stmt = db
        .prepare(
            "select items.id,items.revision,items.deleted,items.assetDigest,confirmed.revision,
                    items.needsUpgrade OR (?2<5 AND bill.ledgerRevision IS NOT NULL),
                    items.peerId,bill.ledgerRevision,bill.retainedFrom
             from (select id,revision,0 as deleted,assetDigest,
                      case when ?2<4 then
                        (pending=1 and cents is null and kind in ('expense','income','refund','transfer'))
                        or json_type(entry,'$.transferPeer.imageDigest') is not null
                        or json_type(entry,'$.transferPeer.receiptPage') is not null
                        or json_type(entry,'$.transferPeer.receiptIssue') is not null
                        or (?2<3 and (json_type(entry,'$.imageDigest') is not null
                          or json_type(entry,'$.receiptPage') is not null
                          or json_type(entry,'$.receiptIssue') is not null))
                        or (?2<2 and json_type(entry,'$.refundOf') is not null)
                      else 0 end as needsUpgrade,
                      case when ?2<4 then json_extract(entry,'$.transferPeer.id') end as peerId
                   from lifeEntries
                   union all select id,revision,1,null,0,null from lifeDeleted) items
             left join lifeConfirmed confirmed on confirmed.id=items.id and confirmed.peer=?1
             left join lifeCloudBillRevisions bill on bill.entryId=items.id and bill.revision=items.revision",
        )
        .map_err(database::error)?;
    let rows = stmt
        .query_map(rusqlite::params![peer, version], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, bool>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })
        .map_err(database::error)?;
    for row in rows {
        let (id, revision, deleted, digest, confirmed, deferred, incoming, ledger, retained) =
            row.map_err(database::error)?;
        if deferred {
            upgrade = true;
            index.insert(id, Head::deferred());
            // 互转主账暂缓时，转入原账或它的删除标记也须暂缓，与索引顺序无关。
            if let Some(incoming) = incoming {
                index.insert(incoming, Head::deferred());
            }
            continue;
        }
        index.entry(id).or_insert_with(|| Head {
            missing: digest.is_some_and(|d| !assets::validFile(files, &d)),
            revision,
            deleted,
            confirmed,
            ledger,
            retained,
        });
    }
    // 旧版对端收不到偏好、分类和子钱包，留在本机并提示升级。
    if upgrade || version < 6 {
        upgradePeers.lock().insert(peer.to_owned());
    } else {
        upgradePeers.lock().remove(peer);
    }
    Ok(index)
}

fn packet(
    db: &Connection,
    files: &ScopedFiles,
    id: &str,
    revision: &str,
    sources: bool,
) -> Result<Vec<u8>> {
    let row = database::get(db, id)?
        .filter(|row| row.revision.as_deref() == Some(revision))
        .ok_or_else(stale)?;
    let upload = if let Some(asset) = &row.asset {
        let bytes = files
            .read(&assets::path(&asset.digest)?, 16 * 1024 * 1024)
            .map_err(storageError)?;
        if format!("{:x}", Sha256::digest(&bytes)) != asset.digest {
            return Err(stale());
        }
        Some(LifeUpload {
            name: asset.name.clone(),
            content: STANDARD.encode(bytes),
        })
    } else {
        None
    };
    let source = if sources {
        cloudData::billSource(db, &row)?
    } else {
        None
    };
    serde_json::to_vec(&Packet {
        entry: row,
        upload,
        source,
    })
    .map_err(|_| serviceError())
}

fn receive(bytes: &[u8], id: &str) -> Result<Received> {
    let Packet {
        entry,
        upload,
        source,
    } = serde_json::from_slice(bytes).map_err(|_| stale())?;
    let attachment = upload
        .as_ref()
        .map(assets::Attachment::decode)
        .transpose()?;
    accept(Record { entry, source }, attachment, id)
}

fn accept(record: Record, attachment: Option<assets::Attachment>, id: &str) -> Result<Received> {
    let Record { mut entry, source } = record;
    if entry.id.as_deref() != Some(id) {
        return Err(stale());
    }
    checkId(id)?;
    checkId(entry.revision.as_deref().ok_or_else(stale)?)?;
    Access::Page.check(&entry.kind)?;
    if entry.cycle.is_none() {
        entry.anchor = None;
    }
    super::category::migrate(&mut entry);
    if entry
        .anchor
        .is_some_and(|anchor| anchor < 0 || anchor > entry.at || entry.cycle.is_none())
        || entry.source.as_ref().is_some_and(|s| s.len() > 80)
    {
        return Err(stale());
    }
    fn metadata(asset: &coda_contracts::LifeAsset) -> (&str, &str, i64, &str) {
        (&asset.digest, &asset.mime, asset.size, &asset.name)
    }
    if entry.asset.as_ref().map(metadata)
        != attachment.as_ref().map(|asset| metadata(&asset.meta))
    {
        return Err(stale());
    }
    // 以实际解码的类型和摘要核对原件；未保留图片时仍校验独立的截图摘要和待确认状态。
    validate(&mut entry)?;
    Ok(Received {
        entry,
        attachment,
        source,
    })
}

fn forkId(id: &str, revision: &str, other: &str) -> String {
    let seed = Sha256::digest(format!("{id}:{revision}:{other}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&seed[..16]);
    Uuid::from_bytes(bytes).to_string()
}

fn fork(db: &Connection, id: &str, revision: &str, other: &str) -> Result<()> {
    checkId(other)?;
    let mut row = database::get(db, id)?
        .filter(|row| row.revision.as_deref() == Some(revision))
        .ok_or_else(stale)?;
    let copy = forkId(id, revision, other);
    if version(db, &copy)?.is_some() {
        return Ok(());
    }
    row.conflict = Some(true);
    row.id = Some(copy.clone());
    row.revision = Some(copy.clone());
    row.group = row.group.or_else(|| Some(id.to_owned()));
    db.execute(
        "insert into lifeCloudText select ?,hash,ocr,original from lifeCloudText where entryId=?",
        [copy.as_str(), id],
    )
    .map_err(database::error)?;
    cloudData::revise(db, &mut row)?;
    database::put(db, &row)
}

pub(crate) fn exchange(
    data: &Path,
    peer: &str,
    request: Request,
    cancel: &CancellationToken,
    load: impl FnOnce(&str) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    // exchange 在传输层的阻塞任务内运行，持有授权锁直至记录和附件均提交。
    let _permission = changes.blocking_lock();
    let indexing = request.indexing();
    let reading = request.reading();
    if !allowed(data, peer) {
        return if indexing {
            Ok(b"null".to_vec())
        } else {
            Err(stale())
        };
    }
    cloud::direct::report(peer, false);
    let staging = Staging::open(data, peer)?;
    let mut request = request;
    // 原件暂存不涉及生活库。
    if let Request::Stage {
        digest,
        offset,
        data,
    } = &request
    {
        let bytes = STANDARD.decode(data).map_err(|_| stale())?;
        staging.append(digest, *offset, &bytes)?;
        return Ok(Vec::new());
    }
    let mut store = database::open(data, reading)?;
    // 分片读取和原件解码置于 SQLite 写事务之外，提交前按修订重新核对。
    let packetData = match &mut request {
        // 旧手机已有同一标识时仍可能请求补件，直接拒绝不可用的修订。
        Request::Read { revision, .. } if revision == upgradeRevision => return Err(stale()),
        Request::Apply { id, digest, .. } => Some(receive(&load(digest)?, id)?),
        Request::Store { id, record, .. } => {
            let attachment = record
                .entry
                .asset
                .as_ref()
                .map(|asset| {
                    let bytes = if assets::validFile(&store.files, &asset.digest) {
                        store
                            .files
                            .read(&assets::path(&asset.digest)?, assets::limit)
                            .map_err(storageError)?
                    } else {
                        staging.take(&asset.digest)?
                    };
                    assets::Attachment::check(&asset.name, bytes)
                })
                .transpose()?;
            let record = Record {
                entry: record.entry.clone(),
                source: record.source.take(),
            };
            Some(accept(record, attachment, id)?)
        }
        _ => None,
    };
    let attachment = packetData
        .as_ref()
        .and_then(|packet| packet.attachment.as_ref());
    let (tx, files) = store.begin(reading, attachment)?;
    checkCancel(Some(cancel))?;
    let exists: bool = tx
        .query_row(
            "select exists(select 1 from lifePeers where peer=?)",
            [peer],
            |r| r.get(0),
        )
        .map_err(database::error)?;
    if !exists {
        return if indexing {
            Ok(b"null".to_vec())
        } else {
            Err(stale())
        };
    }
    let slot = cloud::direct::channel(peer);
    // 除对端送来的这一条外，还另外产生了对端不知道的记录。
    let mut derived = false;
    let changed = match request {
        Request::Probe => {
            let standing = cloud::direct::standing(&tx, peer)?;
            return serde_json::to_vec(&standing).map_err(|_| serviceError());
        }
        Request::Finish {
            stamp,
            other,
            round,
        } => {
            cloud::direct::finish(&tx, peer, stamp, other, round)?;
            let standing = cloud::direct::standing(&tx, peer)?;
            tx.commit().map_err(database::error)?;
            cloud::direct::report(peer, true);
            return serde_json::to_vec(&standing).map_err(|_| serviceError());
        }
        Request::Index => {
            let snapshot = Snapshot {
                stamp: cloud::direct::standing(&tx, peer)?.stamp,
                records: heads(&tx, files, peer, 6)?,
                offer: cloud::direct::offer(&tx, peer)?,
            };
            return serde_json::to_vec(&snapshot).map_err(|_| serviceError());
        }
        Request::Record { id, revision } => {
            let entry = database::get(&tx, &id)?
                .filter(|row| row.revision.as_ref() == Some(&revision))
                .ok_or_else(stale)?;
            let source = cloudData::billSource(&tx, &entry)?;
            return serde_json::to_vec(&Record { entry, source }).map_err(|_| serviceError());
        }
        Request::Original { digest, offset } => return original(&tx, files, &digest, offset),
        Request::Staged { digest } => {
            let progress = Progress {
                ready: assets::validFile(files, &digest),
                offset: staging.offset(&digest),
            };
            return serde_json::to_vec(&progress).map_err(|_| serviceError());
        }
        Request::Stage { .. } => return Err(stale()),
        Request::Config { request } => {
            let (reply, effect) = cloud::direct::serve(&tx, files, peer, &request)?;
            if !allowed(data, peer) {
                return Err(stale());
            }
            if effect != cloud::direct::Effect::None {
                let source = (effect == cloud::direct::Effect::Applied).then_some(slot.as_str());
                database::commit(tx, files, &newId(), None, source, Some(cancel))?;
            } else if !reading {
                tx.commit().map_err(database::error)?;
            }
            return serde_json::to_vec(&reply).map_err(|_| serviceError());
        }
        Request::SourceIndex => return inventory(&tx, files, peer, 5),
        Request::TransferIndex => return inventory(&tx, files, peer, 4),
        Request::ReceiptIndex => return inventory(&tx, files, peer, 3),
        Request::WalletIndex => return inventory(&tx, files, peer, 2),
        Request::LegacyIndex => return inventory(&tx, files, peer, 1),
        Request::Read {
            id,
            revision,
            sources,
        } => {
            return packet(&tx, files, &id, &revision, sources == Some(true));
        }
        Request::Apply { id, expected, .. } | Request::Store { id, expected, .. } => {
            if version(&tx, &id)? != expected {
                return Err(stale());
            }
            let packet = packetData.as_ref().ok_or_else(stale)?;
            let row = &packet.entry;
            if row.revision == expected {
                let old = database::get(&tx, &id)?.ok_or_else(stale)?;
                let original = old.asset.as_ref().ok_or_else(stale)?;
                let restored = attachment.ok_or_else(stale)?;
                if original.digest != restored.meta.digest || !allowed(data, peer) {
                    return Err(stale());
                }
                restored.save(files, Some(cancel))?;
                super::cloud::changed(&tx, Some(&slot))?;
                checkCancel(Some(cancel))?;
                tx.commit().map_err(database::error)?;
                cloud::direct::announce();
                staging.clear();
                return Ok(Vec::new());
            }
            let old = database::get(&tx, &id)?;
            if old.is_none() {
                derived = cloudData::revive(&tx, &id)?;
            }
            // 同图离线录入可能得到不同 ID。保留双方修订，让索引判重后按原 ID 确认。
            cloudData::receiveSource(&tx, row, old.as_ref(), packet.source.as_ref())?;
            database::restore(&tx, row)?;
            // 只有冲突分叉已保留且新主账未继续引用该侧，才需要恢复待核对的转入账。
            if let Some(previous) = &old
                && let Some(incoming) = &previous.transfer_peer
                && !database::linked(&tx, &incoming.id)?
                && database::get(&tx, &incoming.id)?.is_none()
                && let Some((before, after)) =
                    previous.revision.as_deref().zip(row.revision.as_deref())
                && database::get(&tx, &forkId(&id, before, after))?
                    .is_some_and(|copy| copy.conflict == Some(true))
            {
                let mut restored = transfers::incoming(incoming.clone(), previous.asset.as_ref())?;
                restored.id = Some(incoming.id.clone());
                restored.revision = Some(newId());
                validate(&mut restored)?;
                cloudData::receiveSource(&tx, &restored, None, None)?;
                cloudData::revise(&tx, &mut restored)?;
                database::restore(&tx, &restored)?;
                derived = true;
            }
            super::category::feedback(
                &tx,
                old.as_ref(),
                Some(row),
                super::category::Feedback::Update,
            )?;
            Some((id, old))
        }
        Request::Remove {
            id,
            expected,
            revision,
        } => {
            checkId(&revision)?;
            let confirmed:bool=tx.query_row(
                "select exists(select 1 from lifeConfirmed c join lifeEntries e on e.id=c.id and e.revision=c.revision
                    where c.peer=? and c.id=? and c.revision=?)",
                [peer,&id,&expected],|r|r.get(0)).map_err(database::error)?;
            if !confirmed || revision == expected {
                return Err(stale());
            }
            let old = database::get(&tx, &id)?;
            database::remove(&tx, &id, &revision)?;
            super::category::feedback(&tx, old.as_ref(), None, super::category::Feedback::Update)?;
            Some((id, old))
        }
        Request::Confirm { id, revision } => {
            if version(&tx, &id)?.as_ref() != Some(&revision) || !allowed(data, peer) {
                return Err(stale());
            }
            database::confirm(&tx, peer, &id, &revision)?;
            checkCancel(Some(cancel))?;
            tx.commit().map_err(database::error)?;
            return Ok(Vec::new());
        }
        Request::Preserve {
            id,
            revision,
            other,
        } => {
            fork(&tx, &id, &revision, &other)?;
            derived = true;
            None
        }
    };
    if let Some((id, old)) = changed {
        let revision = version(&tx, &id)?.ok_or_else(stale)?;
        database::confirm(&tx, peer, &id, &revision)?;
        let incoming = packetData.as_ref().map(|packet| &packet.entry);
        database::invalidateUndo(&tx, &id, old.as_ref(), incoming)?;
    }
    if !allowed(data, peer) {
        return Err(stale());
    }
    let source = (!derived).then_some(slot.as_str());
    database::commit(tx, files, &newId(), attachment, source, Some(cancel))?;
    if attachment.is_some() {
        staging.clear();
    }
    Ok(Vec::new())
}

/// 只交出仍被记录引用的原件，每次一块。接收端收齐后按摘要核对。
fn original(db: &Connection, files: &ScopedFiles, digest: &str, offset: u64) -> Result<Vec<u8>> {
    let used: bool = db
        .query_row(
            "select exists(select 1 from lifeEntries where assetDigest=?)",
            [digest],
            |row| row.get(0),
        )
        .map_err(database::error)?;
    if !used {
        return Err(stale());
    }
    files
        .readStreaming(&assets::path(digest)?, |file| {
            std::io::copy(&mut file.take(offset), &mut std::io::sink())?;
            let mut bytes = Vec::with_capacity(block);
            file.take(block as u64).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
        .map_err(storageError)
}
