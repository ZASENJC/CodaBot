//! 关联来源只参与显式文本模型选择。每条来源凭据仅在当前主会话的可信 Rust 内存中使用。
use super::*;
use crate::modelId::{isLinked, linkedPrefix as prefix};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};

/// 列目录时最多为关联站点多等多久，没读完的在后台继续。页面稍后会自己再取，先给手上有的；
/// 内核、手机和后台只取这一次，多等一会儿。
const pagePatience: Duration = Duration::from_secs(3);
const fullPatience: Duration = Duration::from_secs(15);
/// 排队用的名字：取来源列表，以及读某个关联的目录。换票直接用关联编号。
const listing: &str = "listing";
const reading: &str = "models ";

/// 当前主会话从关联来源读到的内容，退出或换账号时整个清掉。
#[derive(Default)]
pub(super) struct SourceCache {
    tokens: HashMap<String, CachedMemoryAccessToken>,
    owner: Option<DesktopAccountSnapshot>,
    rows: Reading<(Source, i64)>,
    models: HashMap<String, Reading<(String, Value)>>,
}

/// 读来的一份列表。没读成时留着上次的，只用来列出；发起调用前仍要求刚读过。
struct Reading<T> {
    items: Arc<Vec<T>>,
    /// 这份内容是什么时候开始读的，0 表示要重读。
    readAt: u64,
    /// 最近一次读完的时刻，没读成也算。
    doneAt: u64,
    failed: bool,
    /// 最近一次读成用了多少毫秒，从没读成过时为空。
    took: Option<u64>,
}

impl<T> Default for Reading<T> {
    fn default() -> Self {
        Self { items: Arc::default(), readAt: 0, doneAt: 0, failed: false, took: None }
    }
}

impl<T> Clone for Reading<T> {
    fn clone(&self) -> Self {
        Self { items: self.items.clone(), ..*self }
    }
}

impl<T> Reading<T> {
    /// 能不能不再读：`since` 之后读过的直接用；从 `waiting` 起排队期间别人读完的，成败都共用，不挨个再试一遍。
    fn settled(&self, since: u64, waiting: u64) -> Option<Result<Arc<Vec<T>>, DesktopAccountError>> {
        if self.readAt != 0 && self.readAt >= since || self.doneAt >= waiting && !self.failed {
            return Some(Ok(self.items.clone()));
        }
        (self.doneAt >= waiting).then(|| Err(invalid()))
    }

    /// 列目录时要不要先不等它。读成过的，上次没读成或读得太慢就先用手上的；从没读成过的没有可用的，只在刚失败过时不等。
    fn lagging(&self) -> bool {
        match self.took {
            Some(took) => self.failed || took > pagePatience.as_millis() as u64,
            None => self.failed && self.doneAt + gatewayModelsTtlMs > nowMillis(),
        }
    }

    fn settle(&mut self, startedAt: u64, found: Result<Vec<T>, DesktopAccountError>) -> Result<Arc<Vec<T>>, DesktopAccountError> {
        self.doneAt = nowMillis();
        self.failed = found.is_err();
        self.items = Arc::new(found?);
        self.readAt = startedAt;
        self.took = Some(self.doneAt.saturating_sub(startedAt));
        Ok(self.items.clone())
    }
}

impl SourceCache {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// 换了主会话就从头读，不把上一个账号的来源带过来。
    fn of(&mut self, snapshot: &DesktopAccountSnapshot) -> &mut Self {
        if self.owner.as_ref() != Some(snapshot) {
            self.owner = Some(snapshot.clone());
            self.rows = Reading::default();
            self.models.clear();
        }
        self
    }
}

/// 官方目录加上关联账号的文本模型。
pub struct TextModels {
    pub catalog: GatewayModelsResult,
    /// 还有关联站点一次都没读到，过一会儿再取就有。
    pub pending: bool,
}

#[derive(Clone)]
pub(crate) struct Choice {
    pub(crate) link: String,
    pub(crate) version: i64,
    pub(crate) entry: String,
}

impl Choice {
    fn key(&self) -> String {
        format!("{}:{}", self.link, self.version)
    }
    pub(crate) fn parse(value: &str) -> Result<Option<Self>, DesktopAccountError> {
        let Some(raw) = value.strip_prefix(prefix) else {
            return Ok(None);
        };
        let invalid = || DesktopAccountError::badRequest("关联来源编号无效，请重新选择");
        let mut parts = raw.splitn(3, ':');
        let link = parts.next().ok_or_else(invalid)?;
        let version = parts
            .next()
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|v| *v > 0)
            .ok_or_else(invalid)?;
        let entry = parts
            .next()
            .filter(|s| {
                !s.trim().is_empty()
                    && !isLinked(s)
                    && !s.starts_with("custom:")
                    && !isEmbeddingModelId(s)
            })
            .ok_or_else(invalid)?;
        if uuid::Uuid::parse_str(link)
            .map(|v| v.to_string())
            .as_deref()
            != Ok(link)
            || value.len() > 256
        {
            return Err(invalid());
        }
        Ok(Some(Self {
            link: link.to_owned(),
            version,
            entry: entry.to_owned(),
        }))
    }
}

#[derive(Deserialize)]
struct SourceList {
    sources: Vec<Source>,
}
#[derive(Clone, Deserialize)]
struct Source {
    sourceId: String,
    status: String,
    label: String,
    tenant: Option<Tenant>,
    account: Option<String>,
    version: Option<i64>,
    #[serde(default)]
    capabilities: Vec<String>,
}
/// 同一显示名使用能区分该组所有 UUID 的最短后缀。所有成员一起延长，结果不依赖到达顺序。
fn distinguishAccounts(entries: &mut [(Source, i64)]) {
    let mut groups = HashMap::<String, Vec<usize>>::new();
    for (index, (source, _)) in entries.iter().enumerate() {
        let name = source
            .account
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        groups.entry(name).or_default().push(index);
    }
    for (key, group) in groups {
        if !key.is_empty() && group.len() == 1 {
            continue;
        }
        // 上游编号进入列表前已经校验为规范的 36 位 ASCII UUID。
        let start = (0..=30)
            .rev()
            .find(|start| {
                let mut taken = HashSet::new();
                group
                    .iter()
                    .all(|&index| taken.insert(&entries[index].0.sourceId[*start..]))
            })
            .unwrap_or(0);
        for index in group {
            let src = &mut entries[index].0;
            let name = src
                .account
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .unwrap_or("站点账号");
            src.account = Some(format!("{} · {name}", &src.sourceId[start..]));
        }
    }
}

#[derive(Deserialize)]
struct SourceToken {
    accessToken: String,
    sourceId: String,
    version: i64,
    sessionId: String,
    userId: String,
    tenant: Tenant,
}
#[derive(Deserialize)]
struct SourceClaims {
    #[serde(flatten)]
    token: GatewayAccessClaims,
    linkId: String,
    linkVersion: i64,
    actorId: String,
}
#[derive(Deserialize)]
struct Directory {
    data: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    id: String,
    coda: Option<RawCodaModelExtension>,
}

fn invalid() -> DesktopAccountError {
    DesktopAccountError::unavailable("SOURCE_UNAVAILABLE", "该模型来源暂不可用，请刷新模型列表")
}

/// 站点目录里能用来对话的条目，编号已带上关联。
fn textEntries(link: &str, version: i64, directory: Directory) -> Vec<(String, Value)> {
    let namespace = format!("{prefix}{link}:{version}:");
    let mut entries = Vec::new();
    for item in directory.data {
        let Some(coda) = item.coda else { continue };
        let id = format!("{namespace}{}", item.id);
        if id.len() > 256
            || item.id.trim().is_empty()
            || isLinked(&item.id)
            || isEmbeddingModelId(&item.id)
            || coda
                .upstreamModelId
                .as_deref()
                .is_some_and(isEmbeddingModelId)
            || item.id.starts_with("custom:")
            || item.id.chars().any(char::is_control)
        {
            continue;
        }
        let mut meta = Value::Object(projectCodaGatewayMetadata(&id, coda));
        if meta["mediaType"] != "text" || meta["modelSpec"]["type"] != "text" {
            continue;
        }
        let name = meta["modelSpec"]["label"]
            .as_str()
            .filter(|s| !s.starts_with(prefix))
            .unwrap_or(&item.id)
            .to_owned();
        meta["sourceModelLabel"] = json!(name);
        entries.push((id, meta));
    }
    entries
}

/// 写上站点与账号名。同名账号用来区分的短码取决于整份来源列表，所以列出时才写。
fn labelled(src: &Source, mut meta: Value) -> Value {
    let site = src.label.trim();
    let account = src
        .account
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .unwrap_or(&src.sourceId[..6]);
    let name = meta["sourceModelLabel"].as_str().unwrap_or_default();
    meta["modelSpec"]["label"] = json!(format!("{name} · {site} · {account}"));
    meta["category"] = json!(format!("{site} · {account} · {}", gatewayGroupTitle(Some(&meta))));
    meta["sourceLabel"] = json!(site);
    meta["sourceAccount"] = json!(account);
    if let Some(tenant) = src.tenant {
        meta["sourceTenant"] = json!(tenant);
    }
    meta["sourceId"] = json!(src.sourceId);
    meta
}

impl DesktopAccountAuthority {
    pub(super) async fn verifySources(
        &self,
        token: &str,
        expected: &ExpectedIdentity<'_>,
    ) -> Result<u64, DesktopAccountError> {
        let parsed = jwt::inspectHeader(token, "at+jwt").map_err(|_| invalid())?;
        let keys = self.jwks.keysForKid(&self.ssoOrigin, &parsed.kid).await?;
        let c: GatewayAccessClaims = jwt::verifyAndDecode(&parsed, &keys).map_err(|_| invalid())?;
        let now = nowMillis() / 1000;
        if c.iss != self.issuer
            || c.aud != "codaSources"
            || c.azp != clientId
            || c.sub != expected.sub
            || c.sid != expected.sid
            || expected.tenant != Tenant::Coda
            || c.tenant != Tenant::Coda
            || !hasRequiredScope(&c.scope, "coda.sources")
            || !hasRequiredScope(&c.scope, "coda.gateway")
            || c.iat > now + 30
            || c.nbf > now + 30
            || c.exp <= now
            || c.exp > now + 330
        {
            return Err(invalid());
        }
        Ok(c.exp)
    }

    async fn sourceManager(
        &self,
        expected: &DesktopAccountSnapshot,
    ) -> Result<Zeroizing<String>, DesktopAccountError> {
        if expected.tenant != Tenant::Coda {
            return Err(invalid());
        }
        let (gateway, snap, _) = self
            .internalAccessToken(DesktopAudience::CodaGateway, Some(Tenant::Coda))
            .await?;
        if snap != *expected {
            return Err(invalid());
        }
        let granted = verifyGatewayAccessToken(
            &self.jwks,
            &self.ssoOrigin,
            &self.issuer,
            &gateway,
            Some(ExpectedIdentity {
                sub: &snap.userId,
                sid: &snap.sid,
                tenant: snap.tenant,
            }),
        )
        .await?;
        if !hasRequiredScope(&granted.scope, "coda.sources") {
            return Err(invalid());
        }
        let (token, actual, _) = self
            .internalAccessToken(DesktopAudience::CodaSources, Some(Tenant::Coda))
            .await?;
        if actual != *expected {
            return Err(invalid());
        }
        Ok(token)
    }

    async fn sourceRequest<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> Result<T, DesktopAccountError> {
        let directory = path == "/v1/models";
        let origin = if directory {
            &self.gatewayOrigin
        } else {
            &self.ssoOrigin
        };
        let url = Url::parse(&format!("{origin}{path}")).map_err(|_| invalid())?;
        let dest = connectOrigin(&url).await?;
        let request = if let Some(value) = body {
            dest.client
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .body(value.to_string())
        } else {
            dest.client.get(url)
        };
        let response = request
            .timeout(Duration::from_secs(15))
            .header(ACCEPT, "application/json")
            .header(ORIGIN, origin)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| invalid())?;
        if response.status().as_u16() == 401 && !directory {
            let hash = sha256Hex(token.as_bytes());
            self.invalidateAccessToken(DesktopAudience::CodaSources, Some(&hash))
                .await?;
        }
        if !response.status().is_success()
            || !response
                .remote_addr()
                .is_some_and(|a| dest.addresses.contains(&a))
        {
            return Err(invalid());
        }
        let bytes = readResponseBytesLimited(
            response,
            if directory {
                gatewayModelsMaxBytes
            } else if path == "/api/modelSources" {
                1024 * 1024
            } else {
                32 * 1024
            },
        )
        .await?;
        serde_json::from_slice(&bytes).map_err(|_| invalid())
    }

    /// 同一件事同时只做一次，后到的等前一次做完再看结果。不同关联互不等待。
    async fn sourceFlight(&self, key: &str) -> Arc<Mutex<()>> {
        let mut locks = self.sourceLocks.lock().await;
        locks.retain(|_, guard| guard.strong_count() != 0);
        let guard = locks.entry(key.to_owned()).or_default();
        guard.upgrade().unwrap_or_else(|| {
            let flight = Arc::new(Mutex::new(()));
            *guard = Arc::downgrade(&flight);
            flight
        })
    }

    async fn linkedToken(
        &self,
        selection: &Choice,
        snapshot: &DesktopAccountSnapshot,
    ) -> Result<Zeroizing<String>, DesktopAccountError> {
        let key = selection.key();
        // 同一关联串行换票，不让一个站点的等待占用其他账号的签发锁。
        let flight = self.sourceFlight(&key).await;
        let _single = flight.lock().await;
        self.assertAccountSnapshot(snapshot).await?;
        {
            let mut inner = self.stateLock.lock().await;
            inner.sourceCache.tokens.retain(|_, entry| {
                entry.sid == snapshot.sid
                    && entry.issuer == snapshot.issuer
                    && entry.tenant == snapshot.tenant
                    && entry.userId == snapshot.userId
                    && entry.epoch == snapshot.epoch
                    && entry.expiresAt > nowMillis() + accessRefreshWindowMs
            });
            if let Some(entry) = inner.sourceCache.tokens.get(&key) {
                return Ok(entry.token.clone());
            }
        }
        let manager = self.sourceManager(snapshot).await?;
        let result: SourceToken = self
            .sourceRequest(
                &format!("/api/modelSources/{}/token", selection.link),
                &manager,
                Some(json!({"version":selection.version})),
            )
            .await?;
        let token = Zeroizing::new(result.accessToken);
        let parsed = jwt::inspectHeader(&token, "coda-source+jwt").map_err(|_| invalid())?;
        let keys = self.jwks.keysForKid(&self.ssoOrigin, &parsed.kid).await?;
        let claims: SourceClaims = jwt::verifyAndDecode(&parsed, &keys).map_err(|_| invalid())?;
        let c = claims.token;
        let now = nowMillis() / 1000;
        if c.iss != self.issuer
            || c.aud != "codaGateway"
            || c.azp != clientId
            || c.scope != "coda.gateway"
            || c.familyId.is_some()
            || c.tenant == Tenant::Coda
            || c.tenant != result.tenant
            || c.sub != result.userId
            || c.sid != result.sessionId
            || uuid::Uuid::parse_str(&c.sid).is_err()
            || uuid::Uuid::parse_str(&c.sub).is_err()
            || c.exp <= now + 5
            || c.nbf > now + 30
            || c.iat > now + 30
            || c.exp > now + 330
            || claims.actorId != snapshot.userId
            || claims.linkId != selection.link
            || claims.linkVersion != selection.version
            || result.sourceId != selection.link
            || result.version != selection.version
        {
            return Err(invalid());
        }
        self.assertAccountSnapshot(snapshot).await?;
        let locks = self.sourceLocks.lock().await;
        if !locks
            .get(&key)
            .is_some_and(|guard| guard.ptr_eq(&Arc::downgrade(&flight)))
        {
            return Err(invalid());
        }
        let mut inner = self.stateLock.lock().await;
        if self.authEpoch.load(Ordering::SeqCst) != snapshot.epoch {
            return Err(invalid());
        }
        inner.sourceCache.tokens.insert(
            key,
            CachedMemoryAccessToken {
                token: token.clone(),
                expiresAt: c.exp * 1000,
                issuer: snapshot.issuer.clone(),
                userId: snapshot.userId.clone(),
                sid: snapshot.sid.clone(),
                tenant: snapshot.tenant,
                epoch: snapshot.epoch,
            },
        );
        Ok(token)
    }

    pub(crate) async fn textAccess(
        &self,
        tenant: Tenant,
        selection: Option<&Choice>,
    ) -> Result<
        (
            Zeroizing<String>,
            DesktopAccountSnapshot,
            DesktopAccountUser,
        ),
        DesktopAccountError,
    > {
        let (token, snap, user) = self
            .internalAccessToken(DesktopAudience::CodaGateway, Some(tenant))
            .await?;
        let Some(selection) = selection else {
            return Ok((token, snap, user));
        };
        if tenant != Tenant::Coda {
            return Err(invalid());
        }
        let source = self.linkedToken(selection, &snap).await?;
        Ok((source, snap, user))
    }

    /// 网关或站点不认这次调用：换掉凭据，来源和目录下次核对时重读。
    pub(crate) async fn forgetSource(&self, selection: &Choice, token: &str) {
        let key = selection.key();
        self.dropSourceToken(&key, token).await;
        let cache = &mut self.stateLock.lock().await.sourceCache;
        cache.rows.readAt = 0;
        if let Some(site) = cache.models.get_mut(&key) {
            site.readAt = 0;
        }
    }

    async fn dropSourceToken(&self, key: &str, token: &str) {
        let tokens = &mut self.stateLock.lock().await.sourceCache.tokens;
        if tokens.get(key).is_some_and(|v| v.token.as_str() == token) {
            tokens.remove(key);
        }
    }

    async fn linkedDirectory(
        &self,
        link: &str,
        version: i64,
        snapshot: &DesktopAccountSnapshot,
    ) -> Result<Directory, DesktopAccountError> {
        if uuid::Uuid::parse_str(link)
            .map(|id| id.to_string())
            .as_deref()
            != Ok(link)
            || version < 1
        {
            return Err(invalid());
        }
        let selection = Choice {
            link: link.to_owned(),
            version,
            entry: String::new(),
        };
        let token = self.linkedToken(&selection, snapshot).await?;
        let data: Directory = match self.sourceRequest("/v1/models", &token, None).await {
            Ok(data) => data,
            Err(error) => {
                self.dropSourceToken(&selection.key(), &token).await;
                return Err(error);
            }
        };
        if data.data.len() > gatewayModelsMaxItems {
            return Err(invalid());
        }
        Ok(data)
    }

    /// 已关联的来源。`since` 之后读过的直接用：取来源与换票共用每用户限频，不能每次调用都重读。
    async fn sourceRows(
        &self,
        snapshot: &DesktopAccountSnapshot,
        since: u64,
    ) -> Result<Arc<Vec<(Source, i64)>>, DesktopAccountError> {
        let waiting = nowMillis();
        let flight = self.sourceFlight(listing).await;
        let _single = flight.lock().await;
        self.assertAccountSnapshot(snapshot).await?;
        let known = self.stateLock.lock().await.sourceCache.of(snapshot).rows.settled(since, waiting);
        if let Some(known) = known {
            return known;
        }
        let startedAt = nowMillis();
        let found = self.fetchSources(snapshot).await;
        self.assertAccountSnapshot(snapshot).await?;
        let mut locks = self.sourceLocks.lock().await;
        let mut inner = self.stateLock.lock().await;
        if self.authEpoch.load(Ordering::SeqCst) != snapshot.epoch {
            return Err(invalid());
        }
        let cache = inner.sourceCache.of(snapshot);
        if let Ok(rows) = &found {
            let allowed: HashSet<String> = rows
                .iter()
                .map(|(s, v)| format!("{}:{v}", s.sourceId))
                .collect();
            // 撤销已解绑账号的缓存及还未写回的签发，其他账号的执行令牌继续可用。
            locks.retain(|key, _| key == listing || allowed.contains(key.trim_start_matches(reading)));
            cache.tokens.retain(|key, entry| {
                entry.epoch == snapshot.epoch && entry.sid == snapshot.sid && allowed.contains(key)
            });
            cache.models.retain(|key, _| allowed.contains(key));
        }
        cache.rows.settle(startedAt, found)
    }

    async fn fetchSources(
        &self,
        snapshot: &DesktopAccountSnapshot,
    ) -> Result<Vec<(Source, i64)>, DesktopAccountError> {
        let manager = self.sourceManager(snapshot).await?;
        let found: SourceList = self
            .sourceRequest("/api/modelSources", &manager, None)
            .await?;
        let mut unique = HashSet::new();
        let mut active = found
            .sources
            .into_iter()
            .filter_map(|src| {
                let version = src.version?;
                let usable = src.status == "active"
                    && src.capabilities.iter().any(|cap| cap == "text")
                    && version > 0
                    && uuid::Uuid::parse_str(&src.sourceId)
                        .is_ok_and(|id| id.to_string() == src.sourceId)
                    && src.tenant != Some(Tenant::Coda)
                    && !src.label.trim().is_empty()
                    && src.label.len() <= 256
                    && !src.label.chars().any(char::is_control)
                    && src
                        .account
                        .as_deref()
                        .is_none_or(|s| s.len() <= 512 && !s.chars().any(char::is_control));
                (usable && unique.insert(src.sourceId.clone())).then_some((src, version))
            })
            .collect::<Vec<_>>();
        distinguishAccounts(&mut active);
        Ok(active)
    }

    /// 一个关联账号的文本模型，`since` 之后读过的直接用。
    async fn siteModels(
        &self,
        link: &str,
        version: i64,
        snapshot: &DesktopAccountSnapshot,
        since: u64,
    ) -> Result<Arc<Vec<(String, Value)>>, DesktopAccountError> {
        let waiting = nowMillis();
        let key = format!("{link}:{version}");
        let flight = self.sourceFlight(&format!("{reading}{key}")).await;
        let _single = flight.lock().await;
        let known = self.stateLock.lock().await.sourceCache.of(snapshot).models.get(&key)
            .and_then(|site| site.settled(since, waiting));
        if let Some(known) = known {
            return known;
        }
        let startedAt = nowMillis();
        let found = self.linkedDirectory(link, version, snapshot).await;
        let mut inner = self.stateLock.lock().await;
        // 期间退出或换了账号，读到的不留给下一个会话。
        if self.authEpoch.load(Ordering::SeqCst) != snapshot.epoch {
            return Err(invalid());
        }
        let site = inner.sourceCache.of(snapshot).models.entry(key).or_default();
        site.settle(startedAt, found.map(|directory| textEntries(link, version, directory)))
    }

    /// 读一遍来源与各站目录。不必等的站点另起任务。
    async fn readSources(self: Arc<Self>, snapshot: DesktopAccountSnapshot, since: u64) {
        let Ok(rows) = self.sourceRows(&snapshot, since).await else {
            return;
        };
        let (lagging, steady): (Vec<_>, Vec<_>) = {
            let mut inner = self.stateLock.lock().await;
            let models = &inner.sourceCache.of(&snapshot).models;
            rows.iter()
                .map(|(src, version)| (src.sourceId.clone(), *version))
                .partition(|(link, version)| {
                    models
                        .get(&format!("{link}:{version}"))
                        .is_some_and(Reading::lagging)
                })
        };
        // 完成一个即补位，慢站点不会阻止下个目录开始。
        let read = |account: Arc<Self>, snapshot: DesktopAccountSnapshot, sites: Vec<(String, i64)>| async move {
            let (account, snapshot) = (&account, &snapshot);
            stream::iter(sites)
                .for_each_concurrent(4, |(link, version)| async move {
                    let _ = account.siteModels(&link, version, snapshot, since).await;
                })
                .await;
        };
        if !lagging.is_empty() {
            tokio::spawn(read(self.clone(), snapshot.clone(), lagging));
        }
        read(self, snapshot, steady).await;
    }

    /// 列出可选的文本模型：官方目录加上关联账号的。媒体、搜索、钱包及自动推荐保留主账号自己的目录。
    /// 关联站点没响应时不让整份目录等它，先给上次读到的。`partial` 表示调用方会看 `pending` 稍后再取。
    pub async fn listTextModels(
        self: &Arc<Self>,
        tenant: Option<Tenant>,
        fresh: bool,
        partial: bool,
    ) -> Result<TextModels, DesktopAccountError> {
        let mut catalog = self.listGatewayModels(tenant, fresh).await?;
        let mut pending = false;
        if catalog.stale != Some(true) && catalog.snapshot.tenant == Tenant::Coda {
            catalog.modelIds.retain(|id| !isLinked(id));
            let now = nowMillis();
            let since = if fresh { now } else { now.saturating_sub(gatewayModelsTtlMs) };
            let task = tokio::spawn(self.clone().readSources(catalog.snapshot.clone(), since));
            // 到时限只是不再等，任务照常读完：令牌轮换和缓存写回不能半途中断。
            let patience = if partial { pagePatience } else { fullPatience };
            let late = timeout(patience, task).await.is_err();
            let (rows, models) = {
                let mut inner = self.stateLock.lock().await;
                let cache = inner.sourceCache.of(&catalog.snapshot);
                (cache.rows.clone(), cache.models.clone())
            };
            let mut unread = rows.doneAt == 0;
            for (src, version) in rows.items.iter() {
                let Some(site) = models.get(&format!("{}:{version}", src.sourceId)) else {
                    unread = true;
                    continue;
                };
                for (id, meta) in site.items.iter() {
                    catalog.modelIds.push(id.clone());
                    catalog
                        .modelMetadata
                        .insert(id.clone(), labelled(src, meta.clone()));
                }
            }
            pending = late && unread;
        }
        self.assertAccountSnapshot(&catalog.snapshot).await?;
        Ok(TextModels { catalog, pending })
    }

    /// 发起调用前核对一个模型。关联模型只看它自己的来源，不读官方目录；来源与站点目录刚读过就不重读，
    /// 关联是否仍有效由网关在每次调用时核对。
    pub async fn textModel(
        &self,
        tenant: Option<Tenant>,
        fresh: bool,
        requested: &str,
    ) -> Result<GatewayModelsResult, DesktopAccountError> {
        let Some(choice) = Choice::parse(requested)? else {
            let mut main = self.listGatewayModels(tenant, fresh).await?;
            main.modelIds.retain(|id| !isLinked(id));
            self.assertAccountSnapshot(&main.snapshot).await?;
            return Ok(main);
        };
        if tenant.is_some_and(|t| t != Tenant::Coda) {
            return Err(invalid());
        }
        let (_, snapshot, user) = self
            .internalAccessToken(DesktopAudience::CodaGateway, Some(Tenant::Coda))
            .await?;
        let mut found = GatewayModelsResult {
            snapshot,
            user,
            modelIds: Vec::new(),
            modelMetadata: HashMap::new(),
            stale: None,
        };
        let since = nowMillis().saturating_sub(gatewayModelsTtlMs);
        let rows = self.sourceRows(&found.snapshot, since).await?;
        let row = rows
            .iter()
            .find(|(src, version)| src.sourceId == choice.link && *version == choice.version);
        if let Some((src, version)) = row {
            let entries = self
                .siteModels(&src.sourceId, *version, &found.snapshot, since)
                .await?;
            if let Some((id, meta)) = entries.iter().find(|(id, _)| id == requested) {
                found.modelIds.push(id.clone());
                found
                    .modelMetadata
                    .insert(id.clone(), labelled(src, meta.clone()));
            }
        }
        self.assertAccountSnapshot(&found.snapshot).await?;
        Ok(found)
    }
}
