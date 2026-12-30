//! 生活同步只允许原生账号访问固定的 SSO 接口，令牌和上游错误体留在账号模块。
use super::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, DesktopAccountAuthority, DesktopAccountError,
    DesktopAccountSnapshot, DesktopAudience, Duration, Ordering, Tenant, Url, Zeroizing,
    connectOrigin, readResponseBytesLimited, serviceUnavailableMessage, sha256Hex,
    snapshotFromAccount,
};
use serde_json::Value;
use tokio::sync::watch;

const bodyLimit: usize = 24 * 1024 * 1024;

fn unavailable() -> DesktopAccountError {
    DesktopAccountError::unavailable("LIFE_SYNC_UNAVAILABLE", serviceUnavailableMessage)
}

impl DesktopAccountAuthority {
    /// 本机短事务在回填前复核。账号锁被登录、退出或令牌轮换占用时让本轮暂停。
    pub fn lifeSessionCurrent(&self, expected: &DesktopAccountSnapshot) -> bool {
        let Ok(inner) = self.stateLock.try_lock() else {
            return false;
        };
        let epoch = self.authEpoch.load(Ordering::SeqCst);
        self.signingOutCount.load(Ordering::SeqCst) == 0
            && !inner.refreshBlockedIssuers.contains(&self.issuer)
            && inner
                .loaded
                .as_ref()
                .and_then(|s| s.account.as_ref())
                .is_some_and(|account| {
                    snapshotFromAccount(&self.issuer, account, epoch) == *expected
                })
    }

    pub async fn lifeSync(
        &self,
        expected: &DesktopAccountSnapshot,
        body: &Value,
        mut revoked: watch::Receiver<()>,
    ) -> Result<Value, DesktopAccountError> {
        let changed = || DesktopAccountError::conflict("生活同步授权已变化");
        if expected.tenant != Tenant::Coda || expected.issuer != self.issuer {
            return Err(DesktopAccountError::forbidden(
                "请使用 Coda 自建账户同步生活数据",
            ));
        }
        self.assertAccountSnapshot(expected).await?;
        let audience = DesktopAudience::CodaLife;
        let (token, snapshot, _) = self
            .internalAccessToken(audience, Some(Tenant::Coda))
            .await
            .map_err(|err| match err.status() {
                400 | 403 => DesktopAccountError::lifeReauthorizationRequired(),
                _ => err,
            })?;
        if snapshot != *expected {
            return Err(changed());
        }
        let url = Url::parse(&format!("{}/api/desktop/life/sync", self.ssoOrigin))
            .map_err(|_| unavailable())?;
        let bytes = serde_json::to_vec(body).map_err(|_| unavailable())?;
        if bytes.len() > bodyLimit {
            return Err(DesktopAccountError::badRequest("同步内容过大"));
        }
        // 取消只覆盖网络交换，避免中断钥匙串里的刷新令牌轮换。
        let exchange = async {
            let dest = connectOrigin(&url).await?;
            self.assertAccountSnapshot(expected).await?;
            let header = Zeroizing::new(format!("Bearer {}", token.as_str()));
            let response = dest
                .client
                .post(url)
                .header(AUTHORIZATION, header.as_str())
                .header(ACCEPT, "application/json")
                .header(CONTENT_TYPE, "application/json")
                .body(bytes)
                .send()
                .await
                .map_err(|_| unavailable())?;
            match response.status().as_u16() {
                200 => {
                    let data = readResponseBytesLimited(response, bodyLimit).await?;
                    self.assertAccountSnapshot(expected).await?;
                    serde_json::from_slice(&data).map_err(|_| unavailable())
                }
                401 => {
                    let hash = sha256Hex(token.as_bytes());
                    self.invalidateAccessToken(audience, Some(&hash)).await?;
                    Err(DesktopAccountError::unauthorized(
                        "请重新登录 Coda 账户并授权生活同步",
                    ))
                }
                403 => Err(DesktopAccountError::forbidden("当前账号无权同步生活数据")),
                409 => Err(DesktopAccountError::withStatus(
                    409,
                    "LIFE_REVISION",
                    "同步版本已变化",
                )),
                429 => Err(DesktopAccountError::tooManyRequests(
                    "同步请求过于频繁，请稍后再试",
                )),
                400 | 413 => Err(DesktopAccountError::badRequest("同步内容不符合要求")),
                _ => Err(unavailable()),
            }
        };
        tokio::select! {
            biased;
            _ = revoked.changed() => Err(changed()),
            result = tokio::time::timeout(Duration::from_secs(120), exchange) => {
                result.map_err(|_| unavailable())?
            }
        }
    }
}
