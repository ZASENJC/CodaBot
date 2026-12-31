//! 关联来源只参与显式文本模型选择。每条来源凭据仅在当前主会话的可信 Rust 内存中使用。
use super::*;
use serde_json::{Value, json};

const prefix: &str = "linked:";

pub(crate) fn isLinked(id: &str) -> bool {
    id.starts_with(prefix)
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
#[derive(Deserialize)]
struct Source {
    sourceId: String,
    status: String,
    label: String,
    version: Option<i64>,
    #[serde(default)]
    capabilities: Vec<String>,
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
            } else {
                32 * 1024
            },
        )
        .await?;
        serde_json::from_slice(&bytes).map_err(|_| invalid())
    }

    async fn linkedToken(
        &self,
        selection: &Choice,
        snapshot: &DesktopAccountSnapshot,
    ) -> Result<Zeroizing<String>, DesktopAccountError> {
        let _single = self.sourceLock.lock().await;
        self.assertAccountSnapshot(snapshot).await?;
        let key = selection.key();
        {
            let mut inner = self.stateLock.lock().await;
            inner.sourceCache.retain(|_, entry| {
                entry.sid == snapshot.sid
                    && entry.issuer == snapshot.issuer
                    && entry.tenant == snapshot.tenant
                    && entry.userId == snapshot.userId
                    && entry.epoch == snapshot.epoch
                    && entry.expiresAt > nowMillis() + accessRefreshWindowMs
            });
            if let Some(entry) = inner.sourceCache.get(&key) {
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
        let mut inner = self.stateLock.lock().await;
        if self.authEpoch.load(Ordering::SeqCst) != snapshot.epoch {
            return Err(invalid());
        }
        inner.sourceCache.insert(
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

    pub(crate) async fn forgetSource(&self, selection: &Choice, token: &str) {
        let mut inner = self.stateLock.lock().await;
        let key = selection.key();
        if inner
            .sourceCache
            .get(&key)
            .is_some_and(|v| v.token.as_str() == token)
        {
            inner.sourceCache.remove(&key);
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
                self.forgetSource(&selection, &token).await;
                return Err(error);
            }
        };
        if data.data.len() > gatewayModelsMaxItems {
            return Err(invalid());
        }
        Ok(data)
    }

    /// 只给文本选择器追加来源。媒体、搜索、钱包及自动推荐保留主账号自己的目录。
    pub async fn listTextModels(
        &self,
        tenant: Option<Tenant>,
        fresh: bool,
        requested: Option<&str>,
    ) -> Result<GatewayModelsResult, DesktopAccountError> {
        let choice = requested.map(Choice::parse).transpose()?.flatten();
        let mut main = if choice.is_some() {
            if tenant.is_some_and(|t| t != Tenant::Coda) {
                return Err(invalid());
            }
            // 已固定来源的请求无需读取官方模型目录。
            let (_, snapshot, user) = self
                .internalAccessToken(DesktopAudience::CodaGateway, Some(Tenant::Coda))
                .await?;
            GatewayModelsResult {
                snapshot,
                user,
                modelIds: Vec::new(),
                modelMetadata: HashMap::new(),
                stale: None,
            }
        } else {
            self.listGatewayModels(tenant, fresh).await?
        };
        if main.stale == Some(true) || main.snapshot.tenant != Tenant::Coda {
            self.assertAccountSnapshot(&main.snapshot).await?;
            return Ok(main);
        }
        main.modelIds.retain(|id| !isLinked(id));
        if requested.is_none() || choice.is_some() {
            let result = self.includeSources(&mut main, choice.as_ref()).await;
            self.assertAccountSnapshot(&main.snapshot).await?;
            if choice.is_some() {
                result?;
            }
        } else {
            self.assertAccountSnapshot(&main.snapshot).await?;
        }
        Ok(main)
    }

    async fn includeSources(
        &self,
        main: &mut GatewayModelsResult,
        choice: Option<&Choice>,
    ) -> Result<(), DesktopAccountError> {
        let manager = self.sourceManager(&main.snapshot).await?;
        let listing: SourceList = self
            .sourceRequest("/api/modelSources", &manager, None)
            .await?;
        {
            // 与签发共用锁，避免刷新列表后旧的签发响应重新填充缓存。
            let _single = self.sourceLock.lock().await;
            self.assertAccountSnapshot(&main.snapshot).await?;
            let mut inner = self.stateLock.lock().await;
            inner.sourceCache.retain(|key, entry| {
                entry.epoch != main.snapshot.epoch
                    || entry.sid != main.snapshot.sid
                    || listing.sources.iter().any(|src| {
                        src.status == "active"
                            && src.capabilities.iter().any(|cap| cap == "text")
                            && src.version.is_some_and(|version| {
                                *key == format!("{}:{version}", src.sourceId)
                            })
                    })
            });
        }
        for src in listing
            .sources
            .into_iter()
            .filter(|v| v.status == "active" && v.capabilities.iter().any(|s| s == "text"))
            .take(2)
        {
            let Some(version) = src.version else { continue };
            let label = src.label.trim();
            if label.is_empty() || label.len() > 256 || label.chars().any(char::is_control) {
                continue;
            }
            if let Some(c) = choice
                && (src.sourceId != c.link || version != c.version)
            {
                continue;
            }
            let data = match self
                .linkedDirectory(&src.sourceId, version, &main.snapshot)
                .await
            {
                Ok(data) => data,
                Err(_) if choice.is_none() => continue,
                Err(e) => return Err(e),
            };
            let namespace = format!("{prefix}{}:{version}:", src.sourceId);
            for item in data.data {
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
                    .unwrap_or(&item.id);
                meta["modelSpec"]["label"] = json!(format!("{label} · {name}"));
                meta["category"] = json!(format!("{} · {}", label, gatewayGroupTitle(Some(&meta))));
                meta["sourceId"] = json!(src.sourceId);
                main.modelIds.push(id.clone());
                main.modelMetadata.insert(id, meta);
            }
        }
        Ok(())
    }
}
