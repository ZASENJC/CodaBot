//! 将通过校验的用户输入同时投影成 ACP 内容和本地展示附件，不持有连接与会话。
use super::AcpError;
use super::api::{AcpMessageAttachment, AcpPromptAttachment, ResourceBody};
use crate::titleText;
use base64::Engine as _;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const maxFileAttachmentBytes: u64 = 512 * 1024;
const maxBinaryFileAttachmentBytes: u64 = 10 * 1024 * 1024;
const maxImageAttachmentBase64Bytes: usize = 22 * 1024 * 1024;
const maxAudioAttachmentBase64Bytes: usize = 22 * 1024 * 1024;
const plainImages: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

const linkHead: &str = "[resource_link name=";

/// 文件引用写成一行，格式与 `dsh` 自己写进对话的相同。
fn fileLink(name: &str, uri: &str) -> String {
    format!("\n{linkHead}{} uri={}]\n", json!(name), json!(uri))
}

fn parseLink(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix(linkHead)?.strip_suffix(']')?;
    let mut names = serde_json::Deserializer::from_str(rest).into_iter::<String>();
    let name = names.next()?.ok()?;
    let uri = serde_json::from_str(rest[names.byte_offset()..].strip_prefix(" uri=")?).ok()?;
    Some((name, uri))
}

/// 从首条提问来的标题：去掉文件引用。标题里引用和正文挤在一行，还可能被截断。
pub(super) fn plainTitle(text: &str) -> String {
    let mut rest = titleText(text);
    let mut kept = String::new();
    while let Some(at) = rest.find(linkHead) {
        kept.push_str(&rest[..at]);
        rest = rest[at..].split_once("\"]").map_or("", |(_, after)| after);
    }
    kept.push_str(rest);
    if let Some(at) = kept.rfind('[').filter(|at| linkHead.starts_with(kept[*at..].trim_end_matches(['…', '.']))) {
        kept.truncate(at);
    }
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 从提问里取出文件引用，还原成附件。
pub(super) fn takeLinks(directory: &str, text: &str) -> (String, Vec<AcpMessageAttachment>) {
    let mut files = Vec::new();
    let mut kept = Vec::new();
    for line in text.lines() {
        let Some((name, uri)) = parseLink(line) else {
            kept.push(line);
            continue;
        };
        let path = uri.strip_prefix("file://").map(|full| {
            Path::new(full).strip_prefix(directory).unwrap_or(Path::new(full)).to_string_lossy().into_owned()
        });
        files.push(AcpMessageAttachment { kind: "file".to_owned(), name, path, mimeType: None });
    }
    if files.is_empty() { (text.to_owned(), files) } else { (kept.join("\n").trim().to_owned(), files) }
}

/// 组装发给 ACP `session/prompt` 的内容块：校验图片与工作区文件边界（防越界读取）。
/// `plain` 时内核只收文本与图片：引用的文件给出路径，由它自己读。
pub(super) fn buildPromptBlocks(
    directory: &str,
    text: &str,
    attachments: &[AcpPromptAttachment],
    plain: bool,
) -> Result<(Vec<Value>, Vec<AcpMessageAttachment>), AcpError> {
    let mut blocks = Vec::new();
    let mut display = Vec::new();
    let root = coda_core::path::canonicalizePath(Path::new(directory))
        .map_err(|_| AcpError::bad("PATH_INVALID", "会话工作区目录无效"))?;

    if !text.trim().is_empty() {
        blocks.push(json!({ "type": "text", "text": text }));
    }

    for attachment in attachments {
        match attachment {
            AcpPromptAttachment::Image {
                data,
                mimeType,
                name,
            } => {
                let mime = mimeType.trim();
                if !mime.starts_with("image/") || data.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "图片附件格式无效"));
                }
                if plain && !plainImages.contains(&mime) {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "只支持 PNG、JPEG、WebP 和 GIF 图片"));
                }
                if data.len() > maxImageAttachmentBase64Bytes {
                    return Err(AcpError::bad(
                        "ATTACHMENT_TOO_LARGE",
                        "图片附件超过大小上限",
                    ));
                }
                blocks.push(json!({
                    "type": "image",
                    "data": data,
                    "mimeType": mime,
                }));
                display.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name: name.clone().unwrap_or_else(|| "image".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Audio {
                data,
                mimeType,
                name,
            } => {
                let mime = mimeType.trim();
                if !mime.starts_with("audio/") || data.is_empty() {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "音频附件格式无效"));
                }
                if plain {
                    return Err(AcpError::bad("ATTACHMENT_INVALID", "这个内核不能听音频"));
                }
                if data.len() > maxAudioAttachmentBase64Bytes {
                    return Err(AcpError::bad(
                        "ATTACHMENT_TOO_LARGE",
                        "音频附件超过大小上限",
                    ));
                }
                blocks.push(json!({
                    "type": "audio",
                    "data": data,
                    "mimeType": mime,
                }));
                display.push(AcpMessageAttachment {
                    kind: "audio".to_owned(),
                    name: name.clone().unwrap_or_else(|| "audio".to_owned()),
                    path: None,
                    mimeType: Some(mime.to_owned()),
                });
            }
            AcpPromptAttachment::Resource { name, uri, mimeType, body } => {
                blocks.push(match body {
                    ResourceBody::Text(text) if plain => {
                        json!({ "type": "text", "text": format!("\n附件「{name}」的内容：\n\n{text}\n") })
                    }
                    ResourceBody::Blob(data) if plain && plainImages.contains(&mimeType.as_str()) => {
                        json!({ "type": "image", "data": data, "mimeType": mimeType })
                    }
                    ResourceBody::Blob(_) if plain => {
                        return Err(AcpError::bad("ATTACHMENT_INVALID", format!("这个内核读不了附件「{name}」")));
                    }
                    ResourceBody::Text(text) => {
                        json!({ "type": "resource", "resource": { "uri": uri, "mimeType": mimeType, "text": text } })
                    }
                    ResourceBody::Blob(data) => {
                        json!({ "type": "resource", "resource": { "uri": uri, "mimeType": mimeType, "blob": data } })
                    }
                });
                display.push(AcpMessageAttachment {
                    kind: "file".into(), name: name.clone(), path: None, mimeType: Some(mimeType.clone()),
                });
            }
            AcpPromptAttachment::File { path } => {
                let rel = path.trim();
                if rel.is_empty() {
                    continue;
                }
                let candidate = if Path::new(rel).is_absolute() {
                    PathBuf::from(rel)
                } else {
                    root.join(rel)
                };
                let canonical = coda_core::path::canonicalizePath(&candidate).map_err(|_| {
                    AcpError::notFound("FILE_NOT_FOUND", format!("找不到引用文件：{rel}"))
                })?;
                if !canonical.starts_with(&root) || !canonical.is_file() {
                    return Err(AcpError::bad(
                        "PATH_INVALID",
                        format!("只允许附加当前工作区内的文件：{rel}"),
                    ));
                }
                let meta = std::fs::metadata(&canonical).map_err(|_| {
                    AcpError::bad("FILE_READ_FAILED", format!("无法读取文件：{rel}"))
                })?;
                let uri = format!("file://{}", canonical.to_string_lossy());
                let displayRel = canonical
                    .strip_prefix(&root)
                    .unwrap_or(&canonical)
                    .to_string_lossy()
                    .into_owned();
                let fileName = canonical
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| displayRel.clone());
                if plain {
                    blocks.push(json!({ "type": "text", "text": fileLink(&fileName, &uri) }));
                    display.push(AcpMessageAttachment {
                        kind: "file".to_owned(),
                        name: fileName,
                        path: Some(displayRel),
                        mimeType: None,
                    });
                    continue;
                }
                if let Some(binaryMime) = binaryMimeForPath(&canonical) {
                    if meta.len() > maxBinaryFileAttachmentBytes {
                        return Err(AcpError::bad(
                            "ATTACHMENT_TOO_LARGE",
                            format!("文件 {rel} 超过 10 MiB 引用上限"),
                        ));
                    }
                    let rawBytes = std::fs::read(&canonical).map_err(|_| {
                        AcpError::bad("FILE_READ_FAILED", format!("无法读取文件：{rel}"))
                    })?;
                    let blob = base64::engine::general_purpose::STANDARD.encode(rawBytes);
                    blocks.push(json!({
                        "type": "resource",
                        "resource": {
                            "uri": uri,
                            "blob": blob,
                            "mimeType": binaryMime,
                        }
                    }));
                    display.push(AcpMessageAttachment {
                        kind: "file".to_owned(),
                        name: fileName,
                        path: Some(displayRel),
                        mimeType: Some(binaryMime.to_owned()),
                    });
                } else {
                    if meta.len() > maxFileAttachmentBytes {
                        return Err(AcpError::bad(
                            "ATTACHMENT_TOO_LARGE",
                            format!("文件 {rel} 超过 512 KiB 引用上限"),
                        ));
                    }
                    let content = std::fs::read_to_string(&canonical).map_err(|_| {
                        AcpError::bad(
                            "FILE_READ_FAILED",
                            format!("文件 {rel} 不是有效的 UTF-8 文本"),
                        )
                    })?;
                    blocks.push(json!({
                        "type": "resource",
                        "resource": {
                            "uri": uri,
                            "text": content,
                            "mimeType": "text/plain",
                        }
                    }));
                    display.push(AcpMessageAttachment {
                        kind: "file".to_owned(),
                        name: fileName,
                        path: Some(displayRel),
                        mimeType: Some("text/plain".to_owned()),
                    });
                }
            }
        }
    }

    Ok((blocks, display))
}

fn binaryMimeForPath(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some("application/pdf"),
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "mp3" => Some("audio/mpeg"),
        "wav" => Some("audio/wav"),
        "ogg" => Some("audio/ogg"),
        "m4a" => Some("audio/mp4"),
        "flac" => Some("audio/flac"),
        "mp4" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mov" => Some("video/quicktime"),
        _ => None,
    }
}
