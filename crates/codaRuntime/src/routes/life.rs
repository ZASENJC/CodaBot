#![allow(non_snake_case, non_upper_case_globals)]
use super::{Caller, Control, Reply, guard, unavailable};
use crate::{life, turn::TurnError};
use serde_json::{Map, Value};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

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

pub(super) async fn handle(control: &Control, caller: &Caller, input: Map<String, Value>) -> Reply {
    guard::strictLocalWith(caller, "请在本机生活页面操作")?;
    if caller.agentOperation {
        return Err(TurnError::forbidden("请使用生活工具").into());
    }
    let command: coda_contracts::LifeCommand = serde_json::from_value(Value::Object(input))
        .map_err(|_| TurnError::bad("生活操作参数无效"))?;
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
        if command.action == "suggest"
            && command.text.is_none()
            && let Some(upload) = &command.upload
        {
            command.text = Some(life::assets::recognize(upload, control.systemOcrBin()).await?);
        }
        command
    };
    let result = life::run(control.data.clone(), command, life::Access::Page, None).await?;
    Ok((
        serde_json::to_value(result).map_err(|_| unavailable())?,
        "成功",
    ))
}
