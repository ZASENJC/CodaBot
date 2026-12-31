#![allow(non_snake_case, non_upper_case_globals)]
use super::{Caller, Control, Reply, guard, unavailable};
use crate::{life, turn::TurnError};
use serde_json::{Map, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::Instant,
};
use tokio::sync::watch;

/// 生活页面在手机上发起的直连操作。
pub(crate) enum DirectAction {
    View,
    Sync,
    /// 推进与电脑的公钥核对。
    Check { restart: bool },
    /// 本人比较后选了一致，带上屏幕上那组数字。
    Accept { code: String },
    /// 放弃这次核对，或两边数字不同。
    Abandon,
}

/// 手机与主工作机互相核对的进度。
pub(crate) struct DirectView {
    pub verified: bool,
    /// 等本人比较的校验码。
    pub code: Option<String>,
    /// 手机已确认，还在等电脑。
    pub waiting: bool,
}

/// 手机宿主登记的直连入口。电脑没有登记，只能提醒已连接的手机来取。
pub(crate) type DirectRunner = Box<
    dyn Fn(DirectAction) -> futures_util::future::BoxFuture<'static, Result<DirectView, TurnError>>
        + Send
        + Sync,
>;

pub struct LifeNotice {
    pub key: String,
    pub title: String,
    pub fire: i64,
}

impl LifeNotice {
    pub fn window(&self) -> Option<(String, String)> {
        let stamp = |ms| {
            chrono::DateTime::from_timestamp_millis(ms)
                .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        };
        Some((stamp(self.fire)?, stamp(self.fire + 600_000)?))
    }

    fn fromEntry(row: &coda_contracts::LifeEntry) -> Self {
        use sha2::{Digest, Sha256};
        let fire = row.at - row.alert.unwrap_or_default() * 60_000;
        let input = format!("{}:{fire}", row.revision.as_deref().unwrap_or_default());
        let digest = format!("{:x}", Sha256::digest(input.as_bytes()));
        Self {
            key: format!("CL{}", &digest[..14]),
            title: row.title.chars().take(200).collect(),
            fire,
        }
    }
}

impl Control {
    pub(crate) fn setDirectRunner(&self, runner: DirectRunner) {
        let _ = self.directRunner.set(runner);
    }

    /// 只调度宿主从生活库查到的未来提醒。保留已投递标识一天，防止前台补发。
    async fn planLife(&self) {
        use sha2::{Digest, Sha256};
        let mut scheduled = self.plannedLife.lock().await;
        let scope = format!(
            "{:x}",
            Sha256::digest(self.data.as_os_str().as_encoded_bytes())
        );
        let now = chrono::Utc::now().timestamp_millis();
        let Ok(command) = serde_json::from_value(serde_json::json!({
            "action":"alerts","start":now,"end":now+365*86_400_000_i64,"limit":48
        })) else {
            return;
        };
        let Ok(result) = life::run(self.data.clone(), command, life::Access::Page, None).await
        else {
            return;
        };
        let notices: Vec<_> = result.items.iter().map(LifeNotice::fromEntry).collect();
        let times: std::collections::BTreeMap<_, _> =
            notices.iter().map(|n| (n.key.clone(), n.fire)).collect();
        let Ok(accepted) = self.shell.planLife(scope[..20].to_owned(), notices).await else {
            return;
        };
        scheduled.retain(|_, time| *time < now && *time >= now - 86_400_000);
        scheduled.extend(times.into_iter().filter(|(key, _)| accepted.contains(key)));
    }

    pub async fn flushLife(&self) {
        // 按外壳统一的关停时限排空，在旧任务释放互斥锁后重新读取最终版本。
        self.planLife().await;
    }

    pub(crate) fn cloudHost(&self, active: watch::Receiver<bool>) -> Result<life::cloud::Host, TurnError> {
        let dispatch = self.desktopHost.dispatch().ok_or_else(TurnError::stopping)?;
        let deviceId = self
            .mobileLink
            .as_ref()
            .map(|link| link.localDeviceId().to_owned())
            .or_else(|| self.remoteClient().map(|client| client.localDeviceId.clone()));
        Ok(life::cloud::Host {
            data: self.data.clone(),
            profile: self.vaultProfile().to_owned(),
            account: self.account.as_ref().map(Arc::downgrade),
            deviceId,
            activity: life::cloud::Activity {
                active,
                shutdown: dispatch.turns().shutdown.clone(),
            },
        })
    }

    pub(crate) async fn watchLifeCloud<T>(
        weak: Weak<Self>,
        admit: impl Fn() -> Option<T>,
        refresh: impl Fn(),
    ) {
        let Some(control) = weak.upgrade() else { return };
        if !control.nativeBot || control.account.is_none() {
            return;
        }
        let Ok(host) = control.cloudHost(control.lifeActive.subscribe()) else {
            return;
        };
        drop(control);
        life::cloud::watch(host, admit, refresh).await;
    }

    pub async fn watchLife(weak: Weak<Self>) {
        tokio::join!(
            Self::watchLifeCloud(weak.clone(), || Some(()), || ()),
            Self::watchReminders(weak)
        );
    }

    async fn watchReminders(weak: Weak<Self>) {
        loop {
            let Some(control) = weak.upgrade() else { break };
            let Some(dispatch) = control.desktopHost.dispatch() else { break };
            let stopped = dispatch.turns().shutdown.stopped.clone();
            drop(dispatch);
            if stopped.is_cancelled() {
                break;
            }
            control.planLife().await;
            drop(control);
            tokio::select! {
                _ = stopped.cancelled() => break,
                _ = life::remindersChanged.notified() => (),
                _ = tokio::time::sleep(std::time::Duration::from_secs(1800)) => (),
            }
        }
    }
}

struct DropGrant {
    ticket: String,
    source: PathBuf,
    created: Instant,
}

static dropGrant: parking_lot::Mutex<Option<DropGrant>> = parking_lot::Mutex::new(None);
static dropPage: parking_lot::Mutex<Option<(String, Instant)>> = parking_lot::Mutex::new(None);

/// 只接收桌面外壳在主窗口原生拖放时提供的路径，页面仅能消费最近一次短时票据。
pub fn grantLifeDrop(path: &Path) -> Option<String> {
    let page = dropPage.lock();
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        extension.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "heic"
            | "heif"
            | "txt"
            | "md"
            | "pdf"
            | "m4a"
            | "wav"
    ) || page
        .as_ref()
        .is_none_or(|(_, updated)| updated.elapsed().as_secs() > 30)
    {
        return None;
    }
    let ticket = uuid::Uuid::new_v4().to_string();
    *dropGrant.lock() = Some(DropGrant {
        ticket: ticket.clone(),
        source: path.to_owned(),
        created: Instant::now(),
    });
    Some(ticket)
}

fn takeDrop(ticket: Option<String>) -> Result<String, TurnError> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use coda_core::storage::ScopedFiles;
    let expired = || TurnError::forbidden("请重新拖入文件");
    let source = {
        let mut state = dropGrant.lock();
        let grant = state.as_ref().ok_or_else(expired)?;
        if ticket.as_ref() != Some(&grant.ticket) || grant.created.elapsed().as_secs() > 20 {
            return Err(expired());
        }
        state.take().ok_or_else(expired)?.source
    };
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(expired)?;
    let files =
        ScopedFiles::openUnleased(source.parent().ok_or_else(expired)?).map_err(|_| expired())?;
    let bytes = files
        .read(name, 16 * 1024 * 1024)
        .map_err(|_| TurnError::bad("文件无法读取或超过 16 MB"))?;
    let upload = coda_contracts::LifeUpload {
        name: name.to_owned(),
        content: STANDARD.encode(bytes),
    };
    life::validateDrop(&upload)?;
    Ok(upload.content)
}

pub(super) async fn handle(
    control: &Control,
    caller: &Caller,
    input: Map<String, Value>,
    active: watch::Receiver<bool>,
) -> Reply {
    guard::strictLocalWith(caller, "请在本机生活页面操作")?;
    if caller.agentOperation {
        return Err(TurnError::forbidden("请使用生活工具").into());
    }
    let command: coda_contracts::LifeCommand = serde_json::from_value(Value::Object(input))
        .map_err(|_| TurnError::bad("生活操作参数无效"))?;
    if matches!(
        command.action.as_str(),
        "cloudStatus" | "cloudPreview" | "cloudSave" | "cloudSync" | "cloudResolve"
    ) {
        let result = life::cloud::run(control.cloudHost(active)?, command).await?;
        return Ok((
            serde_json::to_value(result).map_err(|_| unavailable())?,
            "成功",
        ));
    }
    if command.action == "peers" {
        let change = match (command.peer, command.enabled) {
            (Some(id), Some(flag)) => Some((id, flag)),
            (None, None) => None,
            _ => return Err(TurnError::bad("请指定已绑定设备和同步状态").into()),
        };
        return peers(control, change).await;
    }
    if matches!(command.action.as_str(), "directSync" | "directCheck" | "directTrust") {
        let peer = command
            .peer
            .filter(|peer| life::sync::allowed(&control.data, peer))
            .ok_or_else(|| TurnError::bad("请先开启设备直连"))?;
        let action = match command.action.as_str() {
            "directSync" => DirectAction::Sync,
            "directCheck" => DirectAction::Check { restart: command.confirmed == Some(true) },
            _ if command.enabled == Some(true) => DirectAction::Accept {
                code: command.text.unwrap_or_default(),
            },
            _ => DirectAction::Abandon,
        };
        match (control.directRunner.get(), action) {
            (Some(run), action) => {
                run(action).await?;
            }
            (None, DirectAction::Sync) => life::cloud::direct::nudge(&peer).await?,
            _ => return Err(TurnError::bad("请在手机上开始核对").into()),
        }
        return peers(control, None).await;
    }
    if command.action == "copyAgenda" {
        let [row] = command.items.as_slice() else {
            return Err(TurnError::bad("请选择一条记录").into());
        };
        let copy = life::agendaCopy(&control.data, row)?;
        control
            .shell
            .copyAgenda(copy)
            .await
            .map_err(|message| TurnError::bad(&message))?;
        return Ok((Value::Null, "已添加系统副本"));
    }
    if command.action == "refreshReminders" {
        control.planLife().await;
        return Ok((Value::Null, "成功"));
    }
    if matches!(command.action.as_str(), "acceptDrops" | "endDrops") {
        let token = command
            .text
            .filter(|s| uuid::Uuid::parse_str(s).is_ok())
            .ok_or_else(|| TurnError::bad("收纳页面标识无效"))?;
        let mut page = dropPage.lock();
        if command.action == "acceptDrops" {
            if page.as_ref().is_none_or(|(key, _)| key != &token) {
                *dropGrant.lock() = None;
            }
            *page = Some((token, Instant::now()));
        } else if page.as_ref().is_some_and(|(key, _)| key == &token) {
            *page = None;
            *dropGrant.lock() = None;
        }
        return Ok((
            serde_json::json!({"items":[],"total":0,"income":0,"expense":0,"budget":0,"conflicts":[],"stamp":""}),
            "成功",
        ));
    }
    if command.action == "drop" {
        let bytes = tokio::task::spawn_blocking(move || takeDrop(command.text))
            .await
            .map_err(|_| unavailable())??;
        return Ok((
            serde_json::json!({"file":bytes,"items":[],"total":0,"income":0,"expense":0,"budget":0,"conflicts":[],"stamp":""}),
            "成功",
        ));
    }
    #[cfg(all(feature = "science", target_os = "macos"))]
    let command = {
        let mut command = command;
        if command.action == "scan" && command.text.is_none() {
            if command.pages.len() > 20
                || command
                    .pages
                    .iter()
                    .map(|page| page.content.len())
                    .sum::<usize>()
                    > 45 * 1024 * 1024
            {
                return Err(TurnError::bad("扫描页超过上限").into());
            }
            let mut lines = Vec::new();
            for page in &command.pages {
                let (text, _) = life::assets::recognize(page, control.systemOcrBin(), false).await?;
                lines.push(text);
            }
            command.text = Some(lines.join("\n\n"));
        }
        if matches!(command.action.as_str(), "suggest" | "receipt")
            && command.receipt.is_none()
            && command.text.is_none()
            && let Some(upload) = &command.upload
        {
            let (text, receipt) = life::assets::recognize(
                upload,
                control.systemOcrBin(),
                command.action == "receipt",
            )
            .await?;
            // 旧版辅助程序只返回文字。字框和补充文字不能同时提交。
            command.text = receipt.is_none().then_some(text);
            command.receipt = receipt;
        }
        command
    };
    let active = command.action == "alerts" && !control.desktopHost.isMobile();
    let update = !control.desktopHost.isMobile()
        && matches!(
            command.action.as_str(),
            "save" | "capture" | "delete" | "complete" | "undo"
        );
    let mut result = life::run(control.data.clone(), command, life::Access::Page, None).await?;
    if update {
        control.planLife().await;
    }
    if active {
        let scheduled = control.plannedLife.lock().await;
        result
            .items
            .retain(|row| !scheduled.contains_key(&LifeNotice::fromEntry(row).key));
        result.total = result.items.len() as i64;
    }
    Ok((
        serde_json::to_value(result).map_err(|_| unavailable())?,
        "成功",
    ))
}

async fn peers(control: &Control, change: Option<(String, bool)>) -> Reply {
    let _change = life::sync::changes.lock().await;
    use crate::continuity::{Binding, home::peer};
    use coda_contracts::LifePeer;
    use coda_core::credentials::harnessDevice::Grants;
    let authority = control.account.as_ref().ok_or_else(unavailable)?;
    let snapshot = authority
        .currentAccount()
        .await
        .map_err(|_| unavailable())?
        .snapshot
        .ok_or_else(|| TurnError::forbidden("请先登录并绑定主工作机"))?;
    let device = |id: String, name: String, verified: bool| LifePeer {
        id: peer(&snapshot, &id),
        name,
        enabled: false,
        verified: Some(verified),
        code: None,
        waiting: None,
        pending: None,
        last_sync: None,
        conflicts: None,
        note: None,
    };
    let devices = if control.desktopHost.isMobile() {
        let id = Binding::open(&control.data, &snapshot)?
            .device()?
            .ok_or_else(|| TurnError::bad("请先绑定主工作机"))?;
        let run = control.directRunner.get().ok_or_else(unavailable)?;
        let view = run(DirectAction::View).await?;
        let mut computer = device(id, "主工作机".into(), view.verified);
        computer.code = view.code;
        computer.waiting = view.waiting.then_some(true);
        vec![computer]
    } else {
        let link = control.mobileLink.as_ref().ok_or_else(unavailable)?;
        let vault = Grants::forBot(control.vaultProfile(), &snapshot, link.localDeviceId())
            .map_err(|_| unavailable())?;
        let verified = vault.verified().await.map_err(|_| unavailable())?;
        vault
            .list()
            .await
            .map_err(|_| unavailable())?
            .into_iter()
            .map(|grant| {
                let known = verified.contains(&grant.key);
                device(grant.key, grant.name, known)
            })
            .collect()
    };
    authority
        .assertAccountSnapshot(&snapshot)
        .await
        .map_err(|_| TurnError::forbidden("登录状态已变化"))?;
    let data = control.data.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _changeGuard = _change;
        life::sync::settings(&data, devices, change)
    })
    .await
    .map_err(|_| unavailable())??;
    authority
        .assertAccountSnapshot(&snapshot)
        .await
        .map_err(|_| TurnError::forbidden("登录状态已变化"))?;
    Ok((
        serde_json::to_value(result).map_err(|_| unavailable())?,
        "成功",
    ))
}
