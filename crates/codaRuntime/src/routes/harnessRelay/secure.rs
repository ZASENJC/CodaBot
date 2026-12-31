//! 电脑一侧的生活加密会话。只应答互相核对过公钥的手机，明文只在本进程内出现。
//! 会话随这台手机的票据存在内存里，撤销、换号、关闭接力或空闲过期时一起作废。
use super::{access::Client, bot::binary, denied, *};
use crate::life::{
    frame::{self, Envelope},
    sync,
};
use coda_core::credentials::{VaultError, deviceChannel::DeviceChannel};

pub(super) struct Session {
    id: Uuid,
    channel: DeviceChannel,
}

fn unverified() -> Fail {
    TurnError {
        code: Some(sync::unverified.to_owned()),
        ..TurnError::busy("请先在两台设备上核对校验码")
    }
    .into()
}

/// 内容被改、顺序错乱或会话已换。手机重新握手后从上次确认的位置继续。
fn broken(_: VaultError) -> Fail {
    TurnError::busy("生活同步的加密会话已失效，请重新连接").into()
}

pub(super) async fn serve(
    control: &Control,
    snapshot: &DesktopAccountSnapshot,
    client: &Client,
    peer: String,
    envelope: Envelope,
) -> Result<Out, Fail> {
    let bytes = envelope.bytes()?;
    // 收发必须交替，同一台手机的请求逐个处理。会话先取出，任何一步失败都不再放回。
    let mut slot = client.life.lock().await;
    let kept = slot.take().filter(|session| session.id == envelope.session);
    let mut session = match kept {
        Some(session) => session,
        None => {
            let key = control
                .botRelay
                .channelKey(snapshot, &client.key)
                .ok_or_else(unverified)?;
            Session {
                id: envelope.session,
                channel: key.channel(&client.key).map_err(broken)?,
            }
        }
    };
    let request = session.channel.open(&bytes).map_err(broken)?;
    let answer = if request.is_empty() {
        session.channel.flush().map_err(broken)?
    } else {
        sync::outdated(&peer, false);
        let (data, cancel) = (control.data.clone(), client.cancel.clone());
        let result = tokio::task::spawn_blocking(move || {
            let (request, body) = frame::decode(&request)?;
            sync::exchange(&data, &peer, request, body, &cancel)
        })
        .await
        .map_err(|_| unavailable())?;
        session
            .channel
            .seal(&frame::reply(result)?)
            .map_err(broken)?
    };
    // 处理期间可能已被撤销或换号。
    if !control.botRelay.valid(snapshot, client) {
        return Err(denied());
    }
    *slot = Some(session);
    binary(answer)
}
