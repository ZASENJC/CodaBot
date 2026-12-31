//! 冲突页只给出当前授权下的摘要。选择凭据绑定本次登录、授权代次和两侧快照。
//! iCloud 只列类别和字节数，直连在两台自己的设备之间，列出规则名称和要点供本人比较。
use super::{
    Channel, Item, Request, Result, State, TurnError, cloudData, database::error, enabled, hash,
    invalidated, merge, now, storage, transaction,
};
use coda_contracts::{
    LifeCloudConflict, LifeCloudConflictPage, LifeCloudSettings, LifeCloudVersion,
};
use coda_core::storage::ScopedFiles;
use rusqlite::{Connection, Row, params};
use serde_json::Value;

const pageSize: i64 = 12;

// 单笔钱包选择（类型 6）须同时授权主账和钱包。计数与分页在同一筛选后执行。
const visible: &str = "owner=?1 AND (
    (scope='preferences' AND ?2) OR (scope='wallets' AND ?3) OR
    (scope='entries' AND ?4 AND (?3 OR substr(id,1,1)='5')) OR
    (scope='attachments' AND ?5))";

pub(super) fn count(db: &Connection, state: &State) -> Result<i64> {
    if state.owner.is_empty() || enabled(&state.settings).next().is_none() {
        return Ok(0);
    }
    let settings = &state.settings;
    db.query_row(
        &format!("SELECT count(*) FROM lifeCloudConflicts WHERE {visible}"),
        params![state.owner, settings.preferences, settings.wallets, settings.entries, settings.attachments],
        |row| row.get(0),
    )
    .map_err(error)
}

/// 直连据此让对端暂停同一批规则，只含双方仍在同步的类别。
pub(super) fn identifiers(
    db: &Connection,
    owner: &str,
    settings: &LifeCloudSettings,
) -> Result<Vec<String>> {
    db.prepare(&format!("SELECT id FROM lifeCloudConflicts WHERE {visible} ORDER BY id"))
        .map_err(error)?
        .query_map(
            params![owner, settings.preferences, settings.wallets, settings.entries, settings.attachments],
            |row| row.get(0),
        )
        .map_err(error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(error)
}

/// 直连停下一类内容后没有入口处理它的冲突，恢复被它暂停的规则。重新开启时从头核对。
pub(super) fn abandon(db: &Connection, owner: &str, scope: &str) -> Result<()> {
    let ids: Vec<String> = db
        .prepare("SELECT id FROM lifeCloudConflicts WHERE owner=? AND scope=?")
        .map_err(error)?
        .query_map([owner, scope], |row| row.get(0))
        .map_err(error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(error)?;
    for id in ids {
        cloudData::conflict(db, owner, scope, &id, false)?;
    }
    for table in ["lifeCloudConflicts", "lifeCloudVersions"] {
        db.execute(
            &format!("DELETE FROM {table} WHERE owner=? AND scope=?"),
            [owner, scope],
        )
        .map_err(error)?;
    }
    Ok(())
}

fn stale() -> TurnError {
    TurnError::busy("冲突版本已变化，请重新同步后核对两端版本")
}

struct Conflict {
    view: LifeCloudConflict,
    local: Item,
    remote: Item,
    serial: i64,
}

fn version(row: &Row<'_>, id: &str, revision: usize, length: usize) -> Result<Item> {
    let size: Option<i64> = row.get(length).map_err(error)?;
    Ok(Item {
        id: id.to_owned(),
        revision: row.get(revision).map_err(error)?,
        deleted: size.is_none(),
        size: size.unwrap_or_default(),
        details: Vec::new(),
    })
}

// 仅把已知枚举映射为固定文案。自由文本、金额、账户和附件信息不参与摘要。
fn hint(bytes: Option<&[u8]>) -> Option<&'static str> {
    let value: Value = serde_json::from_slice(bytes?).ok()?;
    let kind = value.get("kind").or_else(|| value.get("direction"));
    match kind.and_then(Value::as_str) {
        Some("expense") => Some("支出"),
        Some("income") => Some("收入"),
        Some("transfer") => Some("转账"),
        Some("refund") => Some("退款"),
        _ => Some(if value.get("enabled")?.as_bool()? {
            "设为启用"
        } else {
            "设为停用"
        }),
    }
}

fn describe(state: &State, item: &Item, content: Option<&[u8]>) -> Result<LifeCloudVersion> {
    let tag = hash(&(&state.generation, item))?;
    let description = if item.deleted {
        "已删除".to_owned()
    } else {
        let label = hint(content)
            .map(|text| format!("{text} · "))
            .unwrap_or_default();
        format!("{label}{} 字节", item.size)
    };
    Ok(LifeCloudVersion {
        summary: format!("{description} · 版本 {}", &tag[..8]),
        deleted: item.deleted,
    })
}

fn load(db: &Connection, state: &State, offset: i64) -> Result<Vec<Conflict>> {
    if state.owner.is_empty()
        || state.pausedUntil > now()
        || enabled(&state.settings).next().is_none()
    {
        return Err(invalidated());
    }
    let serial = storage::serial(db)?;
    let settings = &state.settings;
    // 附件只取长度，NULL 表示墓碑。
    let mut stmt = db
        .prepare(
            &format!("select scope,id,localRevision,remoteRevision,length(localContent),length(remoteContent),
                case when scope!='attachments' then localContent end,
                case when scope!='attachments' then remoteContent end
             from lifeCloudConflicts where {visible}
             order by scope,id limit ?6 offset ?7"),
        )
        .map_err(error)?;
    let mut rows = stmt
        .query(params![
            state.owner,
            settings.preferences,
            settings.wallets,
            settings.entries,
            settings.attachments,
            pageSize,
            offset,
        ])
        .map_err(error)?;
    let mut conflicts = Vec::new();
    while let Some(row) = rows.next().map_err(error)? {
        let scope: String = row.get(0).map_err(error)?;
        let id: String = row.get(1).map_err(error)?;
        if !cloudData::accepts(settings, &scope, &id) {
            return Err(invalidated());
        }
        let local = version(row, &id, 2, 4)?;
        let remote = version(row, &id, 3, 5)?;
        local.validate(&scope)?;
        remote.validate(&scope)?;
        let token = hash(&(
            &state.owner,
            &state.session,
            &state.generation,
            settings,
            serial,
            &scope,
            &local,
            &remote,
        ))?;
        let localBytes = row.get_ref(6).map_err(error)?.as_blob().ok();
        let remoteBytes = row.get_ref(7).map_err(error)?.as_blob().ok();
        let view = if settings.provider == super::direct::provider {
            let outline = |item: &Item, content: Option<&[u8]>| -> Result<LifeCloudVersion> {
                let text = content.map(|bytes| cloudData::outline(db, &id, bytes)).transpose()?;
                Ok(LifeCloudVersion {
                    summary: text.map_or_else(|| "已删除".to_owned(), |(_, summary)| summary),
                    deleted: item.deleted,
                })
            };
            let title = localBytes
                .or(remoteBytes)
                .map(|bytes| cloudData::outline(db, &id, bytes))
                .transpose()?;
            LifeCloudConflict {
                scope,
                reference: title.map_or_else(String::new, |(title, _)| title),
                token,
                local: outline(&local, localBytes)?,
                remote: outline(&remote, remoteBytes)?,
            }
        } else {
            let reference = hash(&(&state.generation, &scope, &id))?;
            LifeCloudConflict {
                scope,
                reference: reference[..8].to_owned(),
                token,
                local: describe(state, &local, localBytes)?,
                remote: describe(state, &remote, remoteBytes)?,
            }
        };
        conflicts.push(Conflict {
            view,
            local,
            remote,
            serial,
        });
    }
    Ok(conflicts)
}

pub(super) fn page(
    db: &Connection,
    state: &State,
    count: i64,
    offset: i64,
) -> Result<LifeCloudConflictPage> {
    let offset = offset.min(count - 1) / pageSize * pageSize;
    let items = load(db, state, offset)?
        .into_iter()
        .map(|row| row.view)
        .collect();
    Ok(LifeCloudConflictPage {
        offset,
        page_size: pageSize,
        items,
    })
}

/// 直连两侧副本都在本机，选择当场生效。保留本机时以对端版本作基线，下次同步把本机版本写过去。
pub(super) fn settle(
    db: &Connection,
    files: &ScopedFiles,
    state: &State,
    offset: i64,
    token: &str,
    keepLocal: bool,
) -> Result<()> {
    let conflict = load(db, state, offset)?
        .into_iter()
        .find(|row| row.view.token == token)
        .ok_or_else(stale)?;
    let scope = &conflict.view.scope;
    let settings = &state.settings;
    let (localBytes, remoteBytes): (Option<Vec<u8>>, Option<Vec<u8>>) = db
        .query_row(
            "select localContent,remoteContent from lifeCloudConflicts where owner=? and scope=? and id=?",
            params![state.owner, scope, conflict.local.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(error)?;
    if cloudData::read(db, files, settings, scope, &conflict.local)? != localBytes {
        return Err(stale());
    }
    merge::confirm(db, &state.channel, &state.owner, scope, &conflict.remote, &conflict.remote)?;
    if keepLocal {
        return Ok(());
    }
    cloudData::apply(db, files, settings, scope, &conflict.remote, remoteBytes.as_deref())?;
    if cloudData::read(db, files, settings, scope, &conflict.remote)? != remoteBytes {
        return Err(stale());
    }
    Ok(())
}

impl Conflict {
    fn projected(
        &self,
        db: &Connection,
        files: &ScopedFiles,
        channel: &Channel,
        expected: &Item,
    ) -> Result<Option<Vec<u8>>> {
        let scope = &self.view.scope;
        cloudData::read(db, files, &channel.settings, scope, expected)
    }

    /// 以当前授权重新投影，防止把冲突出现后才改过的记录当作旧副本覆盖或上传。
    fn checkLocal(
        &self,
        db: &Connection,
        files: &ScopedFiles,
        channel: &Channel,
        remoteBytes: Option<&[u8]>,
    ) -> Result<Option<Vec<u8>>> {
        merge::verify(db, channel, self.serial)?;
        let localBytes = self.projected(db, files, channel, &self.local)?;
        let unchanged: bool = db
            .query_row(
                "select exists(select 1 from lifeCloudConflicts
                 where owner=? and scope=? and id=? and localRevision=? and remoteRevision=?
                 and localContent is ? and remoteContent is ?)",
                params![
                    channel.owner,
                    self.view.scope,
                    self.local.id,
                    self.local.revision,
                    self.remote.revision,
                    localBytes.as_deref(),
                    remoteBytes,
                ],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !unchanged {
            return Err(stale());
        }
        channel.check()?;
        Ok(localBytes)
    }
}

pub(super) async fn resolve(
    channel: &Channel,
    request: Request,
    offset: i64,
    token: String,
    keepLocal: bool,
) -> Result<()> {
    let current = channel.clone();
    let pending = request.clone();
    let selected = transaction(channel, move |db, _| {
        let state = current.expect(db)?;
        current.check()?;
        if pending.replay(db)? {
            return Ok(None);
        }
        let conflict = load(db, &state, offset)?
            .into_iter()
            .find(|row| row.view.token == token)
            .ok_or_else(stale)?;
        Ok(Some(conflict))
    })
    .await?;
    let Some(conflict) = selected else {
        return Ok(());
    };
    let remoteBytes = channel.read(&conflict.view.scope, &conflict.remote).await?;
    channel.confirm().await?;
    let (conflict, remoteBytes, remote) = if keepLocal {
        let current = channel.clone();
        let (conflict, remoteBytes, localBytes) =
            transaction(channel, move |db, files| {
                let bytes = conflict.checkLocal(db, files, &current, remoteBytes.as_deref())?;
                Ok((conflict, remoteBytes, bytes))
            })
            .await?;
        let sent = channel
            .put(
                &conflict.view.scope,
                &conflict.local,
                Some(&conflict.remote),
                localBytes.as_deref(),
            )
            .await?
            .ok_or_else(stale)?;
        channel.confirm().await?;
        (conflict, remoteBytes, sent)
    } else {
        let remote = conflict.remote.clone();
        (conflict, remoteBytes, remote)
    };
    storage::write(channel, move |db, files, current| {
        // 上传期间仍允许本机编辑。回执只确认本人看过的那一对版本。
        conflict.checkLocal(db, files, current, remoteBytes.as_deref())?;
        let scope = &conflict.view.scope;
        let chosen = if keepLocal {
            &conflict.local
        } else {
            &conflict.remote
        };
        // 同一写事务内解除暂停，保证应用新版规则时业务层可按已选择的规则重算。
        merge::confirm(db, &current.slot, &current.owner, scope, chosen, &remote)?;
        if !keepLocal {
            cloudData::apply(
                db,
                files,
                &current.settings,
                scope,
                chosen,
                remoteBytes.as_deref(),
            )?;
            if conflict.projected(db, files, current, chosen)? != remoteBytes {
                return Err(stale());
            }
        }
        request.remember(db)?;
        current.check()
    })
    .await?;
    super::super::remindersChanged.notify_one();
    super::wake.notify_one();
    Ok(())
}
