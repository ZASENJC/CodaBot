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
use parking_lot::Mutex;
use std::{collections::BTreeMap, path::Path, sync::LazyLock, time::Duration};
use tokio::sync::{broadcast, mpsc, watch};

pub(crate) use super::channel::Call;
use crate::life::sync::Round;

pub(in crate::life) const provider: &str = "direct";
const pageSize: usize = 256;

// 只传递「可能有变化」的信号，是否真的需要同步由订阅方查库决定。
static news: LazyLock<watch::Sender<u64>> = LazyLock::new(|| watch::Sender::new(0));
// 正在连接的手机，以及电脑上点过立即同步的次数。
static connected: LazyLock<Mutex<BTreeMap<String, Phone>>> = LazyLock::new(Mutex::default);
static progress: LazyLock<broadcast::Sender<(String, bool)>> =
    LazyLock::new(|| broadcast::channel(64).0);

#[derive(Default)]
struct Phone {
    #[cfg(feature = "harness")]
    streams: usize,
    asked: u64,
}

/// 生活库提交后调用。
pub(crate) fn announce() {
    news.send_modify(|count| *count += 1);
}

pub(crate) fn subscribe() -> watch::Receiver<u64> {
    news.subscribe()
}

/// 手机的观看流存续期间持有。断开后电脑只在本机标记待同步。
#[cfg(feature = "harness")]
pub(crate) struct Listening(String);

#[cfg(feature = "harness")]
pub(crate) fn listen(peer: &str) -> Listening {
    connected.lock().entry(peer.to_owned()).or_default().streams += 1;
    Listening(peer.to_owned())
}

#[cfg(feature = "harness")]
impl Drop for Listening {
    fn drop(&mut self) {
        let mut phones = connected.lock();
        if let Some(phone) = phones.get_mut(&self.0) {
            phone.streams -= 1;
            if phone.streams == 0 {
                phones.remove(&self.0);
            }
        }
    }
}

#[cfg(feature = "harness")]
impl Listening {
    /// 本人在电脑上点过几次立即同步。
    pub fn asked(&self) -> u64 {
        connected.lock().get(&self.0).map_or(0, |phone| phone.asked)
    }
}

/// 电脑不能主动连接手机，只能提醒正在连接的手机来取。
pub(crate) async fn nudge(peer: &str) -> Result<()> {
    let mut steps = progress.subscribe();
    {
        let mut phones = connected.lock();
        let phone = phones
            .get_mut(peer)
            .ok_or_else(|| TurnError::busy("手机没有连接，连上后会自动同步"))?;
        phone.asked += 1;
    }
    announce();
    // 首轮或带大原件时可能要几分钟。手机还在传就继续等，超过上限由页面显示待同步。
    let limit = tokio::time::Instant::now() + Duration::from_secs(120);
    while tokio::time::Instant::now() < limit {
        let step = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                match steps.recv().await {
                    Ok((name, done)) if name == peer => break done,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => break true,
                }
            }
        });
        if step
            .await
            .map_err(|_| TurnError::busy("手机没有完成同步，请看手机「生活 → 设备直连」里的提示"))?
        {
            break;
        }
    }
    Ok(())
}

/// 本端与一台设备的对齐进度。`stamp` 是对端可能还不知道的最近一次变更序号。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Standing {
    pub stamp: i64,
    synced: Option<i64>,
    mark: Option<i64>,
    /// 上一轮有记录因为缺少原件没有交换。原件恢复不改变序号，本人要求时重新核对。
    pub missing: bool,
}

impl Standing {
    /// 两端都没有新变化，并且记得同一次对齐。任一端的库被清空或还原后不再相符，会重新核对。
    pub fn aligned(&self, other: &Self) -> bool {
        self.synced == Some(self.stamp)
            && other.synced == Some(other.stamp)
            && self.mark == Some(other.stamp)
            && other.mark == Some(self.stamp)
    }
}

pub(in crate::life) fn standing(db: &Connection, peer: &str) -> Result<Standing> {
    let state = load(db, peer)?;
    db.query_row(
        "select changed,synced from lifeSyncState where channel=?",
        [&state.channel],
        |row| {
            Ok(Standing {
                stamp: row.get(0)?,
                synced: row.get(1)?,
                mark: state.mark,
                missing: state.warning.is_some(),
            })
        },
    )
    .map_err(super::database::error)
}

/// 登记两端取索引时的序号。期间的新变化序号更大，仍算未同步。
pub(in crate::life) fn finish(
    db: &Connection,
    peer: &str,
    stamp: i64,
    other: i64,
    round: Option<Round>,
) -> Result<()> {
    let mut state = load(db, peer)?;
    state.mark = Some(other);
    state.lastSync = Some(super::now());
    if let Some(Round { missing, preferences }) = round {
        state.partial = !preferences;
        state.warning =
            (missing > 0).then(|| format!("有 {missing} 条记录缺少原件，原件恢复后点立即同步补齐"));
    }
    state.store(db)?;
    db.execute(
        "update lifeSyncState set synced=? where channel=?",
        rusqlite::params![stamp, state.channel],
    )
    .map_err(super::database::error)?;
    Ok(())
}

/// 告诉等待结果的页面，手机仍在传或已经完成。
pub(in crate::life) fn report(peer: &str, done: bool) {
    let _ = progress.send((peer.to_owned(), done));
}

pub(in crate::life) fn channel(peer: &str) -> String {
    format!("direct:{peer}")
}

/// 库里留有状态的直连设备。许可撤下后清理失败时，据此补做。
pub(in crate::life) fn registered(data: &Path) -> Result<Vec<String>> {
    let (db, _access) = crate::memory::personalConnection(data).map_err(|_| super::serviceError())?;
    storage::channels(&db).map(|names| {
        names
            .iter()
            .filter_map(|name| name.strip_prefix("direct:"))
            .map(str::to_owned)
            .collect()
    })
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

impl Offer {
    pub fn preferences(&self) -> bool {
        self.scopes.iter().any(|scope| scope == "preferences")
    }
}

pub(in crate::life) fn offer(db: &Connection, peer: &str) -> Result<Offer> {
    let state = load(db, peer)?;
    Ok(Offer {
        scopes: enabled(&state.settings).map(str::to_owned).collect(),
        held: state.held,
    })
}

/// 补上各台已开启设备的同步情况。冲突数在电脑上取自手机送来的清单。
pub(in crate::life) fn describe(data: &Path, devices: &mut [LifePeer]) -> Result<()> {
    let (db, _access) = crate::memory::personalConnection(data).map_err(|_| super::serviceError())?;
    for device in devices.iter_mut().filter(|device| device.enabled) {
        let state = State::load(&db, &channel(&device.id))?;
        if state.generation.is_empty() {
            continue;
        }
        let standing = standing(&db, &device.id)?;
        device.conflicts = Some(state.conflicts(&db)?.max(state.held)).filter(|count| *count > 0);
        device.pending = Some(standing.synced != Some(standing.stamp));
        device.last_sync = state.lastSync;
        let stopped = if !state.settings.preferences {
            Some("固定偏好已停止直连，重新开启直连后恢复".to_owned())
        } else if state.partial {
            Some("对端已停止同步固定偏好，在对端重新开启直连后恢复".to_owned())
        } else {
            None
        };
        let notes: Vec<_> =
            stopped.into_iter().chain(state.warning).collect();
        device.note = (!notes.is_empty()).then(|| notes.join("。"));
    }
    Ok(())
}

/// 电脑据此判断要不要提醒这台手机。
#[cfg(feature = "harness")]
pub(crate) fn pending(data: &Path, peer: &str) -> bool {
    crate::life::sync::allowed(data, peer)
        && crate::memory::personalConnection(data).is_ok_and(|(db, _access)| {
            standing(&db, peer).is_ok_and(|standing| standing.synced != Some(standing.stamp))
        })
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
            if !cloudData::ready(db, &state.settings, &item, content.as_deref())? {
                return Ok((json!({"waiting": true}), Effect::None));
            }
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

/// 手机合并配置与规则。两种渠道不同时合并，等前一轮结束再开始。
pub(crate) async fn synchronize(
    host: &Host,
    peer: &str,
    offer: &Offer,
    calls: mpsc::Sender<Call>,
) -> Result<()> {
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
    let merged = merge::synchronize(&channel).await;
    // 有一类没合并完时也要送达，否则电脑会继续按冲突中的规则归类。
    let (ids, digest) = storage::transaction(&channel, {
        let (owner, settings) = (state.owner.clone(), channel.settings.clone());
        move |db, _| {
            let ids = conflicts::identifiers(db, &owner, &settings)?;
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
    merged.map(|_| ())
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
