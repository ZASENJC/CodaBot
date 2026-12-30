//! 只有两端分别允许的已绑定设备可交换记录。使用原有签名通道和分片暂存区。
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{LifePeer, LifeUpload};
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
    confirmed: BTreeMap<String, String>,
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
            let (_guard, files, mut book) = open(data, false)?;
            if !allowed(data, &id) {
                book.peers.insert(id.clone(), Sharing::default());
                save(&files, &book, None, HashSet::new(), None)?;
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

fn version<'a>(book: &'a Book, id: &str) -> Option<&'a str> {
    book.entries
        .get(id)
        .and_then(|row| row.revision.as_deref())
        .or_else(|| book.deleted.get(id).map(String::as_str))
}

fn checkId(id: &str) -> Result<()> {
    if Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id) {
        Ok(())
    } else {
        Err(stale())
    }
}

fn missing(files: &ScopedFiles, entry: &LifeEntry) -> bool {
    entry.asset.as_ref().is_some_and(|asset| {
        let Ok(path) = assets::path(&asset.digest) else {
            return true;
        };
        !files.sha256(&path).is_ok_and(|bytes| {
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>() == asset.digest
        })
    })
}

fn inventory(files: &ScopedFiles, book: &Book, sharing: &Sharing) -> Result<Vec<u8>> {
    let mut index = Index::new();
    for id in book.entries.keys().chain(book.deleted.keys()) {
        index.insert(
            id.clone(),
            Head {
                missing: book
                    .entries
                    .get(id)
                    .is_some_and(|entry| missing(files, entry)),
                revision: version(book, id).ok_or_else(stale)?.to_owned(),
                deleted: book.deleted.contains_key(id),
                confirmed: sharing.confirmed.get(id).cloned(),
            },
        );
    }
    serde_json::to_vec(&index).map_err(|_| serviceError())
}

fn packet(files: &ScopedFiles, book: &Book, id: &str, revision: &str) -> Result<Vec<u8>> {
    let row = book
        .entries
        .get(id)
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
    serde_json::to_vec(&Packet {
        entry: row.clone(),
        upload,
    })
    .map_err(|_| serviceError())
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

fn fork(book: &mut Book, id: &str, revision: &str, other: &str) -> Result<()> {
    checkId(other)?;
    let mut row = book
        .entries
        .get(id)
        .filter(|row| row.revision.as_deref() == Some(revision))
        .ok_or_else(stale)?
        .clone();
    let seed = Sha256::digest(format!("{id}:{revision}:{other}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&seed[..16]);
    let copy = Uuid::from_bytes(bytes).to_string();
    if version(book, &copy).is_some() {
        return Ok(());
    }
    row.conflict = Some(true);
    row.id = Some(copy.clone());
    row.revision = Some(copy.clone());
    row.group = row.group.or_else(|| Some(id.to_owned()));
    book.entries.insert(copy, row);
    Ok(())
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
    let (_guard, files, mut book) = open(data, reading)?;
    checkCancel(Some(cancel))?;
    let Some(sharing) = book.peers.get(peer) else {
        return if matches!(request, Request::Index) {
            Ok(b"null".to_vec())
        } else {
            Err(stale())
        };
    };
    let previous = assets::referenced(&book);
    let mut attachment = None;
    let mut changed = None;
    match request {
        Request::Index => return inventory(&files, &book, sharing),
        Request::Read { id, revision } => return packet(&files, &book, &id, &revision),
        Request::Apply {
            id,
            expected,
            digest,
        } => {
            if version(&book, &id) != expected.as_deref() {
                return Err(stale());
            }
            let (row, file) = receive(&load(&digest)?, &id)?;
            if row.revision == expected {
                let old = book.entries.get(&id).ok_or_else(stale)?;
                let original = old.asset.as_ref().ok_or_else(stale)?;
                let restored = file.as_ref().ok_or_else(stale)?;
                if original.digest != restored.meta.digest || !allowed(data, peer) {
                    return Err(stale());
                }
                if !missing(&files, old) {
                    return Ok(Vec::new());
                }
                checkCancel(Some(cancel))?;
                restored.save(&files)?;
                return Ok(Vec::new());
            }
            attachment = file;
            book.deleted.remove(&id);
            book.entries.insert(id.clone(), row);
            changed = Some(id);
        }
        Request::Remove {
            id,
            expected,
            revision,
        } => {
            checkId(&revision)?;
            if !book.entries.contains_key(&id)
                || version(&book, &id) != Some(&expected)
                || sharing.confirmed.get(&id) != Some(&expected)
                || revision == expected
            {
                return Err(stale());
            }
            book.entries.remove(&id);
            book.deleted.insert(id.clone(), revision);
            changed = Some(id);
        }
        Request::Confirm { id, revision } => {
            if version(&book, &id) != Some(&revision) {
                return Err(stale());
            }
            book.peers
                .get_mut(peer)
                .ok_or_else(stale)?
                .confirmed
                .insert(id, revision);
        }
        Request::Preserve {
            id,
            revision,
            other,
        } => {
            fork(&mut book, &id, &revision, &other)?;
            book.stamp = newId();
        }
    }
    if let Some(id) = changed {
        let revision = version(&book, &id).ok_or_else(stale)?.to_owned();
        book.peers
            .get_mut(peer)
            .ok_or_else(stale)?
            .confirmed
            .insert(id.clone(), revision);
        if book
            .undo
            .as_ref()
            .is_some_and(|undo| undo.before.contains_key(&id))
        {
            book.undo = None;
        }
        book.stamp = newId();
    }
    if !allowed(data, peer) {
        return Err(stale());
    }
    save(&files, &book, attachment.as_ref(), previous, Some(cancel))?;
    Ok(Vec::new())
}
