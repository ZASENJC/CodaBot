//! 手机一侧的生活加密会话。每轮同步重新握手，使用临时密钥，结束即丢弃，不恢复旧会话。
use super::companion::Connection;
use crate::{
    continuity::{LifeLink, Link},
    life::{
        frame::{self, Envelope},
        sync::{Request, unverified},
    },
    turn::TurnError,
};
use coda_core::credentials::{deviceChannel::DeviceChannel, harnessDevice::DeviceKey};
use uuid::Uuid;

pub(super) struct Secure<'a> {
    connection: &'a Connection<'a>,
    session: Uuid,
    /// 任一步失败后收发不再对得上，整条会话作废，由下一轮重新握手。
    channel: tokio::sync::Mutex<Option<DeviceChannel>>,
}

/// 对面拿不出核对过的那把私钥。
fn stranger<E>(_: E) -> TurnError {
    TurnError {
        code: Some(unverified.to_owned()),
        ..TurnError::busy("电脑的身份与核对时不一致，请重新核对")
    }
}

fn broken<E>(_: E) -> TurnError {
    TurnError::busy("生活同步的加密会话已失效，请重新连接")
}

impl<'a> Secure<'a> {
    pub(super) async fn open(
        connection: &'a Connection<'a>,
        key: &DeviceKey,
        host: &str,
    ) -> Result<Self, TurnError> {
        let mut channel = key.channel(host).map_err(broken)?;
        let hello = channel.flush().map_err(broken)?;
        let session = Uuid::new_v4();
        let answer = exchange(connection, session, &hello).await?;
        channel.open(&answer).map_err(stranger)?;
        if !channel.ready() {
            return Err(stranger(()));
        }
        Ok(Self {
            connection,
            session,
            channel: tokio::sync::Mutex::new(Some(channel)),
        })
    }
}

async fn exchange(
    connection: &Connection<'_>,
    session: Uuid,
    bytes: &[u8],
) -> Result<Vec<u8>, TurnError> {
    let envelope = serde_json::to_value(Envelope::new(session, bytes)).map_err(broken)?;
    connection.fetch(envelope).await.map_err(|error| {
        // 密文之外的说明可能出自中继，不转述给本人。
        let message = match error.status.as_u16() {
            401 | 403 => "电脑没有批准这台手机，或授权已失效",
            409 if error.code.as_deref() == Some(unverified) => "请先在两台设备上核对校验码",
            409 => "生活同步的加密会话已失效，请重新连接",
            _ => "主工作机暂时无法连接",
        };
        frame::refused(TurnError {
            message: message.to_owned(),
            ..error
        })
    })
}

#[async_trait::async_trait]
impl LifeLink for Secure<'_> {
    async fn verify(&self) -> Result<(), TurnError> {
        self.connection.verify().await
    }

    async fn ask(&self, request: &Request, body: &[u8]) -> Result<Vec<u8>, TurnError> {
        let mut slot = self.channel.lock().await;
        let mut channel = slot.take().ok_or_else(|| broken(()))?;
        let sealed = channel
            .seal(&frame::encode(request, body)?)
            .map_err(broken)?;
        let answer = exchange(self.connection, self.session, &sealed).await?;
        let plain = channel.open(&answer).map_err(broken)?;
        *slot = Some(channel);
        frame::receive(&plain)
    }
}
