//! 引用与原件使用同一账单键、不同协议标识。原件独占一条，16 MiB 上限不含 JSON。
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{LifeAsset, LifeUpload};
use serde::Deserialize;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reference {
    entryId: String,
    pub(super) asset: Option<LifeAsset>,
    ocr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    peer: Option<PeerSource>,
}

// 只随附件传输转入流水原文和原件归属，不能靠附件创建或改写转账关系。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PeerSource {
    id: String,
    revision: String,
    body: Option<String>,
    usesFile: bool,
}

// 旧快照和导入可能只有收纳线索，不能据此判定正文是识别原文。
fn collected(row: &LifeEntry) -> bool {
    row.asset.is_some()
        || row.image_digest.is_some()
        || row.receipt_page.is_some()
        || row.receipt_issue.is_some()
        || matches!(
            row.source.as_deref(),
            Some("附件收纳" | "系统分享" | "智能记账" | "截图记账")
        )
        || row.tags.iter().any(|tag| tag == "票据")
        || row.source.as_deref() == Some(crate::life::exchange::importSource)
            && row.kind == "transfer"
            && row.direction.as_deref() == Some("income")
}

fn bodyHash(row: &LifeEntry) -> String {
    row.body
        .as_deref()
        .map(|s| digest(s.as_bytes()))
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum BodySource {
    Note = 0,
    Ocr = 1,
    Unknown = 2,
}

// 正文和独立保存的原文只在同一条、同一正文摘要上复用。来源不明的正文留在本机和直连。
pub(super) fn textSource(db: &Connection, row: &LifeEntry) -> Result<(BodySource, Option<String>)> {
    let saved = db
        .prepare_cached("SELECT ocr,original FROM lifeCloudText WHERE entryId=? AND hash=?")
        .map_err(error)?
        .query_row(params![row.id, bodyHash(row)], |r| {
            let source = match r.get::<_, i64>(0)? {
                0 => BodySource::Note,
                1 => BodySource::Ocr,
                _ => BodySource::Unknown,
            };
            Ok((source, r.get::<_, Option<String>>(1)?))
        })
        .optional()
        .map_err(error)?;
    if let Some(source) = saved {
        return Ok(source);
    }
    let source = if row.body.is_some() && collected(row) {
        BodySource::Unknown
    } else {
        BodySource::Note
    };
    Ok((source, None))
}

pub(super) fn original(db: &Connection, row: &LifeEntry) -> Result<Option<String>> {
    let (source, original) = textSource(db, row)?;
    Ok(if source == BodySource::Ocr {
        row.body.clone()
    } else {
        original
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::life) struct BillSource {
    body: BodySource,
    original: Option<String>,
    ledgerRevision: String,
}

pub(in crate::life) fn billSource(db: &Connection, row: &LifeEntry) -> Result<Option<BillSource>> {
    if !ledger::bill(&row.kind) {
        return Ok(None);
    }
    let (body, original) = textSource(db, row)?;
    Ok(Some(BillSource {
        body,
        original,
        ledgerRevision: ledger::revision(db, row)?,
    }))
}

pub(in crate::life) fn receiveSource(
    db: &Connection,
    row: &LifeEntry,
    old: Option<&LifeEntry>,
    source: Option<&BillSource>,
) -> Result<()> {
    if let Some(source) = source {
        if !uuid(&source.ledgerRevision)
            || source.body == BodySource::Ocr && (row.body.is_none() || source.original.is_some())
            || source.original.as_ref().is_some_and(|s| s.len() > 64 * 1024 || s.contains('\0'))
        {
            return Err(invalid());
        }
        saveText(db, row, source.body, source.original.as_deref())?;
        return ledger::rememberRevision(db, row, &source.ledgerRevision);
    }
    if ledger::bill(&row.kind) {
        // 旧端只能延续已知的同一正文。不能因新增、移除附件而猜测正文属于哪一域。
        let (body, original) = if let Some(old) = old.filter(|old| ledger::bill(&old.kind)) {
            let (source, original) = textSource(db, old)?;
            let body = if old.body == row.body {
                source
            } else {
                BodySource::Unknown
            };
            let sameFile =
                old.asset.as_ref().map(|v| &v.digest) == row.asset.as_ref().map(|v| &v.digest);
            (body, original.filter(|_| sameFile))
        } else {
            (BodySource::Unknown, None)
        };
        saveText(db, row, body, original.as_deref())?;
    }
    Ok(())
}

fn pending(db: &Connection, id: &str) -> Result<Option<(Reference, bool)>> {
    db.query_row(
        "SELECT link,ready FROM lifeCloudPending WHERE entryId=?",
        [id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)),
    )
    .optional()
    .map_err(error)?
    .map(|(link, ready)| Ok((decode(link.as_bytes())?, ready)))
    .transpose()
}

pub(super) fn reference(db: &Connection, id: &str) -> Result<Option<Reference>> {
    if let Some((link, _)) = pending(db, id)? {
        return Ok(Some(link));
    }
    let Some(row) = database::get(db, id)?.filter(|e| ledger::bill(&e.kind)) else {
        return Ok(None);
    };
    local(db, &row)
}

pub(super) fn forEntry(db: &Connection, id: &str, row: Option<&LifeEntry>) -> Result<Option<Reference>> {
    if let Some((link, _)) = pending(db, id)? {
        return Ok(Some(link));
    }
    match row {
        Some(row) => local(db, row),
        None => Ok(None),
    }
}

pub(super) fn detached(db: &Connection, row: &LifeEntry) -> Result<Option<(Reference, bool)>> {
    if let Some(saved) = pending(db, required(&row.id)?)? {
        return Ok(Some(saved));
    }
    Ok(local(db, row)?.map(|link| (link, true)))
}

// 账单同步可以拆开或改配互转，但不能顺带删除转入原文，或把它交给另一笔流水。
pub(super) fn retain(db: &Connection, old: &LifeEntry, row: &mut LifeEntry) -> Result<()> {
    row.asset.clone_from(&old.asset);
    if let Some(previous) = &old.transfer_peer {
        if let Some(peer) = &mut row.transfer_peer
            && peer.id == previous.id
            && peer.revision == previous.revision
        {
            peer.body.clone_from(&previous.body);
            peer.asset_digest.clone_from(&previous.asset_digest);
        } else if previous.body.is_some() || previous.asset_digest.is_some() {
            let id = required(&old.id)?;
            if previous.asset_digest.is_some() {
                row.asset = None;
            }
            let mut outgoing = old.clone();
            outgoing.transfer_peer = None;
            outgoing.asset.clone_from(&row.asset);
            let remaining = fingerprint(db, &outgoing)?;
            if pending(db, id)?.is_some() {
                // 仅主账拆配时，待挂接的原件仍属于原关联。
                db.execute(
                    "UPDATE lifeCloudPending SET previous=? WHERE entryId=?",
                    params![remaining, id],
                )
                .map_err(error)?;
            } else {
                let link = local(db, old)?.ok_or_else(stale)?;
                queue(db, &link, true, remaining)?;
            }
        }
    }
    transfers::validate(row)?;
    crate::life::receipt::validate(row)
}

fn local(db: &Connection, row: &LifeEntry) -> Result<Option<Reference>> {
    let id = required(&row.id)?;
    let ocr = original(db, row)?;
    let peer = row.transfer_peer.as_ref()
        .filter(|peer| peer.body.is_some() || peer.asset_digest.is_some())
        .map(|peer| PeerSource {
            id: peer.id.clone(),
            revision: peer.revision.clone(),
            body: peer.body.clone(),
            usesFile: peer.asset_digest.is_some(),
        });
    Ok((row.asset.is_some() || ocr.is_some() || peer.is_some()).then(|| Reference {
        entryId: id.to_owned(),
        asset: row.asset.clone(),
        ocr,
        peer,
    }))
}

fn fingerprint(db: &Connection, row: &LifeEntry) -> Result<Option<String>> {
    local(db, row)?
        .map(|link| encode(&link).map(|bytes| digest(&bytes)))
        .transpose()
}

// 同一主账和关联经云端、直连到达时使用相同的整条修订，避免两台设备各自生成冲突副本。
fn bindRevision(db: &Connection, row: &mut LifeEntry, link: Option<&str>) -> Result<()> {
    let ledger = required(&row.revision)?.to_owned();
    let hash = Sha256::digest(encode(&(&ledger, link))?);
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    row.revision = Some(Uuid::from_bytes(bytes).to_string());
    ledger::rememberRevision(db, row, &ledger)
}

pub(in crate::life) fn revise(db: &Connection, row: &mut LifeEntry) -> Result<()> {
    if ledger::bill(&row.kind) {
        if let Some(link) = fingerprint(db, row)? {
            bindRevision(db, row, Some(&link))?;
        } else if row.body.is_some() && textSource(db, row)?.0 == BodySource::Unknown {
            bindRevision(db, row, Some(&bodyHash(row)))?;
        }
    }
    Ok(())
}

// 升级前整条修订已被旧端确认。保留该修订，给裁去原件或未知正文的云端主账另配稳定标识。
pub(super) fn separateLegacyRevision(db: &Connection, row: &LifeEntry) -> Result<()> {
    if row.asset.is_none() && row.body.is_none() && row.transfer_peer.is_none() {
        return Ok(());
    }
    let revision = required(&row.revision)?;
    if ledger::revision(db, row)? != revision {
        return Ok(());
    }
    if local(db, row)?.is_some() || textSource(db, row)?.0 == BodySource::Unknown {
        let hash = Sha256::digest(encode(&("ledger", revision))?);
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&hash[..16]);
        ledger::rememberRevision(db, row, &Uuid::from_bytes(bytes).to_string())?;
    }
    Ok(())
}

fn unchanged(db: &Connection, id: &str, row: &LifeEntry) -> Result<bool> {
    let previous = db
        .query_row(
            "SELECT previous FROM lifeCloudPending WHERE entryId=?",
            [id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(error)?;
    Ok(match previous {
        Some(previous) => fingerprint(db, row)? == previous,
        None => true,
    })
}

fn validateMeta(asset: &LifeAsset) -> Result<()> {
    let name = &asset.name;
    if !hex(&asset.digest)
        || !(1..=fileLimit as i64).contains(&asset.size)
        || name.trim() != name
        || !text(name, 255)
        || name.len() > 255
        || name.contains(['/', '\\', ':'])
        || matches!(name.as_str(), "." | "..")
        || !matches!(
            asset.mime.as_str(),
            "application/pdf"
                | "image/jpeg"
                | "image/png"
                | "image/webp"
                | "image/gif"
                | "image/heic"
                | "text/plain"
                | "audio/wav"
                | "audio/mp4"
        )
    {
        return Err(invalid());
    }
    Ok(())
}

fn verified(asset: &LifeAsset, bytes: &[u8]) -> Result<assets::Attachment> {
    validateMeta(asset)?;
    if bytes.len() != asset.size as usize || digest(bytes) != asset.digest {
        return Err(invalid());
    }
    let file = assets::Attachment::decode(&LifeUpload {
        name: asset.name.clone(),
        content: STANDARD.encode(bytes),
    })?;
    if file.meta.mime != asset.mime || file.meta.name != asset.name {
        return Err(invalid());
    }
    Ok(file)
}

pub(super) fn read(files: &ScopedFiles, hash: &str) -> Result<Vec<u8>> {
    let bytes = files
        .read(&assets::path(hash)?, fileLimit)
        .map_err(storageError)?;
    if digest(&bytes) != hash {
        return Err(stale());
    }
    Ok(bytes)
}

// 批量索引仅枚举一次目录。原件在实际读写时核对内容摘要和文件类型。
pub(super) fn sizes(files: &ScopedFiles) -> Result<BTreeMap<String, i64>> {
    let entries = match files.list(assets::folder) {
        Ok(entries) => entries,
        Err(err) if err.code() == "ENOENT" => return Ok(BTreeMap::new()),
        Err(err) => return Err(storageError(err)),
    };
    Ok(entries
        .into_iter()
        .filter(|meta| meta.kind == coda_core::storage::FileKind::File && meta.size <= fileLimit as u64)
        .map(|meta| (meta.name, meta.size as i64))
        .collect())
}

pub(super) fn owns(db: &Connection, id: &str, hash: &str) -> Result<bool> {
    // 远端只给出摘要不能替代本机授权。必须收到并核验该引用的原件，或已由该笔账持有。
    db.query_row(
            "SELECT CASE WHEN EXISTS(SELECT 1 FROM lifeCloudPending WHERE entryId=?1)
             THEN EXISTS(SELECT 1 FROM lifeCloudPending WHERE entryId=?1 AND ready=1 AND digest=?2)
             ELSE EXISTS(SELECT 1 FROM lifeEntries WHERE id=?1 AND assetDigest=?2
                AND kind IN ('expense','income','refund','transfer')) END",
            [id, hash],
            |r| r.get::<_, bool>(0),
        )
        .map_err(error)
}

pub(super) fn available(
    db: &Connection,
    files: &ScopedFiles,
    id: &str,
    hash: &str,
) -> Result<bool> {
    if !owns(db, id, hash)? || !hex(hash) {
        return Ok(false);
    }
    let meta = match files.stat(&assets::path(hash)?) {
        Ok(meta) => meta,
        Err(err) if err.code() == "ENOENT" => return Ok(false),
        Err(err) => return Err(storageError(err)),
    };
    if meta.kind != coda_core::storage::FileKind::File || meta.size > fileLimit as u64 {
        return Err(invalid());
    }
    Ok(assets::validFile(files, hash))
}

fn forget(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM lifeCloudPending WHERE entryId=?", [id])
        .map_err(error)?;
    Ok(())
}

// 待挂接的原件可能与主账当前原件不同，撤销必须分别保护两份引用。
pub(in crate::life) fn snapshot(db: &Connection, undoId: &str, id: &str) -> Result<()> {
    db.execute(
        "INSERT INTO lifeCloudUndoText SELECT ?,entryId,hash,ocr,original
         FROM lifeCloudText WHERE entryId=?",
        [undoId, id],
    )
    .map_err(error)?;
    db.execute(
        "INSERT INTO lifeCloudUndoPending SELECT ?,entryId,link,digest,ready,previous
         FROM lifeCloudPending WHERE entryId=?",
        [undoId, id],
    )
    .map_err(error)?;
    Ok(())
}

pub(in crate::life) fn restore(db: &Connection, undoId: &str, id: &str) -> Result<()> {
    db.execute("DELETE FROM lifeCloudText WHERE entryId=?", [id])
        .map_err(error)?;
    db.execute(
        "INSERT INTO lifeCloudText SELECT entryId,hash,ocr,original
         FROM lifeCloudUndoText WHERE undoId=? AND entryId=?",
        [undoId, id],
    )
    .map_err(error)?;
    db.execute(
        "INSERT INTO lifeCloudPending SELECT entryId,link,digest,ready,previous
         FROM lifeCloudUndoPending WHERE undoId=? AND entryId=? ON CONFLICT DO NOTHING",
        [undoId, id],
    )
    .map_err(error)?;
    Ok(())
}

pub(in crate::life) fn rememberEdit(
    db: &Connection,
    row: &LifeEntry,
    old: Option<&LifeEntry>,
    collection: bool,
) -> Result<()> {
    if !ledger::bill(&row.kind)
        || row.body.is_none() && old.is_none_or(|previous| previous.body.is_none())
    {
        return Ok(());
    }
    // 重存、合并或删改票据标签不能改变来源。空正文上另写的备注独立保存。
    let (source, original) = match old {
        Some(previous) => {
            let (source, original) = textSource(db, previous)?;
            let source = if previous.body == row.body {
                source
            } else if row.body.is_none() || !collection && source == BodySource::Note {
                BodySource::Note
            } else {
                BodySource::Unknown
            };
            (source, original)
        }
        None if collection => (BodySource::Ocr, None),
        None if collected(row) => (BodySource::Unknown, None),
        None => (BodySource::Note, None),
    };
    saveText(db, row, source, original.as_deref())
}

pub(super) fn saveText(
    db: &Connection,
    row: &LifeEntry,
    source: BodySource,
    original: Option<&str>,
) -> Result<()> {
    if db.is_autocommit() || !ledger::bill(&row.kind) {
        return Err(invalid());
    }
    let id = required(&row.id)?;
    db.execute("DELETE FROM lifeCloudText WHERE entryId=?", [id])
        .map_err(error)?;
    if row.body.is_some() || original.is_some() {
        db.execute(
            "INSERT INTO lifeCloudText VALUES(?,?,?,?)",
            params![id, bodyHash(row), source as i64, original],
        )
        .map_err(error)?;
    }
    db.execute(
        "INSERT INTO lifeCloudDirty VALUES('entry',?) ON CONFLICT DO NOTHING",
        [id],
    )
    .map_err(error)?;
    Ok(())
}

fn update(db: &Connection, mut row: LifeEntry, link: Reference) -> Result<()> {
    let id = required(&row.id)?.to_owned();
    let after = (link.asset.is_some() || link.ocr.is_some() || link.peer.is_some())
        .then(|| encode(&link).map(|bytes| digest(&bytes)))
        .transpose()?;
    if fingerprint(db, &row)? == after {
        return Ok(());
    }
    let (source, original) = textSource(db, &row)?;
    if original != link.ocr {
        ledger::projectTitle(&mut row.title, original.as_deref(), &row.kind);
    }
    if row.body.is_some() && source != BodySource::Ocr {
        saveText(db, &row, source, link.ocr.as_deref())?;
    } else {
        if row.body != link.ocr {
            ledger::projectTitle(&mut row.title, row.body.as_deref(), &row.kind);
        }
        row.body = link.ocr;
        saveText(db, &row, BodySource::Ocr, None)?;
    }
    row.asset = link.asset;
    if let Some(peer) = &mut row.transfer_peer {
        let body = link.peer.as_ref().and_then(|source| source.body.clone());
        if peer.body != body {
            ledger::projectTitle(&mut peer.title, peer.body.as_deref(), "income");
        }
        peer.body = body;
        peer.asset_digest = link.peer.as_ref().filter(|source| source.usesFile)
            .and_then(|_| row.asset.as_ref().map(|asset| asset.digest.clone()));
    }
    transfers::validate(&row)?;
    crate::life::receipt::validate(&row)?;
    let previous = row.revision.clone();
    row.revision = Some(ledger::revision(db, &row)?);
    bindRevision(db, &mut row, after.as_deref())?;
    // 附件不改变分类贡献，仅让既有反馈跟随本笔编辑修订。
    db.execute(
        "UPDATE lifeFeedback SET revision=? WHERE entryId=? AND revision=? AND active=1",
        params![row.revision, id, previous],
    )
    .map_err(error)?;
    database::invalidateUndo(db, &id, None, Some(&row))?;
    database::restore(db, &row)
}

/// 同一事务内在原件核验完成、主账或直连记录到达时尝试挂接。不能由引用创建主账。
pub(super) fn attach(db: &Connection, id: &str) -> Result<()> {
    let Some((link, ready)) = pending(db, id)? else {
        return Ok(());
    };
    let Some(row) = ledger::get(db, id)? else {
        return Ok(());
    };
    // 等待原件或转入侧期间，本机或直连可能已更换附件。让新关联立即参与投影。
    if !unchanged(db, id, &row)? {
        return forget(db, id);
    }
    if !ready {
        return Ok(());
    }
    if let Some(source) = &link.peer
        && row.transfer_peer.as_ref().is_none_or(|peer| {
            peer.id != source.id || peer.revision != source.revision
        })
    {
        return Ok(());
    }
    update(db, row, link)?;
    forget(db, id)
}

pub(super) fn applyReference(
    db: &Connection,
    files: &ScopedFiles,
    item: &Item,
    bytes: &[u8],
) -> Result<()> {
    let link: Reference = decode(bytes)?;
    let id = &link.entryId;
    if !uuid(id)
        || Kind::Reference.id(id) != item.id
        || link.asset.is_none() && link.ocr.is_none() && link.peer.is_none()
        || link.peer.as_ref().is_some_and(|peer| {
            !uuid(&peer.id) || !uuid(&peer.revision) || peer.id == *id
                || peer.usesFile && link.asset.is_none()
                || !peer.usesFile && peer.body.is_none()
                || peer.body.as_ref().is_some_and(|s| s.len() > 64 * 1024 || s.contains('\0'))
        })
        || link
            .ocr
            .as_ref()
            .is_some_and(|s| s.len() > 64 * 1024 || s.contains('\0'))
    {
        return Err(invalid());
    }
    let old = ledger::get(db, id)?;
    let mut ready = link.asset.is_none();
    if let Some(meta) = &link.asset {
        validateMeta(meta)?;
        if available(db, files, id, &meta.digest)? {
            verified(meta, &read(files, &meta.digest)?)?;
            ready = true;
        }
    }
    let previous = if let Some(row) = &old {
        if !unchanged(db, id, row)? {
            return Err(stale());
        }
        fingerprint(db, row)?
    } else {
        None
    };
    database::invalidateUndo(db, id, old.as_ref(), None)?;
    forget(db, id)?;
    queue(db, &link, ready, previous)?;
    attach(db, id)
}

pub(super) fn queue(
    db: &Connection,
    link: &Reference,
    ready: bool,
    previous: Option<String>,
) -> Result<()> {
    db.execute(
        "INSERT INTO lifeCloudPending(entryId,link,digest,ready,previous) VALUES(?,?,?,?,?)",
        params![
            link.entryId,
            serde_json::to_string(link).map_err(|_| invalid())?,
            link.asset.as_ref().map(|m| &m.digest),
            ready,
            previous
        ],
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn applyFile(
    db: &Connection,
    files: &ScopedFiles,
    item: &Item,
    bytes: &[u8],
) -> Result<()> {
    let id = index::activeKey(db, &item.id)?.ok_or_else(stale)?;
    let link = reference(db, &id)?.ok_or_else(stale)?;
    if Kind::File.id(&link.entryId) != item.id {
        return Err(invalid());
    }
    let file = verified(link.asset.as_ref().ok_or_else(invalid)?, bytes)?;
    // 引用已在上一个事务提交。写盘中断可由它重新请求，替换或删除引用时再进入回收队列。
    db.execute(
        "UPDATE lifeCloudPending SET ready=1 WHERE entryId=? AND digest=?",
        params![id, file.meta.digest],
    )
    .map_err(error)?;
    attach(db, &id)?;
    file.save(files, None)
}

pub(super) fn remove(db: &Connection, id: &str, kind: Kind) -> Result<()> {
    let mut link = reference(db, id)?.ok_or_else(stale)?;
    let old = ledger::get(db, id)?;
    if let Some(row) = &old
        && !unchanged(db, id, row)?
    {
        return Err(stale());
    }
    // 只有关联的墓碑可以解除挂接。旧原件的迟到墓碑不能擦除新版关联。
    if kind != Kind::Reference {
        return Err(stale());
    }
    database::invalidateUndo(db, id, old.as_ref(), None)?;
    forget(db, id)?;
    if let Some(row) = old {
        link.asset = None;
        link.ocr = None;
        link.peer = None;
        update(db, row, link)?;
    }
    Ok(())
}
