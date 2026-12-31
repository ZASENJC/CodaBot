use super::*;
use coda_contracts::{
    HarnessDevice, HarnessHandback, HarnessPairInput, HarnessPairRequest, HarnessRelayState,
    RelayPair,
};
use coda_core::{
    credentials::{
        VaultError,
        devicePairing::{Answer, HostCheck, Place, Step},
        harnessDevice::{Grant, Grants, HostKey, Proof},
    },
    desktopAccount::DesktopAccountSnapshot,
};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const controlWindow: Duration = Duration::from_secs(25);
const approvalWindow: Duration = Duration::from_secs(180);
const idleWindow: Duration = Duration::from_secs(900);

#[derive(Default)]
pub(in crate::routes) struct Manager {
    state: Mutex<State>,
    change: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    account: Option<DesktopAccountSnapshot>,
    grants: Option<Vec<Grant>>,
    /// 已互相核对过公钥的设备。
    verified: Vec<String>,
    host: Option<Arc<HostKey>>,
    pending: Vec<Pending>,
    denied: HashMap<String, Instant>,
    clients: HashMap<String, Client>,
    controls: HashMap<String, Holder>,
    recent: HashMap<Uuid, Instant>,
    applications: Vec<Instant>,
    /// 手机新建窗口预建、尚未发消息的会话（资源 → 设备公钥），只有预建者能关掉。
    drafts: HashMap<String, String>,
    /// 手机把终端改成自己的行列前，电脑原来的尺寸（终端资源 → 改尺寸的控制代次与行列），那一代控制结束后恢复。
    sizes: HashMap<String, (Uuid, (u16, u16))>,
}

struct Pending {
    grant: Grant,
    id: Uuid,
    until: Instant,
    /// 新版 Bot 手机附带的公钥核对。旧版手机和 Harness 没有，校验码仍取自申请编号。
    check: Option<HostCheck>,
}

/// 设备名和校验码显示在一起。名字由对方填写，不能让它带上另一组数字来冒充。
pub(super) fn plainName(name: &str) -> &str {
    let allowed = |c: char| c.is_ascii_alphabetic() || matches!(c, ' ' | '·');
    if name.chars().count() <= 32 && name.chars().all(allowed) {
        name
    } else {
        "手机"
    }
}

impl Pending {
    /// 核对刚开始、还没收到手机随机数时没有校验码，也不向本人显示。
    fn code(&self) -> Option<String> {
        match &self.check {
            Some(check) => check.code().map(str::to_owned),
            None => Some(code(self.id)),
        }
    }

    fn matches(&self, key: &str, commit: &str) -> bool {
        self.grant.key == key && self.check.as_ref().is_some_and(|check| check.matches(commit))
    }
}

#[derive(Clone)]
pub(super) struct Client {
    pub key: String,
    pub ticket: String,
    pub cancel: CancellationToken,
    pub watching: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// 生活直连的加密会话，随票据一起作废。
    #[cfg(feature = "bot")]
    pub life: Arc<tokio::sync::Mutex<Option<super::secure::Session>>>,
    until: Instant,
}

#[derive(Clone)]
pub(super) struct Holder {
    key: String,
    ticket: String,
    title: String,
    pub(super) epoch: Uuid,
    pub cancel: CancellationToken,
    until: Instant,
}

impl Drop for State {
    fn drop(&mut self) {
        for client in self.clients.values() {
            client.cancel.cancel();
        }
    }
}

fn vaultError(_: VaultError) -> Fail {
    TurnError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "无法读取或保存设备授权，请检查系统钥匙串",
    )
    .into()
}

fn code(id: Uuid) -> String {
    id.simple().to_string()[..8].to_uppercase()
}

impl State {
    /// 清空授权与控制。手机改过的终端尺寸留着，恢复任务随控制取消醒来后还要用它改回去。
    fn clear(&mut self) {
        let sizes = std::mem::take(&mut self.sizes);
        *self = State::default();
        self.sizes = sizes;
    }

    fn purge(&mut self) {
        let now = Instant::now();
        self.pending.retain(|item| item.until > now);
        self.denied.retain(|_, until| *until > now);
        self.recent.retain(|_, until| *until > now);
        self.applications.retain(|until| *until > now);
        self.clients.retain(|_, c| {
            if c.until <= now {
                c.cancel.cancel();
            }
            !c.cancel.is_cancelled()
        });
        self.controls.retain(|_, h| {
            if h.until <= now {
                h.cancel.cancel();
            }
            !h.cancel.is_cancelled()
        });
    }

    // 签名容许双向 30 秒偏差，随机值保留到整个可接受窗口结束。
    fn remember(&mut self, nonce: Uuid) -> Result<(), Fail> {
        if self.recent.len() >= 8192 || self.recent.contains_key(&nonce) {
            return Err(denied());
        }
        self.recent
            .insert(nonce, Instant::now() + Duration::from_secs(65));
        Ok(())
    }

    fn remove(&mut self, key: &str) {
        if let Some(old) = self.clients.remove(key) {
            old.cancel.cancel();
        }
        self.pending.retain(|p| p.grant.key != key);
        self.purge();
    }

    fn granted(&self, key: &str) -> Option<&Grant> {
        self.grants.iter().flatten().find(|grant| grant.key == key)
    }

    /// 限制待处理的数量和申请频率。
    fn admit(&mut self) -> Result<(), Fail> {
        if self.pending.len() >= 8 {
            return Err(TurnError::busy("请先在电脑上处理已有的请求").into());
        }
        if self.applications.len() >= 12 {
            return Err(TurnError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "设备申请过于频繁，请稍后再试",
            )
            .into());
        }
        self.applications.push(Instant::now() + approvalWindow);
        Ok(())
    }

    /// 推进一台设备的公钥核对。
    fn check(
        &mut self,
        place: Place<'_>,
        grant: Grant,
        step: Step,
    ) -> Result<Answer, Fail> {
        match step {
            Step::Start => {
                self.pending.retain(|p| p.grant.key != grant.key);
                self.admit()?;
                let host = self.host.as_ref().ok_or_else(unavailable)?;
                let check =
                    HostCheck::start(host.publicKey(), &grant.key).map_err(|_| bad())?;
                let opening = Some(check.opening());
                self.pending.push(Pending {
                    grant,
                    id: Uuid::new_v4(),
                    until: Instant::now() + approvalWindow,
                    check: Some(check),
                });
                Ok(Answer { opening, ..Answer::default() })
            }
            Step::Reveal { commit, nonce } => {
                let current = self.pending.iter_mut().find(|p| p.matches(&grant.key, &commit));
                if let Some(check) = current.and_then(|p| p.check.as_mut()) {
                    let own = check.reveal(place, &nonce).map_err(|_| bad())?;
                    return Ok(Answer { nonce: Some(own), ..Answer::default() });
                }
                if self.verified.contains(&grant.key) {
                    return Ok(Answer { approved: true, ..Answer::default() });
                }
                Err(TurnError::busy("核对已过期，请重新开始").into())
            }
            Step::Cancel { commit } => {
                self.pending.retain(|p| !p.matches(&grant.key, &commit));
                Ok(Answer::default())
            }
        }
    }

    fn view(&mut self) -> Value {
        self.purge();
        json!(HarnessRelayState {
            pending: self
                .pending
                .iter()
                .filter_map(|p| {
                    let known = self.granted(&p.grant.key);
                    Some(HarnessPairRequest {
                        id: p.id.to_string(),
                        code: p.code()?,
                        name: known.unwrap_or(&p.grant).name.clone(),
                        known: known.map(|_| true),
                        compare: p.check.as_ref().map(|_| true),
                    })
                })
                .collect(),
            controls: self
                .controls
                .values()
                .map(|c| HarnessHandback {
                    epoch: c.epoch.to_string(),
                    key: c.key.clone(),
                    title: c.title.clone(),
                })
                .collect(),
            devices: self
                .grants
                .iter()
                .flatten()
                .map(|g| HarnessDevice {
                    key: g.key.clone(),
                    name: g.name.clone(),
                    verified: self.verified.contains(&g.key).then_some(true),
                })
                .collect(),
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Decision {
    Approve { id: Uuid },
    Reject { id: Uuid },
    Revoke { key: String },
    Reclaim { epoch: Uuid },
}

impl Manager {
    /// 待批准的新设备。已批准的设备重新核对时返回空。
    #[cfg(feature = "bot")]
    pub(super) fn newcomer(&self, id: Uuid) -> Option<String> {
        let state = self.state.lock();
        let key = &state.pending.iter().find(|p| p.id == id)?.grant.key;
        state.granted(key).is_none().then(|| key.clone())
    }

    /// 互相核对过公钥的设备才能建立加密会话。
    #[cfg(feature = "bot")]
    pub(super) fn channelKey(
        &self,
        snapshot: &DesktopAccountSnapshot,
        key: &str,
    ) -> Option<Arc<HostKey>> {
        let state = self.state.lock();
        (state.account.as_ref() == Some(snapshot) && state.verified.iter().any(|known| known == key))
            .then(|| state.host.clone())?
    }

    pub(in crate::routes) fn reset(&self) {
        self.state.lock().clear();
    }

    pub(super) fn valid(&self, snapshot: &DesktopAccountSnapshot, client: &Client) -> bool {
        let mut state = self.state.lock();
        state.purge();
        state.account.as_ref() == Some(snapshot)
            && state
                .clients
                .get(&client.key)
                .is_some_and(|c| c.ticket == client.ticket)
    }

    /// 进行中的长任务算作设备仍在使用，凭据不因空闲过期。
    #[cfg(feature = "science")]
    pub(super) fn touch(&self, client: &Client) {
        let mut state = self.state.lock();
        if let Some(known) = state.clients.get_mut(&client.key).filter(|c| c.ticket == client.ticket) {
            known.until = Instant::now() + idleWindow;
        }
    }

    pub(in crate::routes) fn hasControl(&self, resource: &str) -> bool {
        let mut state = self.state.lock();
        state.purge();
        state.controls.contains_key(resource)
    }

    pub(in crate::routes) fn reclaim(&self, resource: &str) -> bool {
        let mut state = self.state.lock();
        state.purge();
        if let Some(h) = state.controls.remove(resource) {
            h.cancel.cancel();
            return true;
        }
        false
    }

    /// 手机改终端尺寸前记下电脑的尺寸；上一代还没恢复时沿用它记下的。返回这一代是否第一次改。
    pub(super) fn keepSize(&self, resource: &str, epoch: Uuid, size: (u16, u16)) -> bool {
        let mut state = self.state.lock();
        if let Some(kept) = state.sizes.get_mut(resource) {
            return std::mem::replace(&mut kept.0, epoch) != epoch;
        }
        state.sizes.insert(resource.to_owned(), (epoch, size));
        true
    }

    /// 终端正按手机的行列显示时，电脑想要的尺寸只记下，手机离开后生效。返回是否记下。
    pub(in crate::routes) fn holdSize(&self, resource: &str, size: (u16, u16)) -> bool {
        self.state.lock().sizes.get_mut(resource).map(|kept| kept.1 = size).is_some()
    }

    pub(super) fn keptSize(&self, resource: &str, epoch: Uuid) -> Option<(u16, u16)> {
        self.state.lock().sizes.get(resource).filter(|kept| kept.0 == epoch).map(|kept| kept.1)
    }

    pub(super) fn dropSize(&self, resource: &str, epoch: Uuid) {
        let mut state = self.state.lock();
        if state.sizes.get(resource).is_some_and(|kept| kept.0 == epoch) {
            state.sizes.remove(resource);
        }
    }

    fn align(&self, snapshot: &DesktopAccountSnapshot) {
        let mut state = self.state.lock();
        if state.account.as_ref() != Some(snapshot) {
            state.clear();
            state.account = Some(snapshot.clone());
        }
        state.purge();
    }

    pub(super) async fn manage(
        &self,
        vault: &Grants,
        snapshot: &DesktopAccountSnapshot,
        op: Option<Decision>,
    ) -> Result<Out, Fail> {
        let _guard = self.change.lock().await;
        self.align(snapshot);
        if self.state.lock().grants.is_none() {
            let records = vault.list().await.map_err(vaultError)?;
            let verified = vault.verified().await.map_err(vaultError)?;
            let host = if verified.is_empty() {
                None
            } else {
                Some(Arc::new(vault.hostKey().await.map_err(vaultError)?))
            };
            let mut state = self.state.lock();
            if state.account.as_ref() != Some(snapshot) {
                return Err(denied());
            }
            state.grants = Some(records);
            state.verified = verified;
            state.host = host;
        }
        if let Some(op) = op {
            let (mut grants, mut verified) = {
                let state = self.state.lock();
                (state.grants.clone().ok_or_else(denied)?, state.verified.clone())
            };
            match op {
                Decision::Approve { id } | Decision::Reject { id } => {
                    let approve = matches!(op, Decision::Approve { .. });
                    let mut state = self.state.lock();
                    let index = state
                        .pending
                        .iter()
                        .position(|p| p.id == id && p.code().is_some())
                        .ok_or_else(expired)?;
                    let item = state.pending.remove(index);
                    if approve {
                        let key = item.grant.key.clone();
                        if !grants.iter().any(|g| g.key == key) {
                            if grants.len() >= 12 {
                                return Err(TurnError::busy(
                                    "可信设备已达上限，请先撤销不再使用的设备",
                                )
                                .into());
                            }
                            grants.push(item.grant);
                        }
                        if item.check.is_some() && !verified.contains(&key) {
                            verified.push(key);
                        }
                    } else {
                        state
                            .denied
                            .insert(item.grant.key, Instant::now() + approvalWindow);
                        return Ok(Out::Data(state.view()));
                    }
                }
                Decision::Revoke { key } => {
                    if !grants.iter().any(|g| g.key == key) {
                        return Err(expired());
                    }
                    grants.retain(|g| g.key != key);
                    verified.retain(|known| known != &key);
                    self.state.lock().remove(&key);
                }
                Decision::Reclaim { epoch } => {
                    let mut state = self.state.lock();
                    let holder = state
                        .controls
                        .values()
                        .find(|h| h.epoch == epoch)
                        .ok_or_else(expired)?;
                    holder.cancel.cancel();
                    return Ok(Out::Data(state.view()));
                }
            }
            vault.save(&grants).await.map_err(vaultError)?;
            if self.state.lock().verified != verified {
                vault.saveVerified(&verified).await.map_err(vaultError)?;
            }
            let mut state = self.state.lock();
            if state.account.as_ref() != Some(snapshot) {
                return Err(denied());
            }
            state.grants = Some(grants);
            state.verified = verified;
        }
        Ok(Out::Data(self.state.lock().view()))
    }

    pub(super) async fn pair(
        &self,
        vault: &Grants,
        place: Place<'_>,
        proof: Proof,
        allowRequest: bool,
        step: Option<Step>,
    ) -> Result<Out, Fail> {
        let snapshot = place.account;
        let data: HarnessPairInput = serde_json::from_str(&proof.body).map_err(|_| bad())?;
        let name = data.name.trim();
        if name.is_empty()
            || name.len() > 64
            || name.chars().any(char::is_control)
            || !proof.ticket.is_empty()
        {
            return Err(bad());
        }
        self.manage(vault, snapshot, None).await?;
        let _guard = self.change.lock().await;
        let host = if matches!(step, Some(Step::Start)) && self.state.lock().host.is_none() {
            Some(Arc::new(vault.hostKey().await.map_err(vaultError)?))
        } else {
            None
        };
        let mut state = self.state.lock();
        state.purge();
        if state.account.as_ref() != Some(snapshot) {
            return Err(denied());
        }
        state.remember(proof.nonce)?;
        if host.is_some() {
            state.host = host;
        }
        let granted = state.granted(&proof.key).is_some();
        if state.denied.contains_key(&proof.key) {
            if !granted {
                return Err(denied());
            }
            if step.is_some() {
                return Err(TurnError::busy("电脑上选择了不一致，请稍后重新核对").into());
            }
        }
        // 新设备在绑定时核对，已批准的设备只在本人要求时重新核对。放弃随时有效。
        let answer = match step {
            Some(step) if granted != allowRequest || matches!(step, Step::Cancel { .. }) => {
                let grant = Grant {
                    key: proof.key.clone(),
                    name: name.to_owned(),
                };
                Some(state.check(place, grant, step)?)
            }
            _ => None,
        };
        let reply = |status: &str, ticket: Option<String>, code: Option<String>| {
            let mut value = json!(RelayPair {
                status: status.into(),
                ticket,
                code,
                compare: None,
            });
            if let Some(answer) = &answer {
                value["check"] = json!(answer);
            }
            Ok(Out::Data(value))
        };
        if granted {
            let client = state
                .clients
                .entry(proof.key.clone())
                .or_insert_with(|| Client {
                    watching: Default::default(),
                    #[cfg(feature = "bot")]
                    life: Arc::default(),
                    key: proof.key.clone(),
                    ticket: Uuid::new_v4().to_string(),
                    cancel: CancellationToken::new(),
                    until: Instant::now() + idleWindow,
                });
            client.until = Instant::now() + idleWindow;
            return reply("ready", Some(client.ticket.clone()), None);
        }
        if !allowRequest {
            return Ok(Out::Data(json!({"status":"unbound"})));
        }
        if answer.is_some() {
            return reply("pending", None, None);
        }
        if let Some(pending) =
            state.pending.iter().find(|p| p.grant.key == proof.key && p.check.is_none())
        {
            return reply("pending", None, pending.code());
        }
        state.admit()?;
        let id = Uuid::new_v4();
        state.pending.push(Pending {
            grant: Grant {
                key: proof.key,
                name: name.to_owned(),
            },
            id,
            until: Instant::now() + approvalWindow,
            check: None,
        });
        reply("pending", None, Some(code(id)))
    }

    pub(super) fn authorize(
        &self,
        snapshot: &DesktopAccountSnapshot,
        proof: &Proof,
    ) -> Result<Client, Fail> {
        let mut state = self.state.lock();
        state.purge();
        if state.account.as_ref() != Some(snapshot) {
            return Err(denied());
        }
        if !state
            .clients
            .get(&proof.key)
            .is_some_and(|c| c.ticket == proof.ticket)
        {
            return Err(denied());
        }
        state.remember(proof.nonce)?;
        let client = state.clients.get_mut(&proof.key).ok_or_else(denied)?;
        client.until = Instant::now() + idleWindow;
        Ok(client.clone())
    }

    pub(super) fn rememberDraft(&self, client: &Client, resource: String) {
        let mut state = self.state.lock();
        if state.drafts.len() >= 256 {
            state.drafts.clear();
        }
        state.drafts.insert(resource, client.key.clone());
    }

    pub(super) fn takeDraft(&self, client: &Client, resource: &str) -> bool {
        let mut state = self.state.lock();
        if state.drafts.get(resource) != Some(&client.key) {
            return false;
        }
        state.drafts.remove(resource);
        true
    }

    pub(super) fn take(
        &self,
        client: &Client,
        resource: String,
        title: String,
    ) -> Result<Value, Fail> {
        let mut state = self.state.lock();
        state.purge();
        if client.cancel.is_cancelled() {
            return Err(denied());
        }
        if state
            .controls
            .get(&resource)
            .is_some_and(|h| h.ticket != client.ticket)
        {
            return Err(TurnError::busy("另一台设备正在控制此会话，请先在电脑上收回").into());
        }
        let epoch = Uuid::new_v4();
        let holder = Holder {
            key: client.key.clone(),
            ticket: client.ticket.clone(),
            epoch,
            title,
            until: Instant::now() + controlWindow,
            cancel: client.cancel.child_token(),
        };
        if let Some(prior) = state.controls.insert(resource, holder) {
            prior.cancel.cancel();
        }
        Ok(json!({"epoch":epoch}))
    }

    // 只在真实写入的单次 poll 期间持锁。与撤销/收回串行，不跨等待，也不续期。
    pub(super) fn inputPermit(
        &self,
        client: &Client,
        resource: &str,
        epoch: Uuid,
    ) -> Option<impl Drop + '_> {
        let state = self.state.lock();
        let holder = state.controls.get(resource)?;
        if holder.ticket != client.ticket
            || holder.epoch != epoch
            || holder.until <= Instant::now()
            || holder.cancel.is_cancelled()
        {
            return None;
        }
        Some(state)
    }

    pub(super) fn owner(
        &self,
        client: &Client,
        resource: &str,
        epoch: Option<Uuid>,
        release: bool,
    ) -> Result<Holder, Fail> {
        let mut state = self.state.lock();
        state.purge();
        let holder = state
            .controls
            .get_mut(resource)
            .filter(|h| h.ticket == client.ticket && Some(h.epoch) == epoch)
            .ok_or_else(expired)?;
        if release {
            holder.cancel.cancel();
        } else {
            holder.until = Instant::now() + controlWindow;
        }
        Ok(holder.clone())
    }
}
