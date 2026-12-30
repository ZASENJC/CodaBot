//! 生活同步的 Apple 私有库。只有显式启用 CloudKit 的主应用链接原生桥。
use super::Result;
use crate::turn::TurnError;
use axum::http::StatusCode;
use serde_json::Value;

fn unavailable() -> TurnError {
    TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "此设备暂时无法使用生活 iCloud 同步")
}

pub(super) async fn account() -> super::Result<String> {
    native::account().await
}

pub(super) async fn exchange(
    account: &str,
    request: Value,
    check: impl Fn() -> Result<()> + Sync,
) -> Result<Value> {
    native::exchange(account, request, check).await
}

#[cfg(not(all(feature = "lifeCloudKit", any(target_os = "macos", target_os = "ios"))))]
mod native {
    use super::*;

    pub(super) async fn account() -> Result<String> {
        Err(unavailable())
    }

    pub(super) async fn exchange(
        _: &str,
        _: Value,
        _: impl Fn() -> Result<()> + Sync,
    ) -> Result<Value> {
        Err(unavailable())
    }
}

#[cfg(all(feature = "lifeCloudKit", any(target_os = "macos", target_os = "ios")))]
mod native {
    use super::*;
    use crate::life::{
        cloud::Item,
        cloudData::{fileLimit, hex, isFile, jsonLimit, uuid},
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::Deserialize;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::{ffi::c_void, ptr::NonNull, time::Duration};
    use tokio::{io::AsyncWriteExt, sync::oneshot};

    fn invalid() -> TurnError {
        TurnError::bad("生活 iCloud 同步请求无效")
    }

    fn conflict() -> TurnError {
        TurnError::busy("iCloud 记录已变化，请重新同步")
    }

    fn changed() -> TurnError {
        TurnError::new(StatusCode::UNAUTHORIZED, "iCloud 账户已变化，请重新核对同步账户")
    }

    fn validRevision(value: &str) -> bool {
        hex(value) || uuid(value)
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        action: String,
        scope: String,
        cursor: Option<String>,
        id: Option<String>,
        expected: Option<String>,
        revision: Option<String>,
        deleted: Option<bool>,
        content: Option<String>,
    }

    impl Request {
        fn parse(value: Value) -> Result<Self> {
            if value.as_object().is_none_or(|map| map.values().any(Value::is_null)) {
                return Err(invalid());
            }
            let request: Self = serde_json::from_value(value).map_err(|_| invalid())?;
            if !matches!(request.scope.as_str(), "preferences" | "wallets" | "entries" | "attachments") {
                return Err(invalid());
            }
            let noWriteFields = request.expected.is_none()
                && request.deleted.is_none()
                && request.content.is_none();
            let hasRecord = request.cursor.is_none()
                && request.id.as_deref().is_some_and(hex)
                && request.revision.as_deref().is_some_and(validRevision);
            let valid = match request.action.as_str() {
                "list" => {
                    noWriteFields && request.id.is_none() && request.revision.is_none()
                        && request.cursor.as_deref().is_none_or(hex)
                }
                "read" | "metadata" => hasRecord && noWriteFields,
                "put" => {
                    hasRecord && request.expected.as_deref().is_none_or(validRevision)
                        && request.deleted.unwrap_or(false) == request.content.is_none()
                }
                _ => false,
            };
            if !valid {
                return Err(invalid());
            }
            Ok(request)
        }

        fn limit(&self) -> usize {
            if self.id.as_deref().is_some_and(isFile) { fileLimit } else { jsonLimit }
        }

        fn decode(&mut self) -> Result<Vec<u8>> {
            let Some(encoded) = self.content.take() else {
                return Ok(Vec::new());
            };
            let tooLarge = || TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "生活 iCloud 同步内容过大");
            if encoded.len() > self.limit().div_ceil(3) * 4 {
                return Err(tooLarge());
            }
            let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
            if bytes.len() > self.limit() {
                return Err(tooLarge());
            }
            Ok(bytes)
        }
    }

    // 与 cloudKit.m 的 C 调用一一对应。单次交换独占原生会话和取回的 CKRecord 变更标记。
    #[repr(u8)]
    enum Operation {
        Identity,
        List,
        Fetch,
        Content,
        CreateZone,
        Save,
        Metadata,
    }

    type Reply = oneshot::Sender<(u16, Vec<u8>)>;
    type Callback = unsafe extern "C" fn(*mut c_void, u16, *const u8, usize);

    unsafe extern "C" {
        fn codaLifeOpen(config: *const u8, length: usize, callback: Callback) -> *mut c_void;
        fn codaLifePerform(
            session: *mut c_void, operation: u8, bytes: *const u8, length: usize, context: *mut c_void,
        );
        fn codaLifeClose(session: *mut c_void);
    }

    unsafe extern "C" fn complete(context: *mut c_void, status: u16, data: *const u8, length: usize) {
        // 原生端在同一把锁下取走一次 context，取消和换号也走这里。字节仅在回调期间借用。
        let reply = unsafe { Box::from_raw(context.cast::<Reply>()) };
        let result = if length == 0 {
            (status, Vec::new())
        } else if length > fileLimit || data.is_null() {
            (503, Vec::new())
        } else {
            (status, unsafe { std::slice::from_raw_parts(data, length) }.to_vec())
        };
        let _ = reply.send(result);
    }

    struct Session(NonNull<c_void>);

    // 句柄仅由本次 future 持有，原生桥支持跨线程取消，所有调用经 &mut self 串行。
    unsafe impl Send for Session {}

    impl Drop for Session {
        fn drop(&mut self) {
            unsafe { codaLifeClose(self.0.as_ptr()) };
        }
    }

    impl Session {
        fn open(request: Option<&Request>, size: usize) -> Result<Self> {
            let container = option_env!("CODA_LIFE_CLOUDKIT_CONTAINER")
                .filter(|name| name.starts_with("iCloud.") && name.len() > 7)
                .ok_or_else(unavailable)?;
            let mut config = json!({ "container": container });
            if let Some(request) = request {
                // 数字索引只用于定位，前 12 位十六进制可无损表示为 48 位整数。
                let prefix = match request.id.as_deref().or(request.cursor.as_deref()) {
                    Some(key) => {
                        let digits = key.get(..12).ok_or_else(invalid)?;
                        i64::from_str_radix(digits, 16).map_err(|_| invalid())?
                    }
                    None => 0,
                };
                config["scope"] = json!(&request.scope);
                config["prefix"] = json!(prefix);
                config["cursor"] = json!(request.cursor.as_deref().unwrap_or_default());
                config["id"] = json!(request.id.as_deref().unwrap_or_default());
                config["revision"] = json!(request.revision.as_deref().unwrap_or_default());
                config["deleted"] = json!(request.deleted.unwrap_or(false));
                config["size"] = json!(size);
            }
            let input = serde_json::to_vec(&config).map_err(|_| unavailable())?;
            let handle = unsafe { codaLifeOpen(input.as_ptr(), input.len(), complete) };
            NonNull::new(handle).map(Self).ok_or_else(unavailable)
        }

        async fn perform(&mut self, operation: Operation, input: &[u8]) -> Result<Vec<u8>> {
            let (sender, receiver) = oneshot::channel::<(u16, Vec<u8>)>();
            // 启动时原生端复制入参，并接管本次 sender，完成或关闭时交还给 complete。
            unsafe {
                codaLifePerform(
                    self.0.as_ptr(),
                    operation as u8,
                    input.as_ptr(),
                    input.len(),
                    Box::into_raw(Box::new(sender)).cast(),
                )
            };
            let (status, bytes) = receiver.await.map_err(|_| unavailable())?;
            match status {
                200 => Ok(bytes),
                401 => Err(changed()),
                403 => Err(TurnError::forbidden("iCloud 私有数据库访问受限")),
                404 => Err(TurnError::new(StatusCode::NOT_FOUND, "iCloud 记录不存在")),
                410 => Err(TurnError::new(StatusCode::GONE, "iCloud 记录区不存在")),
                409 => Err(conflict()),
                507 => Err(TurnError::new(StatusCode::INSUFFICIENT_STORAGE, "iCloud 存储空间不足")),
                _ => Err(unavailable()),
            }
        }

        async fn identity(&mut self) -> Result<String> {
            let bytes = tokio::time::timeout(
                Duration::from_secs(15),
                self.perform(Operation::Identity, &[]),
            )
            .await
            .map_err(|_| unavailable())??;
            Ok(format!("{:x}", Sha256::digest(bytes)))
        }

        async fn checkAccount(&mut self, expected: &str) -> Result<()> {
            if self.identity().await? != expected {
                return Err(changed());
            }
            Ok(())
        }

        async fn list(&mut self, request: &Request) -> Result<Value> {
            let bytes = match self.perform(Operation::List, &[]).await {
                Err(error) if error.status == StatusCode::GONE && request.cursor.is_none() => {
                    return Ok(json!({ "items": [] }));
                }
                result => result.map_err(zoneConflict)?,
            };
            let page: Value = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
            let items = page["items"].as_array()
                .filter(|items| items.len() <= 256)
                .ok_or_else(unavailable)?;
            let mut previous = request.cursor.clone().unwrap_or_default();
            for value in items {
                let item = Item::deserialize(value).map_err(|_| unavailable())?;
                if !hex(&item.id) || item.id <= previous {
                    return Err(unavailable());
                }
                previous = item.id;
            }
            match page["more"].as_bool() {
                Some(false) => Ok(json!({ "items": items })),
                Some(true) if !items.is_empty() => Ok(json!({ "items": items, "cursor": previous })),
                _ => Err(unavailable()),
            }
        }

        async fn fetch(&mut self, request: &Request, operation: Operation) -> Result<Option<Item>> {
            let bytes = match self.perform(operation, &[]).await {
                Err(error) if error.status == StatusCode::NOT_FOUND => return Ok(None),
                result => result?,
            };
            let item: Item = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
            item.validate(&request.scope)?;
            if request.id.as_ref() != Some(&item.id) {
                return Err(unavailable());
            }
            Ok(Some(item))
        }

        async fn content(&mut self, item: &Item) -> Result<Vec<u8>> {
            let bytes = self.perform(Operation::Content, &[]).await?;
            if bytes.len() != item.size as usize {
                return Err(unavailable());
            }
            Ok(bytes)
        }

        async fn metadata(&mut self, request: &Request) -> Result<Value> {
            let item = self.fetch(request, Operation::Metadata).await.map_err(zoneConflict)?
                .filter(|item| Some(&item.revision) == request.revision.as_ref())
                .ok_or_else(conflict)?;
            if item.deleted {
                self.fetch(request, Operation::Fetch).await.map_err(zoneConflict)?
                    .filter(|full| full.sameVersion(&item)).ok_or_else(conflict)?;
            }
            Ok(json!(item))
        }

        async fn read(&mut self, request: &Request) -> Result<Value> {
            let item = self.fetch(request, Operation::Fetch).await.map_err(zoneConflict)?
                .filter(|item| !item.deleted && Some(&item.revision) == request.revision.as_ref())
                .ok_or_else(conflict)?;
            Ok(json!({ "content": STANDARD.encode(self.content(&item).await?) }))
        }

        async fn replay(&mut self, item: &Item, request: &Request, bytes: &[u8]) -> Result<()> {
            if Some(&item.revision) != request.revision.as_ref()
                || item.deleted != request.deleted.unwrap_or(false)
                || item.size != bytes.len() as i64
            {
                return Err(conflict());
            }
            // 仅幂等重放才取完整记录。原生层同时验证墓碑不再携带正文或原件。
            let current = self.fetch(request, Operation::Fetch).await.map_err(zoneConflict)?
                .filter(|current| current.sameVersion(item)).ok_or_else(conflict)?;
            if !current.deleted && self.content(&current).await? != bytes {
                return Err(conflict());
            }
            Ok(())
        }

        async fn put(
            &mut self,
            account: &str,
            request: &Request,
            bytes: &[u8],
            check: &impl Fn() -> Result<()>,
        ) -> Result<Value> {
            let saved = json!({ "revision": request.revision });
            let current = match self.fetch(request, Operation::Metadata).await {
                Err(error) if error.status == StatusCode::GONE && request.expected.is_none() => {
                    self.checkAccount(account).await?;
                    check()?;
                    // 两台设备可能同时首次启用同一类别，建区竞争后也要重新取记录。
                    if let Err(error) = self.perform(Operation::CreateZone, &[]).await
                        && error.status != StatusCode::CONFLICT
                    {
                        return Err(error);
                    }
                    self.fetch(request, Operation::Metadata).await.map_err(zoneConflict)?
                }
                result => result.map_err(zoneConflict)?,
            };
            if let Some(item) = &current
                && Some(&item.revision) == request.revision.as_ref()
            {
                self.replay(item, request, bytes).await?;
                return Ok(saved);
            }
            if current.as_ref().map(|item| &item.revision) != request.expected.as_ref() {
                return Err(conflict());
            }

            // CKAsset 在修改完成前需要稳定的文件 URL。私有临时文件随本次 future 释放。
            let asset = if request.scope == "attachments" && request.deleted != Some(true) {
                let (file, path) = tempfile::NamedTempFile::new().map_err(|_| unavailable())?.into_parts();
                let mut output = tokio::fs::File::from_std(file);
                output.write_all(bytes).await.map_err(|_| unavailable())?;
                output.flush().await.map_err(|_| unavailable())?;
                Some(path)
            } else {
                None
            };
            self.checkAccount(account).await?;
            check()?;
            let input = asset.as_ref().map_or(bytes, |path| path.as_os_str().as_encoded_bytes());
            match self.perform(Operation::Save, input).await {
                Err(error) if error.status == StatusCode::CONFLICT => {
                    // 并发提交后只核对已保存的修订和内容，避免拿新 changeTag 重写。
                    let winner = self.fetch(request, Operation::Metadata).await
                        .map_err(zoneConflict)?
                        .ok_or_else(conflict)?;
                    self.replay(&winner, request, bytes).await?;
                }
                result => {
                    result.map_err(zoneConflict)?;
                }
            }
            Ok(saved)
        }
    }

    fn zoneConflict(error: TurnError) -> TurnError {
        if error.status == StatusCode::GONE { conflict() } else { error }
    }

    pub(super) async fn account() -> Result<String> {
        Session::open(None, 0)?.identity().await
    }

    pub(super) async fn exchange(
        account: &str,
        request: Value,
        check: impl Fn() -> Result<()> + Sync,
    ) -> Result<Value> {
        if !hex(account) {
            return Err(changed());
        }
        let mut request = Request::parse(request)?;
        let bytes = request.decode()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut session = Session::open(Some(&request), bytes.len())?;
            session.checkAccount(account).await?;
            check()?;
            let response = match request.action.as_str() {
                "list" => session.list(&request).await?,
                "metadata" => session.metadata(&request).await?,
                "read" => session.read(&request).await?,
                "put" => session.put(account, &request, &bytes, &check).await?,
                _ => return Err(invalid()),
            };
            session.checkAccount(account).await?;
            check()?;
            Ok(response)
        })
        .await
        .map_err(|_| unavailable())?
    }
}
