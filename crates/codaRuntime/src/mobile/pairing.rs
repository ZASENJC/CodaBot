//! 手机一侧的公钥核对。两端比较同一个校验码并各自确认后，手机才记下电脑的公钥，生活直连据此加密。
//! 对话接力不依赖核对结果。旧版电脑不认识核对步骤，仍按原来的校验码绑定。
//! 中继能改写电脑的任何答复，所以界面只显示本机推导的校验码和固定文案，不转述答复里的文字。
use super::{MobileHost, companion::Connection};
use crate::turn::TurnError;
use axum::{body::to_bytes, http::StatusCode};
use coda_core::{
    credentials::{
        devicePairing::{Answer, PhoneCheck, Place, Step},
        harnessDevice::DeviceKey,
    },
    desktopAccount::DesktopAccountSnapshot,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) const path: &str = "/api/bot/relay/pair";
// 比电脑保留待确认项的时间略短。
const window: Duration = Duration::from_secs(170);

pub(super) struct Checking {
    account: DesktopAccountSnapshot,
    device: String,
    check: PhoneCheck,
    /// 随绑定新电脑一起进行，电脑批准即表示那边也已确认。
    binding: bool,
    /// 本人已在手机上确认一致。
    confirmed: bool,
    /// 电脑答复那边也已确认。
    approved: bool,
    until: Instant,
}

impl Checking {
    pub(super) fn belongs(&self, connection: &Connection<'_>) -> bool {
        self.account == connection.account
            && self.device == connection.device()
            && self.until > Instant::now()
    }

    /// 等本人在手机上比较的校验码。
    pub(super) fn code(&self) -> Option<&str> {
        self.check.code().filter(|_| !self.confirmed)
    }

    /// 手机已确认，还在等电脑。
    #[cfg(feature = "bot")]
    pub(super) fn waiting(&self) -> bool {
        self.confirmed && !self.approved
    }
}

fn over() -> TurnError {
    TurnError::busy("核对已过期，请重新开始")
}

fn locked<E>(_: E) -> TurnError {
    TurnError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "设备密钥不可用，请解锁后重试",
    )
}

fn garbled<E>(_: E) -> TurnError {
    TurnError::new(StatusCode::BAD_GATEWAY, "电脑返回了无法识别的内容，请重新连接")
}

/// 配对和生活同步出错时显示的文案。答复里的说明可能出自中继，会被用来冒充校验码。
pub(super) fn explain(status: StatusCode) -> &'static str {
    match status.as_u16() {
        400 => "电脑没有接受这次请求，请重新开始",
        401 | 403 => "电脑没有批准这台手机，请稍后重新绑定",
        409 => "核对已过期或被电脑拒绝，请重新开始",
        429 => "申请过于频繁，请稍后再试",
        _ => "主工作机暂时无法连接",
    }
}

/// 旧版电脑的校验码是八位大写十六进制。纯数字的不显示，它可能是中继从电脑递来的新版校验码。
fn legacy(code: &str) -> Option<&str> {
    let hex = |byte: u8| byte.is_ascii_digit() || (b'A'..=b'F').contains(&byte);
    (code.len() == 8 && code.bytes().all(hex) && code.bytes().any(|byte| byte.is_ascii_uppercase()))
        .then_some(code)
}

/// 答复里可以采用的字段，其余一律丢弃。
#[derive(Deserialize)]
struct Received {
    status: Status,
    ticket: Option<String>,
    code: Option<String>,
    check: Option<Answer>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Status {
    Ready,
    Pending,
    Unbound,
}

/// 一次配对请求的结果。
pub(super) struct Outcome {
    pub status: Status,
    pub ticket: Option<String>,
    code: Option<String>,
    /// 校验码由本机推导，还要本人在手机上确认。
    compare: bool,
}

impl Outcome {
    /// 交给界面的内容，不含票据。
    pub(super) fn view(&self) -> Value {
        let mut value = json!({"status": match self.status {
            Status::Ready => "ready",
            Status::Pending => "pending",
            Status::Unbound => "unbound",
        }});
        if let Some(code) = &self.code {
            value["code"] = json!(code);
        }
        if self.compare {
            value["compare"] = json!(true);
        }
        value
    }
}

/// 没有进入比较环节的两种开始结果。
enum Started {
    Outdated,
    Granted(Outcome),
}

impl MobileHost {
    /// 与这台电脑的核对是否还在进行。
    #[cfg(feature = "bot")]
    pub(super) fn checkingWith(&self, connection: &Connection<'_>) -> bool {
        self.withCheck(connection, |_| ()).is_some()
    }

    /// 取出仍有效的核对。改动它的请求都持有配对锁，等待网络期间不会被别处换掉。
    fn withCheck<T>(
        &self,
        connection: &Connection<'_>,
        read: impl FnOnce(&mut Checking) -> T,
    ) -> Option<T> {
        let mut checking = self.companion.checking.lock();
        checking
            .as_mut()
            .filter(|checking| checking.belongs(connection))
            .map(read)
    }

    async fn pairRequest(
        &self,
        connection: &Connection<'_>,
        name: &str,
        bind: bool,
        step: Option<&Step>,
    ) -> Result<Received, TurnError> {
        let mut request = json!({"name": name, "bind": bind});
        if let Some(step) = step {
            request["check"] = json!(step);
        }
        let response = connection.send(path, request).await?;
        let bytes = to_bytes(response.into_body(), 32768).await.map_err(garbled)?;
        let mut reply: Value = serde_json::from_slice(&bytes).map_err(garbled)?;
        serde_json::from_value(reply["data"].take()).map_err(garbled)
    }

    async fn pairKey(&self, connection: &Connection<'_>) -> Result<Arc<DeviceKey>, TurnError> {
        self.signer
            .key(&self.remoteClient, &connection.account, connection.device())
            .await
    }

    /// 绑定新电脑。新版电脑一并核对公钥，旧版电脑退回原来的校验码，只能用于对话。
    /// `restart` 表示本人刚发起绑定，不是同一次绑定的后续询问。
    pub(super) async fn bindPair(
        &self,
        connection: &Connection<'_>,
        name: &str,
        restart: bool,
    ) -> Result<Outcome, TurnError> {
        if restart || self.withCheck(connection, |checking| checking.binding) != Some(true) {
            // 每次绑定都从头核对，不沿用以前记下的公钥，也不接着用上次没完成的核对。
            self.companion.checking.lock().take();
            self.pairKey(connection).await?.distrust().await.map_err(locked)?;
        }
        match self.advanceCheck(connection, name, true, false).await? {
            Some(outcome) => Ok(outcome),
            None => self.plainPair(connection, name, true).await,
        }
    }

    /// 不带核对步骤的配对请求。已绑定的电脑用它换取票据。
    pub(super) async fn plainPair(
        &self,
        connection: &Connection<'_>,
        name: &str,
        bind: bool,
    ) -> Result<Outcome, TurnError> {
        let reply = self.pairRequest(connection, name, bind, None).await?;
        let mut code = None;
        if reply.status == Status::Pending {
            let shown = reply.code.as_deref().and_then(legacy).ok_or_else(|| {
                TurnError::busy("这次的校验码不能使用。请先升级电脑上的 Coda，或三分钟后重新绑定")
            })?;
            code = Some(shown.to_owned());
        }
        if reply.status == Status::Ready {
            // 绑定中途退到后台时，由普通轮询得知电脑已经批准。
            self.withCheck(connection, |checking| checking.approved |= checking.binding);
            self.settleCheck(connection).await?;
        }
        Ok(Outcome { status: reply.status, ticket: reply.ticket, code, compare: false })
    }

    /// 两边都已确认时记下电脑的公钥，核对到此结束。中途放弃不会留下任何信任。
    async fn settleCheck(&self, connection: &Connection<'_>) -> Result<(), TurnError> {
        let finished = self.companion.checking.lock().take_if(|checking| {
            checking.confirmed && checking.approved && checking.belongs(connection)
        });
        let Some(finished) = finished else {
            return Ok(());
        };
        let key = self.pairKey(connection).await?;
        key.trust(finished.check.key()).await.map_err(locked)?;
        #[cfg(feature = "bot")]
        self.direct.trusted();
        Ok(())
    }

    /// 从头开始一次核对，双方都换新的随机数。返回空表示已经开始。
    async fn startCheck(
        &self,
        connection: &Connection<'_>,
        name: &str,
        bind: bool,
    ) -> Result<Option<Started>, TurnError> {
        self.companion.checking.lock().take();
        let key = self.pairKey(connection).await?;
        let reply = match self.pairRequest(connection, name, bind, Some(&Step::Start)).await {
            Err(error) if error.status == StatusCode::BAD_REQUEST => {
                return Ok(Some(Started::Outdated));
            }
            result => result?,
        };
        let opening = match (reply.status, reply.check.and_then(|answer| answer.opening)) {
            (_, Some(opening)) => opening,
            // 电脑仍批准着这台手机，重新绑定时直接放行，不必再核对。
            (Status::Ready, None) if bind => {
                return Ok(Some(Started::Granted(Outcome {
                    status: Status::Ready,
                    ticket: reply.ticket,
                    code: None,
                    compare: false,
                })));
            }
            (Status::Unbound, None) => {
                return Err(TurnError::busy(
                    "电脑已不再批准这台手机，请在对话标题菜单重新绑定主工作机",
                ));
            }
            _ => return Err(garbled(())),
        };
        let check = PhoneCheck::start(&key.publicKey(), opening).map_err(garbled)?;
        *self.companion.checking.lock() = Some(Checking {
            account: connection.account.clone(),
            device: connection.device().to_owned(),
            check,
            binding: bind,
            confirmed: false,
            approved: false,
            until: Instant::now() + window,
        });
        Ok(None)
    }

    /// 推进一次核对。没有进行中的核对，或本人要求重新开始时，从头开始。
    /// 电脑版本过旧、不认识核对步骤时返回空。
    pub(super) async fn advanceCheck(
        &self,
        connection: &Connection<'_>,
        name: &str,
        bind: bool,
        restart: bool,
    ) -> Result<Option<Outcome>, TurnError> {
        let reveal = |checking: &mut Checking| checking.check.reveal();
        let step = match self.withCheck(connection, reveal).filter(|_| !restart) {
            Some(step) => step,
            None => {
                match self.startCheck(connection, name, bind).await? {
                    Some(Started::Outdated) => return Ok(None),
                    Some(Started::Granted(outcome)) => return Ok(Some(outcome)),
                    None => {}
                }
                self.withCheck(connection, reveal).ok_or_else(over)?
            }
        };
        let result = self.pairRequest(connection, name, bind, Some(&step)).await;
        if result.as_ref().is_err_and(|error| matches!(error.status.as_u16(), 400 | 403 | 409)) {
            // 被拒绝或过期时作废，网络中断时保留。
            self.companion.checking.lock().take();
        }
        let reply = result?;
        let answer = reply.check.unwrap_or_default();
        let place = Place {
            account: &connection.account,
            host: connection.device(),
        };
        let approved = answer.approved || bind && reply.status == Status::Ready;
        let code = self
            .withCheck(connection, |checking| -> Result<_, TurnError> {
                if checking.check.code().is_none() {
                    let nonce = answer.nonce.as_deref().ok_or_else(over)?;
                    checking.check.finish(place, nonce).map_err(|_| {
                        TurnError::busy("校验信息前后不一致，可能有人冒充这台电脑，已停止核对")
                    })?;
                }
                checking.approved |= approved;
                Ok(checking.code().map(str::to_owned))
            })
            .ok_or_else(over)?;
        if code.is_err() {
            self.companion.checking.lock().take();
        }
        let code = code?;
        self.settleCheck(connection).await?;
        Ok(Some(Outcome {
            status: reply.status,
            ticket: reply.ticket,
            compare: code.is_some(),
            code,
        }))
    }

    /// 本人在手机上选了一致。`seen` 是屏幕上那组数字，与当前核对不符时要重新比较。
    pub(super) async fn acceptCheck(
        &self,
        connection: &Connection<'_>,
        seen: &str,
    ) -> Result<(), TurnError> {
        let matched = self.withCheck(connection, |checking| {
            let matched = checking.check.code() == Some(seen);
            checking.confirmed |= matched;
            matched
        });
        if !matched.ok_or_else(over)? {
            return Err(TurnError::busy("校验码已经变化，请按新的数字重新比较"));
        }
        self.settleCheck(connection).await
    }

    /// 本人放弃或选了不一致。电脑上的待确认项一起撤下，连不上时由它自己过期。
    pub(super) async fn abandonCheck(&self, connection: &Connection<'_>, name: &str) {
        let cancel = self.withCheck(connection, |checking| checking.check.cancel());
        self.companion.checking.lock().take();
        if let Some(step) = cancel {
            let _ = self.pairRequest(connection, name, false, Some(&step)).await;
        }
    }
}
