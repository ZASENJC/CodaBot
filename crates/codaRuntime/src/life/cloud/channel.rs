//! 账户、对端平台和单条传输边界由宿主核对。预览只列索引。
use super::super::apple;
use super::{
    Activity, Host, Item, Result, TurnError, cloudData, enabled, hash, invalidated, revoked,
    serviceError,
    storage::{State, transaction},
    unauthorized,
};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_core::desktopAccount::{
    DesktopAccountAuthority, DesktopAccountError, DesktopAccountSnapshot,
};
use coda_core::oidc::Tenant;
use futures_util::FutureExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::watch;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Page {
    items: Vec<Item>,
    cursor: Option<String>,
}

fn accountError(err: DesktopAccountError) -> TurnError {
    match err.status() {
        401 => TurnError::new(
            StatusCode::UNAUTHORIZED,
            "请重新登录 Coda 账户并授权生活同步",
        ),
        403 => TurnError::forbidden("请重新登录 Coda 账户并授权生活同步"),
        409 if err.code() == "LIFE_REVISION" => TurnError::busy("云端修订已变化"),
        409 => invalidated(),
        429 => TurnError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "同步请求过于频繁，请稍后再试",
        ),
        400 => TurnError::bad("同步内容不符合要求"),
        _ => serviceError(),
    }
}

#[derive(Clone)]
pub(super) struct Account {
    authority: Arc<DesktopAccountAuthority>,
    snapshot: DesktopAccountSnapshot,
    pub activity: Activity,
    pub session: String,
    pub label: String,
    pub icloudVisible: bool,
    pub appleId: Option<String>,
    pub appleRevoked: bool,
}

impl Account {
    pub async fn open(host: &Host, checkApple: bool, expected: Option<&str>) -> Result<Option<Self>> {
        host.activity.check()?;
        let Some(authority) = host.account.as_ref().and_then(|weak| weak.upgrade()) else {
            return Ok(None);
        };
        let current = tokio::select! {
            biased;
            _ = host.activity.interrupted(), if checkApple => return Err(invalidated()),
            current = authority.currentAccount() => current.map_err(accountError)?,
        };
        host.activity.check()?;
        let (Some(snapshot), Some(user)) = (current.snapshot, current.user) else {
            return Ok(None);
        };
        let session = hash(&json!([snapshot, host.deviceId]))?;
        if expected.is_some_and(|prior| prior != session) {
            return Ok(None);
        }
        let name = if user.username.is_empty() {
            user.displayName
        } else {
            user.username
        };
        let mut account = Self {
            authority,
            activity: host.activity.clone(),
            session,
            label: format!("{} · {}", user.tenant.asStr(), name),
            snapshot,
            icloudVisible: false,
            appleId: None,
            appleRevoked: false,
        };
        if checkApple {
            account.openApple(host).await?;
        }
        Ok(Some(account))
    }

    pub async fn openApple(&mut self, host: &Host) -> Result<()> {
        self.check()?;
        let mut cancel = revoked.subscribe();
        tokio::select! {
            biased;
            _ = host.activity.interrupted() => Err(invalidated()),
            _ = cancel.changed() => Err(invalidated()),
            result = self.eligible(host) => result,
        }
    }

    async fn eligible(&mut self, host: &Host) -> Result<()> {
        self.icloudVisible = applePeer(host, &self.authority, &self.snapshot).await?;
        self.activity.check()?;
        if self.icloudVisible {
            let identity = apple::account().await;
            self.appleRevoked = identity.as_ref().is_err_and(unauthorized);
            self.appleId = identity.ok().filter(|s| !s.trim().is_empty());
        }
        self.authority
            .assertAccountSnapshot(&self.snapshot)
            .await
            .map_err(accountError)?;
        self.activity.check()
    }

    pub fn owner(&self, provider: &str) -> Result<String> {
        let account = crate::continuity::accountKey(&self.snapshot);
        match provider {
            "coda" if self.snapshot.tenant == Tenant::Coda => hash(&(provider, account)),
            "coda" => Err(TurnError::forbidden("请使用 Coda 自建账户同步生活数据")),
            "icloud" if self.appleRevoked => {
                Err(TurnError::forbidden("iCloud 授权已失效，请重新核对账户"))
            }
            "icloud" => {
                let id = self
                    .appleId
                    .as_ref()
                    .ok_or_else(|| TurnError::bad("iCloud 暂时不可用"))?;
                hash(&(provider, account, id))
            }
            _ => Err(TurnError::bad("请选择同步渠道")),
        }
    }

    pub fn display(&self, provider: &str) -> Option<String> {
        if provider == "icloud" {
            return self
                .appleId
                .as_ref()
                .and_then(|id| hash(id).ok())
                .map(|id| format!("iCloud · {}", &id[..10]));
        }
        (self.snapshot.tenant == Tenant::Coda).then(|| self.label.clone())
    }

    pub fn lock(&self) -> Result<impl Drop + '_> {
        self.authority
            .lockAccountSnapshot(&self.snapshot)
            .now_or_never()
            .ok_or_else(invalidated)?
            .map_err(accountError)
    }

    pub fn check(&self) -> Result<()> {
        self.activity.check()?;
        if !self.authority.lifeSessionCurrent(&self.snapshot) {
            return Err(invalidated());
        }
        Ok(())
    }
}

async fn boundMac(host: &Host, snapshot: &DesktopAccountSnapshot) -> Result<Option<String>> {
    let data = host.data.clone();
    let account = snapshot.clone();
    tokio::task::spawn_blocking(move || crate::continuity::Binding::preview(&data, &account))
        .await
        .map_err(|_| serviceError())?
}

/// 主工作机按签名公钥逐台批准。接力 UUID 和设备名都不能代替公钥。
async fn approvedBotPeer(
    host: &Host,
    snapshot: &DesktopAccountSnapshot,
    mac: &str,
    phones: &[&str],
) -> Result<bool> {
    use coda_core::credentials::harnessDevice::Grants;

    let grants = Grants::forBot(&host.profile, snapshot, mac).map_err(|_| serviceError())?;
    // 与批准、撤销串行，只保护本次钥匙串读取，不跨网络和 CloudKit 等待。
    let _change = crate::life::sync::changes
        .try_lock()
        .map_err(|_| invalidated())?;
    let approved = grants.list().await.map_err(|_| serviceError())?;
    let files = crate::continuity::storage(&host.data)?;
    for grant in approved {
        let peer = crate::continuity::home::peer(snapshot, &grant.key);
        let Ok(saved) = files.read(&format!("lifePhone{peer}"), 64) else {
            continue;
        };
        for phone in phones {
            if saved == hash(&(mac, phone))?.as_bytes() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// 只查询本机签名是否仍被主工作机认可，不申请绑定，也不保存返回的票据。
async fn approvedPhone(
    host: &Host,
    authority: &Arc<DesktopAccountAuthority>,
    snapshot: &DesktopAccountSnapshot,
    mac: &str,
    phone: &str,
) -> Result<bool> {
    use axum::http::{HeaderMap, HeaderValue, Method, header};
    use coda_core::{credentials::harnessDevice::DeviceKey, lanTls::client::ProxyRequestBody};

    let key = DeviceKey::open(phone, snapshot, mac)
        .await
        .map_err(|_| serviceError())?;
    let proof = key
        .sign(
            snapshot,
            mac,
            "botPair",
            String::new(),
            json!({"name":"Coda iOS","bind":false,"lifePhone":phone}).to_string(),
        )
        .map_err(|_| serviceError())?;
    let body = serde_json::to_vec(&proof).map_err(|_| serviceError())?;
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert("x-coda-relay-device", mac.parse().map_err(|_| invalidated())?);
    headers.insert("x-coda-client-id", phone.parse().map_err(|_| invalidated())?);
    headers.insert("x-coda-client-platform", HeaderValue::from_static("ios"));
    let verifier = rustls_platform_verifier::Verifier::new(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .map_err(|_| serviceError())?;
    host.activity.check()?;
    let account = Arc::clone(authority);
    let expected = snapshot.clone();
    let request = tokio::spawn(async move {
        account
            .sendRelayCloudRequest(
                &Method::POST,
                "/api/bot/relay/pair",
                &headers,
                ProxyRequestBody::Buffered(body.into()),
                &expected,
                Arc::new(verifier),
                Duration::from_secs(20),
                false,
            )
            .await
    });
    let Ok(response) = request.await.map_err(|_| serviceError())? else {
        return Ok(false);
    };
    if response.status != StatusCode::OK {
        return Ok(false);
    }
    let Ok(bytes) = axum::body::to_bytes(response.body, 32 * 1024).await else {
        return Ok(false);
    };
    let Ok(reply) = serde_json::from_slice::<Value>(&bytes) else {
        return Ok(false);
    };
    Ok(reply["code"] == 200
        && reply["data"]["status"] == "ready"
        && reply["data"]["ticket"].as_str().is_some_and(cloudData::uuid)
        && boundMac(host, snapshot).await?.as_deref() == Some(mac))
}

async fn applePeer(
    host: &Host,
    authority: &Arc<DesktopAccountAuthority>,
    snapshot: &DesktopAccountSnapshot,
) -> Result<bool> {
    if !cfg!(feature = "lifeCloudKit") || option_env!("CODA_LIFE_CLOUDKIT_CONTAINER").is_none() {
        return Ok(false);
    }
    let Some(local) = host.deviceId.as_deref().filter(|id| cloudData::uuid(id)) else {
        return Ok(false);
    };
    let bound = match std::env::consts::OS {
        "ios" => boundMac(host, snapshot).await?,
        "macos" => Some(local.to_owned()),
        _ => return Ok(false),
    };
    let Some(mac) = bound.as_deref().filter(|id| cloudData::uuid(id)) else {
        return Ok(false);
    };
    host.activity.check()?;
    // 中断时释放同步和历史准入锁，让账号层独立完成可能已开始的令牌轮换。
    let account = Arc::clone(authority);
    let expected = snapshot.clone();
    let listing = tokio::spawn(async move { account.listRelayDevices(None, Some(&expected)).await });
    let Ok(devices) = listing.await.map_err(|_| serviceError())? else {
        return Ok(false);
    };
    if devices.account.as_ref() != Some(snapshot)
        || !devices.devices.iter().any(|device| {
            device.deviceId.eq_ignore_ascii_case(mac)
                && device.enabled
                && matches!(device.platform.as_str(), "darwin" | "macos")
        })
    {
        return Ok(false);
    }
    host.activity.check()?;
    // 登记只确认平台和连接目标。手机还须由主工作机核实本机的签名。
    let phones: Vec<_> = devices.clients.iter().filter(|client| {
        client.connectedDeviceId.eq_ignore_ascii_case(mac)
            && client.platform == "ios"
            && cloudData::uuid(&client.clientId)
            && (cfg!(target_os = "macos") || client.clientId == local)
    }).map(|client| client.clientId.as_str()).collect();
    if phones.is_empty() {
        return Ok(false);
    }
    if cfg!(target_os = "macos") {
        approvedBotPeer(host, snapshot, mac, &phones).await
    } else {
        approvedPhone(host, authority, snapshot, mac, local).await
    }
}

#[derive(Clone)]
pub(super) struct Channel {
    pub data: PathBuf,
    pub account: Account,
    pub generation: String,
    pub owner: String,
    pub settings: super::LifeCloudSettings,
    cancel: watch::Receiver<()>,
}

impl Channel {
    pub fn new(
        host: &Host,
        state: &State,
        account: Account,
        settings: super::LifeCloudSettings,
    ) -> Result<Self> {
        account.check()?;
        Ok(Self {
            data: host.data.clone(),
            owner: account.owner(&settings.provider)?,
            account,
            settings,
            generation: state.generation.clone(),
            cancel: revoked.subscribe(),
        })
    }

    pub fn check(&self) -> Result<()> {
        if self.cancel.has_changed().unwrap_or(true) {
            return Err(invalidated());
        }
        self.account.check()
    }

    pub async fn confirm(&self) -> Result<()> {
        self.check()?;
        if self.settings.provider == "icloud" {
            let id = tokio::select! {
                biased;
                _ = self.interrupted() => return Err(invalidated()),
                id = apple::account() => id?,
            };
            if Some(&id) != self.account.appleId.as_ref() {
                return Err(TurnError::forbidden("iCloud 账户已变化，请重新授权生活同步"));
            }
        }
        self.account
            .authority
            .assertAccountSnapshot(&self.account.snapshot)
            .await
            .map_err(accountError)?;
        self.check()
    }

    async fn interrupted(&self) {
        let mut cancel = self.cancel.clone();
        let monitor = async {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if self.account.authority.assertAccountSnapshot(&self.account.snapshot).await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            _ = cancel.changed() => {}
            _ = self.account.activity.interrupted() => {}
            _ = monitor => {}
        }
    }

    async fn exchange(&self, request: Value) -> Result<Value> {
        self.check()?;
        let generation = self.generation.clone();
        transaction(self, move |db, _| {
            State::expect(db, &generation).map(|_| ())
        })
        .await?;
        self.check()?;
        let response = match self.settings.provider.as_str() {
            "coda" => {
                // 只通知 core 取消网络交换，令牌轮换仍需走完。
                let (stop, cancel) = watch::channel(());
                let exchange = self.account.authority.lifeSync(&self.account.snapshot, &request, cancel);
                tokio::pin!(exchange);
                tokio::select! {
                    biased;
                    _ = self.interrupted() => {
                        stop.send_replace(());
                        let _ = exchange.await;
                        return Err(invalidated());
                    }
                    response = &mut exchange => response.map_err(accountError)?,
                }
            }
            "icloud" => {
                let id = self.account.appleId.as_deref().ok_or_else(invalidated)?;
                tokio::select! {
                    biased;
                    _ = self.interrupted() => return Err(invalidated()),
                    response = apple::exchange(id, request, || self.check()) => response?,
                }
            }
            _ => return Err(invalidated()),
        };
        self.check()?;
        Ok(response)
    }

    pub async fn list(&self, scope: &str) -> Result<BTreeMap<String, Item>> {
        if !enabled(&self.settings).any(|active| active == scope) {
            return Err(invalidated());
        }
        let mut items = BTreeMap::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut request = json!({"action":"list", "scope":scope});
            if let Some(value) = &cursor {
                request["cursor"] = Value::String(value.clone());
            }
            let page: Page =
                serde_json::from_value(self.exchange(request).await?).map_err(|_| malformed())?;
            if page.items.len() > 256 || (page.items.is_empty() && page.cursor.is_some()) {
                return Err(malformed());
            }
            // 游标始终跟随原始页。整页都属于未授权的单笔选择时仍要继续翻页。
            for item in page.items {
                if !cloudData::hex(&item.id) || cursor.as_ref().is_some_and(|last| last >= &item.id) {
                    return Err(malformed());
                }
                cursor = Some(item.id.clone());
                if cloudData::accepts(&self.settings, scope, &item.id) {
                    item.validate(scope)?;
                    items.insert(item.id.clone(), item);
                }
            }
            let Some(next) = page.cursor else {
                return Ok(items);
            };
            if cursor.as_ref() != Some(&next) {
                return Err(malformed());
            }
        }
    }

    // 两个渠道都按固定 64 位十六进制标识升序返回，使用前一标识作排他游标，
    // 只读一页就能在应用删除或覆盖原件前重新核实当前修订。
    pub(super) async fn ensureRevision(&self, scope: &str, expected: &Item) -> Result<()> {
        let id = &expected.id;
        if !cloudData::accepts(&self.settings, scope, id) {
            return Err(invalidated());
        }
        if self.settings.provider == "icloud" {
            // CloudKit 查询索引可能滞后。条件写入或删除前按记录 ID 读当前版本。
            let response = self.exchange(json!({
                "action":"metadata", "scope":scope, "id":id, "revision":expected.revision,
            })).await?;
            let actual: Item = serde_json::from_value(response).map_err(|_| malformed())?;
            return if actual.sameVersion(expected) {
                Ok(())
            } else {
                Err(TurnError::busy("云端版本已变化，请重新同步"))
            };
        }
        let mut request = json!({"action":"list", "scope":scope});
        if let Some(at) = id.rfind(|ch| ch != '0') {
            let digit = u8::from_str_radix(&id[at..=at], 16).map_err(|_| malformed())?;
            let cursor = format!("{}{:x}{}", &id[..at], digit - 1, "f".repeat(id.len() - at - 1));
            request["cursor"] = Value::String(cursor);
        }
        let page: Page =
            serde_json::from_value(self.exchange(request).await?).map_err(|_| malformed())?;
        if !page.items.first().is_some_and(|item| item.sameVersion(expected)) {
            return Err(TurnError::busy("云端版本已变化，请重新同步"));
        }
        Ok(())
    }

    pub async fn read(&self, scope: &str, item: &Item) -> Result<Option<Vec<u8>>> {
        if !cloudData::accepts(&self.settings, scope, &item.id) {
            return Err(invalidated());
        }
        item.validate(scope)?;
        if item.deleted {
            self.ensureRevision(scope, item).await?;
            return Ok(None);
        }
        let response = self
            .exchange(json!({
                "action":"read", "scope":scope, "id":item.id, "revision":item.revision,
            }))
            .await?;
        let content = response
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        if content.len() != (item.size as usize).div_ceil(3) * 4 {
            return Err(malformed());
        }
        let bytes = STANDARD.decode(content).map_err(|_| malformed())?;
        validateBytes(item, &bytes)?;
        Ok(Some(bytes))
    }

    pub async fn put(
        &self,
        scope: &str,
        local: &Item,
        remote: Option<&Item>,
        content: Option<&[u8]>,
    ) -> Result<Item> {
        if !cloudData::accepts(&self.settings, scope, &local.id)
            || remote.is_some_and(|item| item.id != local.id)
            || local.deleted != content.is_none()
            || content.is_some_and(|bytes| bytes.len() != local.size as usize)
        {
            return Err(invalidated());
        }
        local.validate(scope)?;
        // 云端拒绝重复使用历史修订。撤销或恢复相同的内容时仍须使用新修订，
        // 本机的内容摘要和实际被接受的远端版本分别保留在基线。
        let mut sent = local.clone();
        if self.settings.provider == "coda" && remote.is_some() {
            sent.revision = super::newId();
        }
        let mut request = json!({
            "action":"put", "scope":scope, "id":local.id,
            "revision":sent.revision, "deleted":local.deleted,
        });
        if let Some(item) = remote {
            request["expected"] = Value::String(item.revision.clone());
        }
        if let Some(bytes) = content {
            request["content"] = Value::String(STANDARD.encode(bytes));
        }
        let response = self.exchange(request).await?;
        if response.get("revision").and_then(Value::as_str) != Some(&sent.revision) {
            return Err(malformed());
        }
        // 两份不同内容若共用修订号，单看回执无法区分已写入和幂等返回。
        if remote.is_some_and(|old| old.revision == sent.revision)
            && self.read(scope, &sent).await?.as_deref() != content
        {
            return Err(TurnError::busy("云端内容已变化，请重新同步"));
        }
        Ok(sent)
    }
}

fn malformed() -> TurnError {
    TurnError::new(StatusCode::BAD_GATEWAY, "生活同步数据无效")
}

impl Item {
    pub(in crate::life) fn sameVersion(&self, other: &Self) -> bool {
        self.id == other.id
            && self.revision == other.revision
            && self.deleted == other.deleted
            && self.size == other.size
    }
}

fn validateBytes(item: &Item, bytes: &[u8]) -> Result<()> {
    if item.deleted
        || bytes.len() != item.size as usize
        || (cloudData::hex(&item.revision) && cloudData::digest(bytes) != item.revision)
        || (!cloudData::isFile(&item.id) && serde_json::from_slice::<Value>(bytes).is_err())
    {
        return Err(malformed());
    }
    Ok(())
}
