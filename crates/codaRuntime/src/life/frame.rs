//! 生活直连在加密通道里的消息格式。动作名、错误说明和正文都在密文内，外层请求只有会话编号和密文。
use super::{Result, TurnError, serviceError};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

const operation: &str = "lifeChannel";

/// 对端不认识加密通道或其中的动作，通常是版本过旧。
pub(crate) const incompatible: &str = "LIFE_INCOMPATIBLE";

pub(crate) fn broken() -> TurnError {
    TurnError::bad("设备同步数据无效，保留两端原内容")
}

/// 对端以 400 拒绝时，标记为版本不一致。
pub(crate) fn refused(error: TurnError) -> TurnError {
    let code = (error.status == StatusCode::BAD_REQUEST).then(|| incompatible.to_owned());
    TurnError {
        code: code.or(error.code),
        ..error
    }
}

/// 放在对话同步请求里的一段加密数据。换了会话编号就是重新握手。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Envelope {
    op: String,
    pub session: Uuid,
    data: String,
}

/// 电脑收到的一条对话同步请求。
#[cfg(feature = "harness")]
pub(crate) enum Incoming {
    Sealed(Envelope),
    /// 旧版手机未加密的生活请求，内容不再处理。
    Legacy,
    Other(serde_json::Value),
}

impl Envelope {
    pub fn new(session: Uuid, bytes: &[u8]) -> Self {
        Self {
            op: operation.to_owned(),
            session,
            data: STANDARD.encode(bytes),
        }
    }

    #[cfg(feature = "harness")]
    pub fn bytes(&self) -> Result<Vec<u8>> {
        STANDARD.decode(&self.data).map_err(|_| broken())
    }

    /// 从对话同步请求里分出生活数据，其余原样交回。
    #[cfg(feature = "harness")]
    pub fn sort(input: serde_json::Value) -> Result<Incoming> {
        match input["op"].as_str() {
            Some(operation) => serde_json::from_value(input)
                .map(Incoming::Sealed)
                .map_err(|_| broken()),
            Some("life") => Ok(Incoming::Legacy),
            _ => Ok(Incoming::Other(input)),
        }
    }
}

/// 头部和正文各带长度。中继在加密记录的边界截断时，加密层看不出来，由长度发现。
pub(crate) fn encode(head: &impl Serialize, body: &[u8]) -> Result<Vec<u8>> {
    let head = serde_json::to_vec(head).map_err(|_| serviceError())?;
    let mut frame = Vec::with_capacity(8 + head.len() + body.len());
    for part in [head.as_slice(), body] {
        let size = u32::try_from(part.len()).map_err(|_| serviceError())?;
        frame.extend_from_slice(&size.to_be_bytes());
    }
    frame.extend_from_slice(&head);
    frame.extend_from_slice(body);
    Ok(frame)
}

pub(crate) fn decode<T: DeserializeOwned>(frame: &[u8]) -> Result<(T, &[u8])> {
    let (sizes, rest) = frame.split_first_chunk::<8>().ok_or_else(broken)?;
    let [a, b, c, d, e, f, g, h] = *sizes;
    let size = |bytes| usize::try_from(u32::from_be_bytes(bytes)).map_err(|_| broken());
    let (head, body) = (size([a, b, c, d])?, size([e, f, g, h])?);
    if head.checked_add(body) != Some(rest.len()) {
        return Err(broken());
    }
    let (head, body) = rest.split_at(head);
    Ok((serde_json::from_slice(head).map_err(|_| broken())?, body))
}

/// 电脑答复的头部。错误也经加密通道返回，中继改不了。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Status {
    code: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

#[cfg(feature = "harness")]
pub(crate) fn reply(result: Result<Vec<u8>>) -> Result<Vec<u8>> {
    let (code, message, body) = match result {
        Ok(body) => (200, None, body),
        Err(error) => (error.status.as_u16(), Some(error.message), Vec::new()),
    };
    encode(&Status { code, message }, &body)
}

pub(crate) fn receive(frame: &[u8]) -> Result<Vec<u8>> {
    let (status, body) = decode::<Status>(frame)?;
    if status.code == 200 {
        return Ok(body.to_vec());
    }
    let code = StatusCode::from_u16(status.code).map_err(|_| broken())?;
    Err(refused(TurnError::new(code, status.message.unwrap_or_default())))
}
