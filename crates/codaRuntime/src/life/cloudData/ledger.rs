use super::*;
use attachment::BodySource;
use coda_contracts::LifeWalletChoice;
use serde::Deserialize;

pub(super) fn bill(kind: &str) -> bool {
    matches!(kind, "expense" | "income" | "refund" | "transfer")
}

pub(super) fn get(db: &Connection, id: &str) -> Result<Option<LifeEntry>> {
    let row = database::get(db, id)?;
    if row.as_ref().is_some_and(|e| !bill(&e.kind)) {
        return Err(stale());
    }
    Ok(row)
}

pub(super) fn range(db: &Connection) -> Result<String> {
    db.query_row(
        "SELECT date(min(at)/1000,'unixepoch'),date(max(at)/1000,'unixepoch') FROM lifeEntries
         WHERE kind IN ('expense','income','refund','transfer')",
        [],
        |r| {
            Ok(format!(
                "主账范围 {} 至 {}（UTC）",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?
            ))
        },
    )
    .map_err(error)
}

pub(super) fn trackAccounts(db: &Connection, row: &LifeEntry) -> Result<()> {
    // 旧主账只存账户名称。独立目录不随最后一笔账单的删除而删除，也不含使用次数和时间。
    for name in row.account.iter().chain(&row.destination) {
        if text(name, 100) {
            db.prepare_cached(
                "INSERT INTO lifeAccounts SELECT ?1 WHERE NOT EXISTS(
                    SELECT 1 FROM lifeCloudObjects WHERE id=?2 AND hash IS NULL
                 ) ON CONFLICT DO NOTHING",
            )
            .map_err(error)?
            .execute(params![name, Kind::Account.id(name)])
            .map_err(error)?;
        }
    }
    Ok(())
}

// 整条记录的修订供编辑与直连核对，账单域只使用去掉附件前就已确定的主账修订。
pub(super) fn revision(db: &Connection, row: &LifeEntry) -> Result<String> {
    let revision = required(&row.revision)?;
    Ok(db
        .prepare_cached(
            "SELECT ledgerRevision FROM lifeCloudBillRevisions WHERE entryId=? AND revision=?",
        )
        .map_err(error)?
        .query_row(params![row.id, revision], |r| r.get(0))
        .optional()
        .map_err(error)?
        .unwrap_or_else(|| revision.to_owned()))
}

pub(super) fn rememberRevision(db: &Connection, row: &LifeEntry, ledger: &str) -> Result<()> {
    let revision = required(&row.revision)?;
    if revision != ledger {
        db.execute(
            "INSERT INTO lifeCloudBillRevisions VALUES(?,?,?,NULL) ON CONFLICT(entryId)
             DO UPDATE SET revision=excluded.revision,ledgerRevision=excluded.ledgerRevision,retainedFrom=NULL",
            params![required(&row.id)?, revision, ledger],
        )
        .map_err(error)?;
    }
    Ok(())
}

// 仅传账单字段。旧收纳流程把整页 OCR 放在 body，随原件单独处理。
pub(super) fn entry(db: &Connection, id: &str) -> Result<Option<Vec<u8>>> {
    database::get(db, id)?
        .filter(|e| bill(&e.kind))
        .map(|row| encodeEntry(db, row))
        .transpose()
}

// 收纳缺少结构化标题时会拷贝原文首行，单行凭证可能因此把整页原文带入账单。
pub(super) fn projectTitle(title: &mut String, original: Option<&str>, kind: &str) {
    let Some(first) = original.and_then(|s| s.trim().lines().next()) else {
        return;
    };
    if title.trim() == first.chars().take(100).collect::<String>().trim() {
        *title = match kind {
            "income" => "收款",
            "refund" => "退款",
            "transfer" => "转账",
            _ => "支付",
        }
        .into();
    }
}

pub(super) fn encodeEntry(db: &Connection, mut row: LifeEntry) -> Result<Vec<u8>> {
    category::normalizeDirection(&mut row);
    required(&row.id)?;
    row.revision = Some(revision(db, &row)?);
    let (source, original) = attachment::textSource(db, &row)?;
    if source != BodySource::Note {
        projectTitle(&mut row.title, row.body.take().as_deref(), &row.kind);
    }
    projectTitle(&mut row.title, original.as_deref(), &row.kind);
    if let Some(peer) = &mut row.transfer_peer {
        projectTitle(&mut peer.title, peer.body.as_deref(), "income");
        peer.body = None;
        peer.asset_digest = None;
    }
    row.asset = None;
    row.address = None;
    row.latitude = None;
    row.longitude = None;
    row.accuracy = None;
    row.alert = None;
    row.until = None;
    row.code = None;
    row.link = None;
    row.target = None;
    encode(&row)
}

fn validateEntry(db: &Connection, row: &mut LifeEntry, item: &Item) -> Result<()> {
    let id = required(&row.id)?;
    required(&row.revision)?;
    if !bill(&row.kind)
        || Kind::Entry.id(id) != item.id
        || row.asset.is_some()
        || row.transfer_peer.as_ref().is_some_and(|peer| {
            peer.asset_digest.is_some() || peer.body.is_some()
        })
        || row.address.is_some()
        || row.code.is_some()
        || row.target.is_some()
        || row.link.is_some()
        || row.latitude.is_some()
        || row.longitude.is_some()
        || row.accuracy.is_some()
        || row.alert.is_some()
        || row.until.is_some()
        || row
            .anchor
            .is_some_and(|a| row.cycle.is_none() || a < 0 || a > row.at)
        || row
            .source
            .as_deref()
            .is_some_and(|s| s.len() > 80 || !text(s, 80))
        || row.image_digest.as_deref().is_some_and(|s| !hex(s))
        || row.receipt_issue.as_deref().is_some_and(|s| !text(s, 100))
        || !matches!(
            row.receipt_page.as_deref(),
            None | Some("wechatDetail" | "wechatResult" | "alipayDetail" | "alipayResult")
        )
        || row
            .refund_of
            .as_deref()
            .is_some_and(|original| row.kind != "refund" || original == id || !uuid(original))
        || row.body.as_deref().is_some_and(|s| s.contains('\0'))
        || row.title.contains('\0')
    {
        return Err(invalid());
    }
    if let Some(original) = &row.refund_of
        && database::get(db, original)?.is_some_and(|e| e.kind != "expense")
    {
        return Err(stale());
    }
    if let Some(key) = &row.category_id {
        let kind = match row.kind.as_str() {
            "refund" => "expense",
            "transfer" => row.direction.as_deref().ok_or_else(invalid)?,
            kind => kind,
        };
        let parent = if uuid(key) {
            let root = row
                .category
                .as_deref()
                .and_then(|name| category::primaryId(kind, name))
                .ok_or_else(invalid)?;
            let stored = db
                .query_row(
                    "SELECT parentId FROM lifeCategories WHERE id=?",
                    [key],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(error)?;
            if stored.as_deref().is_some_and(|id| id != root) || row.subcategory.is_none() {
                return Err(invalid());
            }
            root
        } else {
            if row.subcategory.is_some() {
                return Err(invalid());
            }
            key.as_str()
        };
        let root = category::root(parent).ok_or_else(invalid)?;
        if root.kind != kind
            || row
                .category
                .as_deref()
                .and_then(|name| category::primaryId(kind, name))
                != Some(parent)
        {
            return Err(invalid());
        }
    }
    validate(row)
}

pub(super) fn apply(db: &Connection, item: &Item, bytes: &[u8]) -> Result<()> {
    let mut row: LifeEntry = decode(bytes)?;
    validateEntry(db, &mut row, item)?;
    let id = required(&row.id)?.to_owned();
    let before = get(db, &id)?;
    if let Some(old) = &before {
        if old.revision == row.revision || revision(db, old)? == required(&row.revision)? {
            return if entry(db, &id)?.as_deref() == Some(bytes) {
                Ok(())
            } else {
                Err(stale())
            };
        }
        attachment::retain(db, old, &mut row)?;
    } else if db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM lifeDeleted WHERE id=?)",
            [&id],
            |r| r.get::<_, bool>(0),
        )
        .map_err(error)?
        && !index::knownDeletion(db, &item.id)?
    {
        // 旧快照墓碑没有类型，不能把任意旧生活记录复活成主账。
        return Err(stale());
    }
    // 账单域传入的正文仅作备注。原件迟到或本机已有票据标识时也不将它转发到附件域。
    let original = before.as_ref()
        .map(|old| attachment::original(db, old))
        .transpose()?
        .flatten();
    if row.body.is_some() {
        attachment::saveText(db, &row, BodySource::Note, original.as_deref())?;
    } else if let Some(old) = &before
        && attachment::textSource(db, old)?.0 == BodySource::Unknown
    {
        row.body.clone_from(&old.body);
        attachment::saveText(db, &row, BodySource::Unknown, original.as_deref())?;
    } else {
        row.body = original;
        attachment::saveText(db, &row, BodySource::Ocr, None)?;
    }
    // 主账先到时，标记沿用旧原件的合成版本。直连核对到旧基线后可由真实编辑端补齐。
    let incomingRevision = row.revision.clone();
    attachment::revise(db, &mut row)?;
    if row.revision != incomingRevision && let Some(old) = &before {
        db.execute(
            "UPDATE lifeCloudBillRevisions SET retainedFrom=? WHERE entryId=? AND revision=?",
            params![old.revision, id, row.revision],
        ).map_err(error)?;
    }
    database::invalidateUndo(db, &id, before.as_ref(), Some(&row))?;
    category::feedback(db, before.as_ref(), Some(&row), category::Feedback::Update)?;
    // 设备直连和云端共用同一套主账冲突索引，保留双方原始修订。
    database::restore(db, &row)
}

pub(super) fn remove(db: &Connection, id: &str, revision: &str) -> Result<()> {
    let old = get(db, id)?.ok_or_else(stale)?;
    if old.revision.as_deref() == Some(revision) {
        return Err(stale());
    }
    database::invalidateUndo(db, id, Some(&old), None)?;
    category::feedback(db, Some(&old), None, category::Feedback::Update)?;
    // 设备直连的删除修订只接受规范 UUID，云端允许额外的摘要修订。
    let version = if uuid(revision) {
        revision.to_owned()
    } else {
        newId()
    };
    // 账单与原件独立授权。原账删除后，附件仍等待自己的关联修订或墓碑。
    let link = attachment::detached(db, &old)?;
    database::remove(db, id, &version)?;
    if let Some((link, ready)) = link {
        attachment::queue(db, &link, ready, None)?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Choice {
    pub entryId: String,
    pub walletId: String,
    pub choice: String,
}

pub(super) fn choice(db: &Connection, key: &str) -> Result<Option<Vec<u8>>> {
    let (entryId, walletId) = key.split_once(':').ok_or_else(invalid)?;
    let value = db
        .query_row(
            "SELECT choice FROM lifeCloudChoices WHERE entryId=?1 AND walletId=?2
         UNION ALL SELECT choice FROM lifeWalletLinks WHERE entryId=?1 AND walletId=?2 AND choice<>'auto'",
            [entryId, walletId],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(error)?;
    value
        .map(|choice| {
            encode(&Choice {
                entryId: entryId.to_owned(),
                walletId: walletId.to_owned(),
                choice,
            })
        })
        .transpose()
}

fn select(db: &Connection, entryId: &str, walletId: &str, choice: &str) -> Result<bool> {
    let Some(row) = get(db, entryId)? else {
        return Ok(false);
    };
    if row.refund_of.is_some() {
        return Err(invalid());
    }
    let revision = db
        .query_row(
            "SELECT json_extract(definition,'$.revision') FROM lifeWallets WHERE id=?",
            [walletId],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(error)?;
    let Some(revision) = revision else {
        return Ok(false);
    };
    if row.pending == Some(true) || row.conflict == Some(true) || database::linked(db, entryId)? {
        return Ok(false);
    }
    let value = LifeWalletChoice {
        wallet_id: walletId.to_owned(),
        revision,
        choice: choice.to_owned(),
    };
    wallet::applyChoices(db, &row, &[value], true)?;
    Ok(true)
}

pub(super) fn applyChoice(db: &Connection, item: &Item, bytes: &[u8]) -> Result<()> {
    let link: Choice = decode(bytes)?;
    if !uuid(&link.entryId)
        || !uuid(&link.walletId)
        || !matches!(link.choice.as_str(), "include" | "exclude")
        || Kind::Choice.id(&format!("{}:{}", link.entryId, link.walletId)) != item.id
    {
        return Err(invalid());
    }
    if select(db, &link.entryId, &link.walletId, &link.choice)? {
        db.execute(
            "DELETE FROM lifeCloudChoices WHERE entryId=? AND walletId=?",
            params![link.entryId, link.walletId],
        )
        .map_err(error)?;
    } else {
        db.execute(
            "INSERT INTO lifeCloudChoices VALUES(?,?,?) ON CONFLICT(entryId,walletId)
             DO UPDATE SET choice=excluded.choice",
            params![link.entryId, link.walletId, link.choice],
        )
        .map_err(error)?;
    }
    Ok(())
}

pub(super) fn removeChoice(db: &Connection, key: &str) -> Result<()> {
    let (entryId, walletId) = key.split_once(':').ok_or_else(invalid)?;
    db.execute(
        "DELETE FROM lifeCloudChoices WHERE entryId=? AND walletId=?",
        [entryId, walletId],
    )
    .map_err(error)?;
    if !select(db, entryId, walletId, "auto")? {
        db.execute(
            "DELETE FROM lifeWalletLinks WHERE entryId=? AND walletId=? AND choice<>'auto'",
            [entryId, walletId],
        )
        .map_err(error)?;
        db.execute(
            "DELETE FROM lifeWalletUndo WHERE entryId=? AND walletId=?",
            [entryId, walletId],
        )
        .map_err(error)?;
    }
    Ok(())
}

pub(super) fn restoreChoices(
    db: &Connection,
    entry: Option<&str>,
    wallet: Option<&str>,
) -> Result<()> {
    let sql = if entry.is_some() {
        "SELECT entryId,walletId,choice FROM lifeCloudChoices WHERE entryId=?"
    } else {
        "SELECT entryId,walletId,choice FROM lifeCloudChoices WHERE walletId=?"
    };
    let mut stmt = db.prepare_cached(sql).map_err(error)?;
    let rows = stmt
        .query_map([entry.or(wallet)], |r| {
            Ok(Choice {
                entryId: r.get(0)?,
                walletId: r.get(1)?,
                choice: r.get(2)?,
            })
        })
        .map_err(error)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(error)?;
    for row in rows {
        if select(db, &row.entryId, &row.walletId, &row.choice)? {
            db.execute(
                "DELETE FROM lifeCloudChoices WHERE entryId=? AND walletId=?",
                params![row.entryId, row.walletId],
            )
            .map_err(error)?;
        }
    }
    Ok(())
}
