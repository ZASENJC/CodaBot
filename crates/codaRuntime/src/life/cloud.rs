//! 本机真人在生活页管理云同步。设备直连与云端分别授权，共用业务事务。
mod channel;
mod conflicts;
mod merge;
mod storage;

use super::{Access, Book, Result, TurnError, cloudData, database, newId, query, serviceError};
use crate::turn::shutdown::Shutdown;
use axum::http::StatusCode;
use channel::{Account, Channel};
use coda_contracts::{
    LifeCloudConflictPage, LifeCloudScope, LifeCloudSettings, LifeCloudStatus, LifeCommand, LifeResult,
};
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountSnapshot},
    storage::ScopedFiles,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{LazyLock, Weak},
    time::Duration,
};
use storage::{Preview, Request, State, transaction};
use tokio::sync::{Mutex, Notify, watch};

pub(crate) use storage::{changed, clear, pausePreferences, rulePaused};

static wake: Notify = Notify::const_new();
static running: Mutex<()> = Mutex::const_new(());
static revoked: LazyLock<watch::Sender<()>> = LazyLock::new(|| watch::Sender::new(()));
// 一轮合并可提交许多笔，界面只需在本轮结束时重新读取一次。
static localChanges: LazyLock<watch::Sender<()>> = LazyLock::new(|| watch::Sender::new(()));

// 清理从核对清单到移除原件都持有同一把锁，避免在途合并或冲突处理回填。
pub(super) fn exclusive() -> Result<tokio::sync::MutexGuard<'static, ()>> {
    running
        .try_lock()
        .map_err(|_| TurnError::busy("正在同步或清理生活数据"))
}

#[derive(Default)]
pub(crate) struct ClearScope {
    pub settings: Option<LifeCloudSettings>,
    pub pending: Option<i64>,
    pub(super) stamp: String,
}

/// 只核对已保存的授权与本机回执，不打开渠道，也不采用尚未确认的同步预览。
pub(super) fn clearScope(
    db: &rusqlite::Connection,
    files: &ScopedFiles,
    account: &DesktopAccountSnapshot,
    deviceId: &str,
) -> Result<ClearScope> {
    let state = State::load(db)?;
    let mut scope = ClearScope::default();
    if state.settings.provider == "off" {
        scope.settings = Some(disabled());
    } else if state.belongsTo(account, deviceId)? {
        scope.pending = merge::pending(db, files, &state)
            .ok()
            .and_then(|count| i64::try_from(count).ok());
        scope.settings = Some(state.settings.clone());
    }
    // 上传回执可单独更新基线，不一定改变账本修订或授权代次。
    scope.stamp = hash(&(&state, &scope.settings, scope.pending))?;
    Ok(scope)
}

const previewWindow: i64 = 5 * 60 * 1000;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    pub id: String,
    pub revision: String,
    pub deleted: bool,
    pub size: i64,
    #[serde(skip)]
    pub details: Vec<String>,
}

#[derive(Clone)]
pub(crate) struct Activity {
    pub active: watch::Receiver<bool>,
    pub shutdown: Shutdown,
}

impl Activity {
    fn check(&self) -> Result<()> {
        if self.shutdown.stopped.is_cancelled() {
            return Err(TurnError::stopping());
        }
        if !*self.active.borrow() || self.active.has_changed().unwrap_or(true) {
            return Err(invalidated());
        }
        Ok(())
    }

    async fn interrupted(&self) {
        let mut active = self.active.clone();
        tokio::select! {
            _ = self.shutdown.stopped.cancelled() => {}
            _ = active.changed() => {}
        }
    }
}

pub(crate) struct Host {
    pub data: PathBuf,
    pub profile: String,
    pub account: Option<Weak<DesktopAccountAuthority>>,
    pub deviceId: Option<String>,
    pub activity: Activity,
}

// 只记录经已批准公钥签名的手机登记摘要，使用时仍按当前账户重新比对批准清单。
pub(crate) fn rememberPhone(
    data: &std::path::Path,
    account: &DesktopAccountSnapshot,
    mac: &str,
    key: &str,
    phone: &str,
) -> Result<()> {
    let peer = crate::continuity::home::peer(account, key);
    let files = crate::continuity::storage(data)?;
    let name = format!("lifePhone{peer}");
    let digest = hash(&(mac, phone))?;
    if files.read(&name, 64).is_ok_and(|saved| saved == digest.as_bytes()) {
        return Ok(());
    }
    files.write(&name, digest.as_bytes(), coda_core::storage::WriteMode::Atomic, None)
        .map_err(super::storageError)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn hash(value: &impl Serialize) -> Result<String> {
    let input = serde_json::to_vec(value).map_err(|_| serviceError())?;
    Ok(format!("{:x}", Sha256::digest(input)))
}

fn invalidated() -> TurnError {
    TurnError::busy("同步授权或数据已变化，请刷新后重新预览")
}

fn unauthorized(error: &TurnError) -> bool {
    matches!(error.status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
}

fn disabled() -> LifeCloudSettings {
    LifeCloudSettings {
        provider: "off".into(),
        preferences: false,
        wallets: false,
        entries: false,
        attachments: false,
    }
}

pub(super) fn enabled(settings: &LifeCloudSettings) -> impl Iterator<Item = &'static str> + use<> {
    let active = matches!(settings.provider.as_str(), "coda" | "icloud");
    [
        ("preferences", settings.preferences),
        ("wallets", settings.wallets),
        ("entries", settings.entries),
        ("attachments", settings.attachments),
    ]
    .into_iter()
    .filter_map(move |(scope, selected)| (active && selected).then_some(scope))
}

fn settings(command: &LifeCommand) -> Result<LifeCloudSettings> {
    let value = command
        .cloud_settings
        .clone()
        .ok_or_else(|| TurnError::bad("请选择同步范围"))?;
    match value.provider.as_str() {
        "off" => Ok(disabled()),
        "coda" | "icloud" if enabled(&value).next().is_some() => Ok(value),
        _ => Err(TurnError::bad("请选择同步渠道和内容")),
    }
}

fn requiresPreview(old: &LifeCloudSettings, new: &LifeCloudSettings) -> bool {
    new.provider != "off"
        && (old.provider != new.provider
            || enabled(new).any(|scope| !enabled(old).any(|prior| prior == scope)))
}

impl Request {
    fn fromCommand(command: &LifeCommand) -> Result<Self> {
        let id = command
            .request_id
            .as_ref()
            .filter(|id| !id.trim().is_empty() && id.len() <= 160)
            .ok_or_else(|| TurnError::bad("缺少有效的请求标识"))?;
        Ok(Self {
            id: hash(id)?,
            digest: hash(command)?,
        })
    }
}

fn response(
    state: State,
    account: Option<&Account>,
    conflicts: i64,
    conflictPage: Option<LifeCloudConflictPage>,
    token: Option<String>,
) -> LifeResult {
    let mut result = query::result(&Book::default(), Access::Page, Vec::new());
    result.cloud_token = token;
    result.cloud_status = Some(LifeCloudStatus {
        account: account.and_then(|a| a.display(&state.settings.provider)),
        settings: state.settings,
        icloud_visible: account.is_some_and(|a| a.icloudVisible),
        icloud_available: account.is_some_and(|a| a.appleId.is_some()),
        scopes: state.scopes,
        last_sync: state.lastSync,
        warning: state.warning,
        conflicts,
        conflict_page: conflictPage,
    });
    result
}

impl Host {
    async fn state(&self, request: Option<Request>) -> Result<(State, bool)> {
        storage::inspect(self, move |db| {
            let replay = request.map(|r| r.replay(db)).transpose()?.unwrap_or(false);
            Ok((State::load(db)?, replay))
        })
        .await
    }

    async fn expire(&self, generation: String) -> Result<()> {
        storage::update(self, None, move |db, _| {
            let current = State::expect(db, &generation)?;
            expired(current.owner).rotate(db, 0)
        })
        .await
    }

    async fn status(&self, offset: Option<i64>, generation: Option<String>) -> Result<LifeResult> {
        let cancel = revoked.subscribe();
        let account = Account::open(self, true, None).await?;
        let (result, stale) = storage::inspect(self, move |db| {
            let mut state = State::load(db)?;
            let mut authorized = false;
            let mut stale = None;
            if state.settings.provider != "off" {
                match &account {
                    Some(a) if a.session == state.session => {
                        if state.settings.provider == "icloud" && a.appleRevoked {
                            stale = Some(state.generation.clone());
                        } else if state.settings.provider == "icloud" && a.appleId.is_none() {
                            state.warning =
                                Some("无法核实 Apple 设备或 iCloud 账户，同步已暂停".into());
                        } else if a.owner(&state.settings.provider)? != state.owner {
                            stale = Some(state.generation.clone());
                        } else {
                            authorized = true;
                        }
                    }
                    _ => stale = Some(state.generation.clone()),
                }
            } else if let Some(preview) = &state.preview
                && account.as_ref().is_none_or(|a| a.session != preview.session)
            {
                stale = Some(state.generation.clone());
            }
            if stale.is_some() {
                state = expired(state.owner);
            }
            if generation.is_some_and(|expected| !authorized || expected != state.generation) {
                return Err(invalidated());
            }
            let paused = state.pausedUntil > now() && state.settings.provider != "off";
            if paused {
                state.warning = Some("等待确认同步范围，预览过期后恢复原设置".into());
            }
            let conflicts = if authorized && !paused {
                state.conflicts(db)?
            } else {
                0
            };
            let page = match offset {
                Some(start) if conflicts > 0 => {
                    Some(conflicts::page(db, &state, conflicts, start)?)
                }
                _ => None,
            };
            if let Some(account) = &account {
                account.check()?;
            }
            if cancel.has_changed().unwrap_or(true) {
                return Err(invalidated());
            }
            Ok((response(state, account.as_ref(), conflicts, page, None), stale))
        })
        .await?;
        if let Some(generation) = stale {
            self.expire(generation).await?;
        }
        self.activity.check()?;
        Ok(result)
    }

    async fn preview(&self, target: LifeCloudSettings) -> Result<LifeResult> {
        if target.provider == "off" {
            return Err(TurnError::bad("关闭同步无需预览"));
        }
        let mut account = Account::open(self, false, None)
            .await?
            .ok_or_else(|| TurnError::forbidden("请先登录后再预览同步范围"))?;
        if target.provider == "coda" {
            account.owner(&target.provider)?;
        }
        let session = account.session.clone();
        // 先暂停旧任务再查询目标渠道。换号后旧授权不能随预览超时恢复。
        let state = storage::update(self, Some(account.clone()), move |db, _| {
            let mut state = State::load(db)?;
            if state.settings.provider != "off" && state.session != session {
                state = expired(state.owner);
            }
            state.rotate(db, now() + previewWindow)?;
            Ok(state)
        })
        .await?;
        if target.provider == "icloud" {
            account.openApple(self).await?;
        }
        let (channel, review) = self.review(&state, account, &target, None).await?;
        storage::write(&channel, move |db, files, channel| {
            let mut current = State::expect(db, &channel.generation)?;
            if current.pausedUntil <= now() || storage::serial(db)? != review.serial {
                return Err(invalidated());
            }
            let mut view = State::off();
            if current.session == channel.account.session
                && current.settings.provider != "off"
                && current.settings.provider != target.provider
            {
                let pending = merge::pending(db, files, &current)?;
                view.warning = Some(format!("原渠道已暂停，本机有 {pending} 项尚未确认上传"));
            }
            let token = newId();
            current.preview = Some(Preview {
                expires: current.pausedUntil,
                tokenHash: hash(&(&token, &target))?,
                owner: channel.owner.clone(),
                session: channel.account.session.clone(),
                digest: review.digest,
            });
            current.store(db)?;
            view.settings = target;
            view.owner = channel.owner.clone();
            view.scopes = review.scopes;
            let conflicts = view.conflicts(db)?;
            channel.check()?;
            Ok(response(
                view,
                Some(&channel.account),
                conflicts,
                None,
                Some(token),
            ))
        })
        .await
    }

    async fn review(
        &self,
        state: &State,
        account: Account,
        target: &LifeCloudSettings,
        expectedOwner: Option<&str>,
    ) -> Result<(Channel, merge::Review)> {
        let sameProvider = state.settings.provider == target.provider;
        let result = async {
            let channel = Channel::new(self, state, account, target.clone())?;
            if (sameProvider && channel.owner != state.owner)
                || expectedOwner.is_some_and(|owner| owner != channel.owner)
            {
                return Err(TurnError::forbidden("云账户已变化，请重新预览同步范围"));
            }
            let review = merge::review(&channel).await?;
            Ok((channel, review))
        }
        .await;
        // 同一渠道在预览时已确认失权，原授权也不能在五分钟后自动恢复。
        if result.as_ref().is_err_and(unauthorized) && (sameProvider || expectedOwner.is_some()) {
            let generation = state.generation.clone();
            storage::update(self, None, move |db, _| {
                let mut current = State::expect(db, &generation)?;
                if sameProvider {
                    return expired(current.owner).rotate(db, 0);
                }
                current.rotate(db, current.pausedUntil)
            })
            .await?;
        }
        result
    }

    async fn save(&self, command: &LifeCommand, request: Request) -> Result<()> {
        let target = settings(command)?;
        let (state, replay) = self.state(Some(request.clone())).await?;
        if replay {
            return Ok(());
        }
        if target.provider == "off"
            || (command.cloud_token.is_none() && !requiresPreview(&state.settings, &target))
        {
            // 关闭始终可用。缩小范围只复核本机登录，不能沿用另一会话的授权。
            let account = if target.provider == "off" {
                None
            } else {
                let current = Account::open(self, false, Some(&state.session)).await?;
                Some(current.ok_or_else(invalidated)?)
            };
            storage::update(self, account, move |db, _| {
                let mut current = State::expect(db, &state.generation)?;
                if target.provider == "off" {
                    current = current.stop();
                } else {
                    current.scopes.retain(|s| {
                        enabled(&target).any(|scope| scope == s.scope)
                            && !(s.scope == "entries" && current.settings.wallets && !target.wallets)
                    });
                    current.settings = target;
                }
                current.rotate(db, 0)?;
                request.remember(db)
            })
            .await?;
        } else {
            let token = command.cloud_token.as_ref().ok_or_else(invalidated)?;
            let preview = state.preview.as_ref().ok_or_else(invalidated)?;
            if preview.expires <= now() || preview.tokenHash != hash(&(token, &target))? {
                return Err(invalidated());
            }
            let account = Account::open(self, target.provider == "icloud", Some(&preview.session))
                .await?
                .ok_or_else(invalidated)?;
            let (channel, review) = self
                .review(&state, account, &target, Some(&preview.owner))
                .await?;
            if review.digest != preview.digest {
                return Err(invalidated());
            }
            storage::write(&channel, move |db, _, channel| {
                let current = State::expect(db, &channel.generation)?;
                let preview = current.preview.ok_or_else(invalidated)?;
                if preview.expires <= now()
                    || preview.digest != review.digest
                    || storage::serial(db)? != review.serial
                {
                    return Err(invalidated());
                }
                channel.check()?;
                let mut next = State::off();
                next.owner = channel.owner.clone();
                next.session = channel.account.session.clone();
                if current.owner != next.owner {
                    storage::switchRules(db, &current.owner, &next.owner)?;
                }
                next.settings = target;
                next.scopes = review.scopes;
                for scope in &mut next.scopes {
                    scope.details.clear();
                }
                next.rotate(db, 0)?;
                request.remember(db)
            })
            .await?;
        }
        wake.notify_one();
        Ok(())
    }

    async fn synchronize(&self, request: Option<Request>) -> Result<bool> {
        let _guard = exclusive()?;
        let (state, replay) = self.state(request.clone()).await?;
        if replay {
            return Ok(true);
        }
        let active = enabled(&state.settings).next().is_some();
        if !active || state.pausedUntil > now() {
            return if request.is_none() {
                Ok(active)
            } else {
                Err(invalidated())
            };
        }
        let result = async {
            let channel = self.activeChannel(&state).await?;
            let scopes = merge::synchronize(&channel).await?;
            storage::write(&channel, move |db, _, channel| {
                let mut current = State::expect(db, &channel.generation)?;
                current.scopes = scopes;
                current.warning = None;
                current.lastSync = Some(now());
                if let Some(request) = request {
                    request.remember(db)?;
                }
                current.store(db)
            })
            .await
        }
        .await;
        let Err(failure) = result else {
            return Ok(true);
        };
        if unauthorized(&failure) {
            self.expire(state.generation).await?;
            return Err(failure);
        }
        let status = failure.status;
        storage::update(self, None, move |db, _| {
            let mut current = State::expect(db, &state.generation)?;
            current.warning = Some(
                match status {
                    StatusCode::TOO_MANY_REQUESTS => "同步请求过于频繁，稍后自动继续",
                    StatusCode::CONFLICT => "同步期间版本有变化，稍后重新核对",
                    _ => "同步尚未完成，稍后自动继续",
                }
                .into(),
            );
            current.store(db)
        })
        .await?;
        Err(failure)
    }

    async fn activeChannel(&self, state: &State) -> Result<Channel> {
        let account = Account::open(self, state.settings.provider == "icloud", Some(&state.session))
            .await?
            .ok_or_else(|| TurnError::forbidden("登录已变化，请重新授权生活同步"))?;
        let channel = Channel::new(self, state, account, state.settings.clone())?;
        if channel.owner != state.owner {
            return Err(TurnError::forbidden("云账户已变化，请重新授权生活同步"));
        }
        Ok(channel)
    }

    async fn resolve(&self, command: &LifeCommand) -> Result<LifeResult> {
        let keepLocal = match command.cloud_choice.as_deref() {
            Some("local") => true,
            Some("remote") => false,
            _ => return Err(TurnError::bad("请选择保留本机或采用云端")),
        };
        let token = command
            .cloud_token
            .as_ref()
            .filter(|token| cloudData::hex(token))
            .ok_or_else(|| TurnError::bad("缺少冲突确认凭据"))?;
        let offset = command
            .offset
            .ok_or_else(|| TurnError::bad("请选择待处理的冲突"))?;
        let mut request = Request::fromCommand(command)?;
        let guard = exclusive()?;
        let (state, _) = self.state(None).await?;
        if enabled(&state.settings).next().is_none() || state.pausedUntil > now() {
            return Err(invalidated());
        }
        request.digest = hash(&(&state.generation, &request.digest))?;
        let result = match self.activeChannel(&state).await {
            Ok(channel) => {
                conflicts::resolve(&channel, request, offset, token.clone(), keepLocal).await
            }
            Err(err) => Err(err),
        };
        if result.as_ref().is_err_and(unauthorized) {
            self.expire(state.generation.clone()).await?;
        }
        result?;
        drop(guard);
        self.status(Some(offset), Some(state.generation)).await
    }
}

fn expired(owner: String) -> State {
    let mut state = State::off();
    state.owner = owner;
    state.warning = Some("登录或云账户授权已变化，请重新授权并预览同步范围".into());
    state
}

/// 由生活页面在 strictLocalWith 和 agentOperation 守卫之后调用。
pub(crate) async fn run(host: Host, command: LifeCommand) -> Result<LifeResult> {
    let _entry = host.activity.shutdown.enter()?;
    host.activity.check()?;
    if command.offset.is_some_and(|offset| offset < 0) {
        return Err(TurnError::bad("冲突分页位置无效"));
    }
    match command.action.as_str() {
        "cloudStatus" => return host.status(command.offset, None).await,
        "cloudResolve" => return host.resolve(&command).await,
        "cloudPreview" => return host.preview(settings(&command)?).await,
        "cloudSave" => host.save(&command, Request::fromCommand(&command)?).await?,
        "cloudSync" => {
            host.synchronize(Some(Request::fromCommand(&command)?))
                .await?;
        }
        _ => return Err(TurnError::bad("未知的生活同步操作")),
    }
    host.status(None, None).await
}

/// 关闭或授权失效后仅等设置变化。退到后台时连合并等待和限流等待一起中止。
pub(crate) async fn watch<T>(mut host: Host, admit: impl Fn() -> Option<T>, refresh: impl Fn()) {
    let mut retry = Some(Duration::ZERO);
    let mut limited = false;
    loop {
        let active = *host.activity.active.borrow();
        let wait = async move {
            match retry {
                Some(delay) if limited => tokio::time::sleep(delay).await,
                Some(delay) => tokio::select! {
                    _ = wake.notified() => {}
                    _ = tokio::time::sleep(delay) => {}
                },
                None => wake.notified().await,
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        };
        tokio::select! {
            biased;
            _ = host.activity.shutdown.stopped.cancelled() => break,
            changed = host.activity.active.changed() => {
                if changed.is_err() {
                    break;
                }
                retry = Some(Duration::ZERO);
                limited = false;
                continue;
            }
            _ = wait, if active => {}
        }
        let Ok(_entry) = host.activity.shutdown.enter() else {
            break;
        };
        let Some(_admission) = admit() else {
            retry = Some(Duration::from_secs(120));
            continue;
        };
        // 运行中的交换自行响应撤销，让账号模块完成已开始的令牌轮换。
        let changes = localChanges.subscribe();
        let result = host.synchronize(None).await;
        // 后续类别失败时，前面已经合并的记录也需要展示。
        if changes.has_changed().unwrap_or(false) && host.activity.check().is_ok() {
            refresh();
        }
        limited = result
            .as_ref()
            .is_err_and(|err| err.status == StatusCode::TOO_MANY_REQUESTS);
        retry = match result {
            Ok(false) => None,
            Err(err) if unauthorized(&err) => None,
            _ if limited => Some(Duration::from_secs(65)),
            _ => Some(Duration::from_secs(120)),
        };
    }
}
