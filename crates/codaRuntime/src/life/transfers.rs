//! 本人逐笔核对两条待确认流水。候选仅供选择，合并在调用方的写事务里重新核对。
use super::{
    Access, LifeCommand, LifeEntry, Result, TurnError,
    category::{self, normalize, valid},
    database, receipt,
};
use coda_contracts::{LifeAsset, LifeTransferPeer};
use rusqlite::{Connection, params};
use uuid::Uuid;

const transferWindow: i64 = 86_400_000;

fn validId(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|value| value.to_string() == id)
}

fn hasTransaction(row: &LifeEntry) -> bool {
    row.channel.as_deref().is_some_and(|s| valid(s, 100))
        && row.transaction_id.as_deref().is_some_and(|s| valid(s, 200))
}

pub(super) fn checkPage(access: Access) -> Result<()> {
    if access != Access::Page {
        return Err(TurnError::forbidden("请由本人在生活页面核对两侧流水"));
    }
    Ok(())
}

fn pendingSide(row: &LifeEntry) -> Result<&'static str> {
    if row.pending != Some(true)
        || row.conflict == Some(true)
        || row.transfer_peer.is_some()
        || row.destination.is_some()
        || row.cycle.is_some()
        || !row.id.as_deref().is_some_and(validId)
        || !row.revision.as_deref().is_some_and(validId)
    {
        return Err(TurnError::busy("请选择两笔独立、无冲突且待确认的单次流水"));
    }
    if !matches!(row.cents, Some(1..=999_999_999_999))
        || !(1..=4_102_444_799_999).contains(&row.at)
        || !hasTransaction(row)
    {
        return Err(TurnError::bad(
            "请先核实金额、时间、渠道和流水号，保存为待确认",
        ));
    }
    match (row.kind.as_str(), row.direction.as_deref()) {
        ("income", None | Some("income")) | ("transfer", Some("income")) => Ok("income"),
        ("expense", None | Some("expense")) | ("transfer", Some("expense")) => Ok("expense"),
        _ => Err(TurnError::bad("请先核实本笔的转入或转出方向")),
    }
}

pub(super) fn candidates(db: &Connection, id: &str) -> Result<Vec<LifeEntry>> {
    if !validId(id) || database::linked(db, id)? {
        return Err(TurnError::bad("请选择要核对的待确认流水"));
    }
    let original = database::visible(db, id)?
        .filter(|row| row.id.as_deref() == Some(id))
        .ok_or_else(stale)?;
    let direction = pendingSide(&original)?;
    let mut stmt = db
        .prepare(
            "select entry from lifeEntries
             where pending=1 and conflict=0 and at between ?1 and ?2 and cents=?3 and id<>?4
               and kind in ('income','expense','transfer') and cycle is null and transactionKey is not null
               and not exists(select 1 from lifeEntries owner where owner.peerId=lifeEntries.id)
             order by abs(at-?5),id",
        )
        .map_err(database::error)?;
    let at = original.at;
    let rows = stmt
        .query_map(
            params![
                at - transferWindow,
                at + transferWindow,
                original.cents,
                id,
                at
            ],
            |row| database::decode(row.get(0)?),
        )
        .map_err(database::error)?;
    let mut choices = Vec::new();
    for row in rows {
        let mut row = row.map_err(database::error)?;
        if !pendingSide(&row).is_ok_and(|side| side != direction) {
            continue;
        }
        // ACT: 沿用本机列表单页 1000 条的上限。超出时须先给两端选择器接入分页。
        if choices.len() == 1000 {
            return Err(TurnError::bad(
                "同额候选超过 1000 笔，请先分批核对待确认记录",
            ));
        }
        // 选择器只展示流水摘要。合并始终从库中取回双方原文。
        row.body = None;
        choices.push(row);
    }
    Ok(choices)
}

// 与普通账单共用同一渠道规范化和交易键算法。
pub(super) fn peerKey(peer: &LifeTransferPeer) -> String {
    category::channelKey(Some(&peer.channel), &peer.transaction_id)
}

pub(super) fn sameTransaction(row: &LifeEntry) -> bool {
    row.transfer_peer
        .as_ref()
        .is_some_and(|peer| category::transactionKey(row) == Some(peerKey(peer)))
}

// 同步收到的合并账也需要核对关联结构。原件始终挂在主账的 asset 上。
pub(super) fn validate(row: &LifeEntry) -> Result<()> {
    let Some(peer) = &row.transfer_peer else {
        return Ok(());
    };
    if !row.id.as_deref().is_some_and(validId)
        || !row.revision.as_deref().is_some_and(validId)
        || row.id.as_ref() == Some(&peer.id)
    {
        return Err(TurnError::bad("本人互转的流水关联无效"));
    }
    validatePair(row, peer, true)?;
    validateReceipt(row, peer)
}

pub(super) fn validateDetails(row: &LifeEntry, peer: &LifeTransferPeer) -> Result<()> {
    validatePair(row, peer, false)?;
    validateReceipt(row, peer)
}

fn validateReceipt(row: &LifeEntry, peer: &LifeTransferPeer) -> Result<()> {
    // 转入原账在合并前是待确认流水。即使未保留原图，也要按该状态核对截图来源。
    let incoming = incoming(peer.clone(), row.asset.as_ref())?;
    receipt::validate(&incoming)
}

fn validatePair(row: &LifeEntry, peer: &LifeTransferPeer, stored: bool) -> Result<()> {
    if row.kind != "transfer"
        || row.purpose.as_deref() != Some("本人互转")
        || row.direction.as_deref() != Some("expense")
        || row.pending == Some(true)
        || row.cycle.is_some()
        || !validId(&peer.id)
        || !validId(&peer.revision)
    {
        return Err(TurnError::bad("本人互转的流水关联无效"));
    }
    if row.cents != Some(peer.cents)
        || !(1..=999_999_999_999).contains(&peer.cents)
        || !(1..=4_102_444_799_999).contains(&peer.at)
        || !(1..=4_102_444_799_999).contains(&row.at)
        || row.at.abs_diff(peer.at) > transferWindow as u64
    {
        return Err(TurnError::bad("两侧流水须金额相同且时间相差不超过 24 小时"));
    }
    let account = row.account.as_deref().unwrap_or_default();
    if !valid(account, 100)
        || !valid(&peer.account, 100)
        || row.destination.as_ref() != Some(&peer.account)
        || normalize(account) == normalize(&peer.account)
    {
        return Err(TurnError::bad("请核实两个不同的本人账户"));
    }
    if !hasTransaction(row)
        || !valid(&peer.channel, 100)
        || !valid(&peer.transaction_id, 200)
        || row.image_digest.is_some() && row.image_digest == peer.image_digest
    {
        return Err(TurnError::bad("请核对两侧各自的渠道和交易流水号"));
    }
    if category::transactionKey(row) == Some(peerKey(peer)) {
        // 早期 wechat、weixin 各有独立键。已存的跨别名配对只保留为冲突，禁止新配对或导入。
        let from = normalize(row.channel.as_deref().unwrap_or_default());
        let to = normalize(&peer.channel);
        if !stored
            || from == to
            || ![from.as_str(), to.as_str()]
                .iter()
                .any(|s| matches!(*s, "wechat" | "weixin"))
        {
            return Err(TurnError::bad("请核对两侧各自的渠道和交易流水号"));
        }
    }
    if !valid(&peer.title, 300)
        || peer
            .source
            .as_ref()
            .is_some_and(|s| s.len() > 80 || s.chars().any(char::is_control))
        || peer.body.as_ref().is_some_and(|s| s.len() > 64 * 1024)
        || peer.tags.len() > 32
        || peer
            .tags
            .iter()
            .chain(peer.group.iter())
            .chain(peer.merchant.iter())
            .chain(peer.counterparty.iter())
            .chain(peer.purpose.iter())
            .any(|s| !valid(s, 100))
    {
        return Err(TurnError::bad("请核对关联流水的来源、原文和附件"));
    }
    Ok(())
}

fn stale() -> TurnError {
    TurnError::busy("流水已变化，请刷新后重新核对两笔账单")
}

pub(super) fn incoming(peer: LifeTransferPeer, asset: Option<&LifeAsset>) -> Result<LifeEntry> {
    let mut entry = super::capture::base("transfer", &peer.title, peer.at)?;
    entry.direction = Some("income".into());
    entry.account = Some(peer.account);
    entry.cents = Some(peer.cents);
    entry.channel = Some(peer.channel);
    entry.transaction_id = Some(peer.transaction_id);
    entry.source = peer.source;
    entry.image_digest = peer.image_digest;
    entry.receipt_page = peer.receipt_page;
    entry.receipt_issue = peer.receipt_issue;
    if let Some(digest) = peer.asset_digest {
        entry.asset = Some(
            asset
                .filter(|a| a.digest == digest)
                .ok_or_else(|| TurnError::bad("请核对转入流水的附件来源"))?
                .clone(),
        );
    }
    entry.body = peer.body;
    entry.tags = peer.tags;
    entry.merchant = peer.merchant;
    entry.counterparty = peer.counterparty;
    entry.purpose = peer.purpose;
    entry.group = peer.group;
    entry.pending = Some(true);
    Ok(entry)
}

// 返回主账和待移除的转入原账，保留原修订供统一写入、撤销和请求去重。
pub(super) fn merge(
    db: &Connection,
    command: &LifeCommand,
    access: Access,
) -> Result<(LifeEntry, LifeEntry)> {
    checkPage(access)?;
    let [draft] = command.items.as_slice() else {
        return Err(TurnError::bad("请逐笔确认本人互转"));
    };
    if command.action != "save"
        || command.confirmed != Some(true)
        || command.remember == Some(true)
        || command.origin.is_some()
        || command.upload.is_some()
        || command.transfer_for.is_some()
        || draft.conflict == Some(true)
    {
        return Err(TurnError::bad("请单独确认两侧流水和本人账户"));
    }
    let peer = draft.transfer_peer.as_ref().ok_or_else(stale)?;
    // 两端选择器只提交流水摘要。完整凭证从两侧原账补齐后再校验。
    validatePair(draft, peer, false)?;
    let id = draft.id.as_deref().ok_or_else(stale)?;
    let mut outgoing = database::visible(db, id)?.ok_or_else(stale)?;
    let incoming = database::visible(db, &peer.id)?.ok_or_else(stale)?;
    if database::linked(db, id)? || database::linked(db, &peer.id)? {
        return Err(stale());
    }
    if pendingSide(&outgoing)? != "expense" || pendingSide(&incoming)? != "income" {
        return Err(TurnError::bad("请按转出、转入方向核对两侧流水"));
    }
    if outgoing.id != draft.id
        || outgoing.revision != draft.revision
        || outgoing.at != draft.at
        || outgoing.cents != draft.cents
        || outgoing.title != draft.title
        || outgoing.source != draft.source
        || outgoing.channel != draft.channel
        || outgoing.transaction_id != draft.transaction_id
        || incoming.id.as_ref() != Some(&peer.id)
        || incoming.revision.as_ref() != Some(&peer.revision)
        || incoming.at != peer.at
        || incoming.cents != Some(peer.cents)
        || incoming.title != peer.title
        || incoming.source != peer.source
        || incoming.channel.as_ref() != Some(&peer.channel)
        || incoming.transaction_id.as_ref() != Some(&peer.transaction_id)
        || peer.image_digest.is_some() && peer.image_digest != incoming.image_digest
        || peer.receipt_page.is_some() && peer.receipt_page != incoming.receipt_page
        || peer.receipt_issue.is_some() && peer.receipt_issue != incoming.receipt_issue
        || peer.asset_digest.is_some()
            && peer.asset_digest.as_ref() != incoming.asset.as_ref().map(|asset| &asset.digest)
    {
        return Err(stale());
    }
    let account = draft.account.as_deref().ok_or_else(stale)?.trim();
    if outgoing
        .account
        .as_deref()
        .is_some_and(|s| s.trim() != account)
        || incoming
            .account
            .as_deref()
            .is_some_and(|s| s.trim() != peer.account.trim())
    {
        return Err(TurnError::bad("本人账户与原流水不符，请先单独核实原账"));
    }
    let different =
        |left: Option<&str>, right: Option<&str>| left.zip(right).is_some_and(|(a, b)| a != b);
    if different(
        outgoing.asset.as_ref().map(|asset| asset.digest.as_str()),
        incoming.asset.as_ref().map(|asset| asset.digest.as_str()),
    ) || different(outgoing.link.as_deref(), incoming.link.as_deref())
        || different(outgoing.address.as_deref(), incoming.address.as_deref())
    {
        return Err(TurnError::busy(
            "两笔账单附有不同原件、链接或地址，请保留两笔流水",
        ));
    }
    outgoing.kind = "transfer".into();
    outgoing.pending = None;
    outgoing.direction = Some("expense".into());
    outgoing.purpose = Some("本人互转".into());
    outgoing.category = None;
    outgoing.category_id = None;
    outgoing.subcategory = None;
    outgoing.account = Some(account.to_owned());
    outgoing.destination = Some(peer.account.trim().to_owned());
    outgoing.asset = outgoing.asset.or_else(|| incoming.asset.clone());
    outgoing.link = outgoing.link.or_else(|| incoming.link.clone());
    outgoing.address = outgoing.address.or_else(|| incoming.address.clone());
    outgoing.transfer_peer = Some(LifeTransferPeer {
        id: peer.id.clone(),
        revision: peer.revision.clone(),
        title: incoming.title.clone(),
        at: incoming.at,
        cents: peer.cents,
        account: peer.account.trim().to_owned(),
        channel: peer.channel.clone(),
        transaction_id: peer.transaction_id.clone(),
        source: incoming.source.clone(),
        body: incoming.body.clone(),
        tags: incoming.tags.clone(),
        group: incoming.group.clone(),
        merchant: incoming.merchant.clone(),
        counterparty: incoming.counterparty.clone(),
        purpose: incoming.purpose.clone(),
        asset_digest: incoming.asset.as_ref().map(|asset| asset.digest.clone()),
        image_digest: incoming.image_digest.clone(),
        receipt_page: incoming.receipt_page.clone(),
        receipt_issue: incoming.receipt_issue.clone(),
    });
    validate(&outgoing)?;
    Ok((outgoing, incoming))
}
