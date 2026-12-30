//! 只有两端分别允许的已绑定设备可交换记录。使用原有签名通道和分片暂存区。
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{LifePeer, LifeUpload};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use std::collections::BTreeMap;

// 修改同步授权与签发、撤销设备共用这个互斥区。每次传输仍逐次检查本机授权。
pub(crate) static changes: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
}

pub(crate) type Index = BTreeMap<String, Head>;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Request {
    Index,
    Read {
        id: String,
        revision: String,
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
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    entry: LifeEntry,
    upload: Option<LifeUpload>,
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
                tx.commit().map_err(database::error)?;
                permits
                    .write(&permit(&id), &[1], WriteMode::Atomic, None)
                    .map_err(storageError)?;
            }
        } else {
            revoke(data, &id)?;
        }
    }
    for device in &mut devices {
        device.enabled = allowed(data, &device.id);
        device.name = format!("{} · {}", device.name, &device.id[..8]);
    }
    let mut result = query::result(&Book::default(), Access::Page, Vec::new());
    result.peers = devices;
    Ok(result)
}

pub(crate) fn revoke(data: &Path, peer: &str) -> Result<()> {
    let files = crate::continuity::storage(data)?;
    match files.remove(&permit(peer), false) {
        Ok(()) => Ok(()),
        Err(error) if error.code() == "ENOENT" => Ok(()),
        Err(_) => files
            .write(&permit(peer), &[0], WriteMode::Atomic, None)
            .map_err(storageError),
    }
}

fn version(db: &Connection, id: &str) -> Result<Option<String>> {
    db.query_row("select revision from lifeEntries where id=?1 union all select revision from lifeDeleted where id=?1",
        [id], |r| r.get(0)).optional().map_err(database::error)
}

fn checkId(id: &str) -> Result<()> {
    if Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
        Ok(())
    } else {
        Err(stale())
    }
}

fn inventory(db: &Connection, files: &ScopedFiles, peer: &str) -> Result<Vec<u8>> {
    let mut index = Index::new();
    let mut stmt = db
        .prepare(
            "select items.id,items.revision,items.deleted,items.assetDigest,confirmed.revision
         from (select id,revision,0 as deleted,assetDigest from lifeEntries
               union all select id,revision,1,null from lifeDeleted) items
         left join lifeConfirmed confirmed on confirmed.id=items.id and confirmed.peer=?",
        )
        .map_err(database::error)?;
    let rows = stmt
        .query_map([peer], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })
        .map_err(database::error)?;
    for row in rows {
        let (id, revision, deleted, digest, confirmed) = row.map_err(database::error)?;
        index.insert(
            id,
            Head {
                missing: digest.is_some_and(|d| !assets::validFile(files, &d)),
                revision,
                deleted,
                confirmed,
            },
        );
    }
    serde_json::to_vec(&index).map_err(|_| serviceError())
}

fn packet(db: &Connection, files: &ScopedFiles, id: &str, revision: &str) -> Result<Vec<u8>> {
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
    serde_json::to_vec(&Packet { entry: row, upload }).map_err(|_| serviceError())
}

fn receive(bytes: &[u8], id: &str) -> Result<(LifeEntry, Option<assets::Attachment>)> {
    let Packet { mut entry, upload } = serde_json::from_slice(bytes).map_err(|_| stale())?;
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
    validate(&mut entry)?;
    if entry
        .anchor
        .is_some_and(|anchor| anchor < 0 || anchor > entry.at || entry.cycle.is_none())
        || entry.source.as_ref().is_some_and(|s| s.len() > 80)
    {
        return Err(stale());
    }
    let attachment = upload
        .as_ref()
        .map(assets::Attachment::decode)
        .transpose()?;
    if entry.asset.as_ref().map(|meta| &meta.digest)
        != attachment.as_ref().map(|asset| &asset.meta.digest)
    {
        return Err(stale());
    }
    entry.asset = attachment.as_ref().map(|asset| asset.meta.clone());
    Ok((entry, attachment))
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
    let reading = matches!(request, Request::Read { .. } | Request::Index);
    if !allowed(data, peer) {
        return if matches!(request, Request::Index) {
            Ok(b"null".to_vec())
        } else {
            Err(stale())
        };
    }
    // 分片读取和原件解码置于 SQLite 写事务之外，提交前按修订重新核对。
    let packetData = match &request {
        Request::Apply { id, digest, .. } => Some(receive(&load(digest)?, id)?),
        _ => None,
    };
    let mut store = database::open(data, reading)?;
    let attachment = packetData.as_ref().and_then(|(_, file)| file.as_ref());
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
        return if matches!(request, Request::Index) {
            Ok(b"null".to_vec())
        } else {
            Err(stale())
        };
    }
    let changed = match request {
        Request::Index => return inventory(&tx, files, peer),
        Request::Read { id, revision } => return packet(&tx, files, &id, &revision),
        Request::Apply { id, expected, .. } => {
            if version(&tx, &id)? != expected {
                return Err(stale());
            }
            let (row, _) = packetData.as_ref().ok_or_else(stale)?;
            if row.revision == expected {
                let old = database::get(&tx, &id)?.ok_or_else(stale)?;
                let original = old.asset.as_ref().ok_or_else(stale)?;
                let restored = attachment.ok_or_else(stale)?;
                if original.digest != restored.meta.digest || !allowed(data, peer) {
                    return Err(stale());
                }
                restored.save(files, Some(cancel))?;
                return Ok(Vec::new());
            }
            let old = database::get(&tx, &id)?;
            database::put(&tx, row)?;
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
                let mut restored = transfers::incoming(incoming.clone())?;
                restored.id = Some(incoming.id.clone());
                restored.revision = Some(newId());
                if incoming.asset_digest.is_some() {
                    restored.asset = previous.asset.clone();
                }
                validate(&mut restored)?;
                database::put(&tx, &restored)?;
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
            None
        }
    };
    if let Some((id, old)) = changed {
        let revision = version(&tx, &id)?.ok_or_else(stale)?;
        database::confirm(&tx, peer, &id, &revision)?;
        // 转入侧可能只在撤销快照里，也可能刚被本次同步关联或释放。
        let previous = old.as_ref().and_then(|row| row.transfer_peer.as_ref());
        let incoming = packetData
            .as_ref()
            .and_then(|(row, _)| row.transfer_peer.as_ref());
        let touchesUndo: bool = tx
            .query_row(
                "select exists(select 1 from lifeUndo u left join lifeEntries e on e.id=u.id
                    where u.id in (?1,?2,?3) or e.peerId=?1
                       or json_extract(u.entry,'$.transferPeer.id')=?1)",
                [Some(&id), previous.map(|p| &p.id), incoming.map(|p| &p.id)],
                |r| r.get(0),
            )
            .map_err(database::error)?;
        if touchesUndo {
            database::replaceUndo(&tx, None)?;
        }
    }
    if !allowed(data, peer) {
        return Err(stale());
    }
    database::commit(tx, files, &newId(), attachment, Some(cancel))?;
    Ok(Vec::new())
}
