//! 设备直连共用云同步的合并器和冲突处理。手机负责合并，电脑只按当前修订应答读取和条件写入。
//! 是否允许由直连许可决定，这里只登记同步范围、基线归属和进度。账单、备忘与原件走记录交换。
use super::{
    Account, Channel, Host, Item, Request, Result, State, TurnError, cloudData, conflicts, enabled,
    hash, invalidated, merge, newId, response, running, storage,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{LifeCloudSettings, LifeCommand, LifePeer, LifeResult};
use coda_core::storage::ScopedFiles;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, time::Duration};
use tokio::sync::mpsc;

pub(crate) use super::channel::Call;

pub(in crate::life) const provider: &str = "direct";
const pageSize: usize = 256;

pub(in crate::life) fn channel(peer: &str) -> String {
    format!("direct:{peer}")
}

fn load(db: &Connection, peer: &str) -> Result<State> {
    let state = State::load(db, &channel(peer))?;
    if state.generation.is_empty() {
        return Err(invalidated());
    }
    Ok(state)
}

/// 开启或重新开启时从头核对双方内容，不沿用上次的基线。
pub(in crate::life) fn enable(db: &Connection, peer: &str) -> Result<()> {
    withdraw(db, peer)?;
    let mut state = State::off(&channel(peer));
    state.generation = newId();
    state.owner = hash(&(provider, peer))?;
    state.settings = LifeCloudSettings {
        provider: provider.into(),
        preferences: true,
        wallets: true,
        entries: true,
        attachments: false,
    };
    state.store(db)
}

/// 停止直连后不再有机会处理冲突，恢复被暂停的规则，以本机版本为准。
pub(in crate::life) fn withdraw(db: &Connection, peer: &str) -> Result<()> {
    let slot = channel(peer);
    let state = State::load(db, &slot)?;
    if state.generation.is_empty() {
        return Ok(());
    }
    if cloudData::hold(db, &state.owner, &[])? {
        storage::touch(db, Some(&slot))?;
    }
    storage::forget(db, &state.owner)?;
    db.execute("delete from lifeSyncState where channel=?", [slot])
        .map_err(super::database::error)?;
    Ok(())
}

/// 随索引交给对端的直连状态。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Offer {
    /// 本端仍在同步的配置类别。清空本机偏好后，固定偏好会单独停下。
    pub scopes: Vec<String>,
    /// 本端按对端清单暂停的冲突数。
    pub held: i64,
}

pub(in crate::life) fn offer(db: &Connection, peer: &str) -> Result<Offer> {
    let state = load(db, peer)?;
    Ok(Offer {
        scopes: enabled(&state.settings).map(str::to_owned).collect(),
        held: state.held,
    })
}

/// 各台设备待本人选择的冲突数。电脑显示的是手机送来的清单数。
pub(in crate::life) fn waiting(data: &Path, devices: &[LifePeer]) -> Result<BTreeMap<String, i64>> {
    let (db, _access) = crate::memory::personalConnection(data).map_err(|_| super::serviceError())?;
    let mut counts = BTreeMap::new();
    for device in devices {
        let state = State::load(&db, &channel(&device.id))?;
        let count = state.conflicts(&db)?.max(state.held);
        if count > 0 {
            counts.insert(device.id.clone(), count);
        }
    }
    Ok(counts)
}

/// 只读动作用只读事务打开生活库。
pub(in crate::life) fn reading(request: &Value) -> bool {
    matches!(
        request["action"].as_str(),
        Some("list" | "read" | "metadata")
    )
}

/// 对端一次写入在本机造成的变化。引出其他变化时，对端还要再来取一次。
#[derive(PartialEq)]
pub(in crate::life) enum Effect {
    None,
    Applied,
    Derived,
}

/// 应答对端的一次配置请求。写入以当前修订为条件，与调用者共用事务。
pub(in crate::life) fn serve(
    db: &Connection,
    files: &ScopedFiles,
    peer: &str,
    request: &Value,
) -> Result<(Value, Effect)> {
    let malformed = || TurnError::bad("设备同步请求无效");
    let mut state = load(db, peer)?;
    let text = |name: &str| request.get(name).and_then(Value::as_str);
    let action = text("action").ok_or_else(malformed)?;
    if action == "hold" {
        let ids: Vec<String> =
            serde_json::from_value(request["ids"].clone()).map_err(|_| malformed())?;
        if ids.iter().any(|id| !cloudData::hex(id)) {
            return Err(malformed());
        }
        let changed = cloudData::hold(db, &state.owner, &ids)?;
        state.held = ids.len() as i64;
        state.store(db)?;
        return Ok((json!({}), if changed { Effect::Applied } else { Effect::None }));
    }
    let scope = text("scope").ok_or_else(malformed)?;
    if !enabled(&state.settings).any(|active| active == scope) {
        return Err(TurnError::busy("对端已停止同步这类内容"));
    }
    if action == "list" {
        let last = text("cursor").unwrap_or_default();
        let mut items = cloudData::list(db, files, &state.settings, scope, false)?
            .into_values()
            .filter(|item| item.id.as_str() > last);
        let page: Vec<Item> = items.by_ref().take(pageSize).collect();
        let cursor = items.next().and(page.last()).map(|item| item.id.clone());
        return Ok((json!({"items": page, "cursor": cursor}), Effect::None));
    }
    let id = text("id").ok_or_else(malformed)?;
    let revision = text("revision").ok_or_else(malformed)?;
    if !cloudData::accepts(&state.settings, scope, id) {
        return Err(malformed());
    }
    let changed = || TurnError::busy("对端版本已变化，请重新同步");
    let known = cloudData::current(db, id)?;
    match action {
        "metadata" => Ok((json!(known.ok_or_else(changed)?), Effect::None)),
        "read" => {
            let item = known
                .filter(|item| item.revision == revision)
                .ok_or_else(changed)?;
            let bytes = cloudData::read(db, files, &state.settings, scope, &item)?
                .ok_or_else(changed)?;
            Ok((json!({"content": STANDARD.encode(bytes)}), Effect::None))
        }
        "put" => {
            let content = text("content")
                .map(|value| STANDARD.decode(value).map_err(|_| malformed()))
                .transpose()?;
            let item = Item {
                id: id.to_owned(),
                revision: revision.to_owned(),
                deleted: request["deleted"] == true,
                size: content.as_ref().map_or(0, Vec::len) as i64,
                details: Vec::new(),
            };
            item.validate(scope)?;
            let reply = json!({"revision": revision});
            if known.as_ref().map(|item| item.revision.as_str()) != text("expected") {
                // 上次已写入但回执丢失时，按同一版本直接确认。
                return if known.is_some_and(|old| old.sameVersion(&item)) {
                    Ok((reply, Effect::None))
                } else {
                    Err(changed())
                };
            }
            let derived =
                cloudData::apply(db, files, &state.settings, scope, &item, content.as_deref())?;
            Ok((reply, if derived { Effect::Derived } else { Effect::Applied }))
        }
        _ => Err(malformed()),
    }
}

/// 手机合并配置与规则，返回待本人选择的冲突数。两种渠道不同时合并，等前一轮结束再开始。
pub(crate) async fn synchronize(
    host: &Host,
    peer: &str,
    offer: &Offer,
    calls: mpsc::Sender<Call>,
) -> Result<i64> {
    let _guard = tokio::time::timeout(Duration::from_secs(20), running.lock())
        .await
        .map_err(|_| TurnError::busy("正在同步或清理生活数据"))?;
    let target = peer.to_owned();
    let state = storage::inspect(host, move |db| load(db, &target)).await?;
    let account = Account::open(host, false, None)
        .await?
        .ok_or_else(|| TurnError::forbidden("登录已变化，请重新连接电脑"))?;
    let shared = |scope: &str| offer.scopes.iter().any(|name| name == scope);
    let mut settings = state.settings.clone();
    settings.preferences &= shared("preferences");
    settings.wallets &= shared("wallets");
    settings.entries &= shared("entries");
    let channel = Channel::device(host, &state, account, settings, calls)?;
    merge::synchronize(&channel).await?;
    let (ids, digest) = storage::transaction(&channel, {
        let owner = state.owner.clone();
        move |db, _| {
            let ids = conflicts::identifiers(db, &owner)?;
            let digest = hash(&ids)?;
            Ok((ids, digest))
        }
    })
    .await?;
    // 电脑据此暂停同一批规则，并提示到手机上选择。清单没变就不再发送。
    if digest != state.hold || offer.held != ids.len() as i64 {
        channel
            .exchange(json!({"action": "hold", "ids": ids}))
            .await?;
        storage::write(&channel, move |db, _, channel| {
            let mut current = channel.expect(db)?;
            current.hold = digest;
            current.store(db)
        })
        .await?;
    }
    Ok(ids.len() as i64)
}

/// 生活页面查看或选择直连冲突。两侧副本都在本机，选择不需要连上电脑。
pub(super) async fn run(host: &Host, peer: &str, command: &LifeCommand) -> Result<LifeResult> {
    if !cloudData::hex(peer) || !crate::life::sync::allowed(&host.data, peer) {
        return Err(TurnError::forbidden("请先开启与这台设备的直连"));
    }
    match command.action.as_str() {
        "cloudStatus" => {}
        "cloudResolve" => resolve(host, peer, command).await?,
        _ => return Err(TurnError::bad("设备直连不支持这项操作")),
    }
    let target = peer.to_owned();
    let offset = command.offset;
    storage::inspect(host, move |db| {
        let state = load(db, &target)?;
        let count = state.conflicts(db)?;
        let page = match offset {
            Some(start) if count > 0 => Some(conflicts::page(db, &state, count, start)?),
            _ => None,
        };
        let waiting = count.max(state.held);
        Ok(response(state, None, waiting, page, None))
    })
    .await
}

async fn resolve(host: &Host, peer: &str, command: &LifeCommand) -> Result<()> {
    let keepLocal = super::choice(command)?;
    let token = super::ticket(command)?;
    let offset = command
        .offset
        .ok_or_else(|| TurnError::bad("请选择待处理的冲突"))?;
    let mut request = Request::fromCommand(command)?;
    let target = peer.to_owned();
    storage::update(host, None, move |db, files| {
        let state = load(db, &target)?;
        request.digest = hash(&(&state.generation, &request.digest))?;
        if request.replay(db)? {
            return Ok(());
        }
        if state.held > 0 && state.conflicts(db)? == 0 {
            return Err(TurnError::bad("请在手机上选择保留哪一份"));
        }
        conflicts::settle(db, files, &state, offset, &token, keepLocal)?;
        // 电脑还要收到选定的版本和新的暂停清单。
        storage::touch(db, None)?;
        request.remember(db)
    })
    .await?;
    crate::life::remindersChanged.notify_one();
    Ok(())
}
