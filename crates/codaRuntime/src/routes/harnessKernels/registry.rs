//! 标准 ACP 内核。发现候选与登记分开，页面回传标识和已展示的版本指纹，宿主自行解析来源。
use super::super::files::fsPath;
use super::{Control, jobs};
use coda_contracts::{AcpCandidates, AcpRegistry, AcpRegistryChange, AcpRegistryEntry};
use coda_local_kernel::{
    acp::{AcpError, AcpHub, AcpVendorId, KernelHub, generic::GenericVendor},
    kernels::ManagedRoot,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::{OwnedRwLockReadGuard, RwLock};

type Slot = Arc<RwLock<Option<KernelHub>>>;

#[derive(Default)]
pub(in crate::routes) struct Registry {
    hubs: parking_lot::Mutex<BTreeMap<String, Slot>>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    kernel: String,
    label: String,
    program: String,
    args: Vec<String>,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Local {
    id: String,
    name: String,
    program: PathBuf,
    #[serde(default)]
    args: Vec<String>,
}

type Entries = BTreeMap<String, Entry>;

fn invalid(message: impl Into<String>) -> AcpError {
    AcpError::bad("ACP_VENDOR_INVALID", message)
}

fn failed(err: impl std::fmt::Display) -> AcpError {
    AcpError::unavailable("KERNEL_REGISTRY_FAILED", err.to_string())
}

pub(in crate::routes) fn requireHarness(control: &Control) -> Result<ManagedRoot, AcpError> {
    #[cfg(feature = "harness")]
    if !control.desktopHost.isMobile() && super::super::workbench::relayHarnessAvailable(control) {
        return Ok(jobs::managedRoot(&control.data));
    }
    let _ = control;
    Err(invalid("请在本机桌面启用 Harness 后使用 ACP 内核"))
}

fn validId(id: &str) -> bool {
    (1..=48).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(in crate::routes) fn validKey(key: &str) -> bool {
    key.strip_prefix("ext-local-")
        .or_else(|| key.strip_prefix("ext-acp-"))
        .is_some_and(validId)
}

fn readJson<T: serde::de::DeserializeOwned + Default>(path: &Path) -> Result<T, AcpError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(err) => return Err(failed(err)),
    };
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return Err(invalid("清单须为 1 MiB 以内的普通文件"));
    }
    serde_json::from_slice(&fs::read(path).map_err(failed)?)
        .map_err(|err| invalid(format!("内核清单格式错误：{err}")))
}

fn entries(root: &ManagedRoot) -> Result<Entries, AcpError> {
    let path = root.0.join("registry.json");
    let _guard = fsPath::readLock(&path).map_err(|_| failed("暂时无法读取内核登记表"))?;
    readEntries(&path)
}

fn readEntries(path: &Path) -> Result<Entries, AcpError> {
    let entries: Entries = readJson(path)?;
    if entries.len() > 64
        || entries
            .iter()
            .any(|(key, item)| key != &item.kernel || !item.valid())
    {
        return Err(invalid("内核登记表无效"));
    }
    Ok(entries)
}

impl Entry {
    fn local(&self) -> bool {
        self.kernel.starts_with("ext-local-")
    }

    fn valid(&self) -> bool {
        validKey(&self.kernel)
            && (1..=96).contains(&self.label.trim().len())
            && !self.label.chars().any(char::is_control)
            && self.args.len() <= 2
            && self.args.iter().all(|arg| {
                matches!(
                    arg.as_str(),
                    "acp" | "--acp" | "--stdio" | "--experimental-acp" | "--acp-server"
                )
            })
            && if self.local() {
                let path = Path::new(&self.program);
                self.version.is_empty()
                    && path.is_absolute()
                    && self.program.len() <= 4096
                    && !self.program.chars().any(char::is_control)
                    && (!cfg!(windows)
                        || path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
            } else {
                jobs::validPackage(&self.program, &self.version)
            }
    }

    fn revision(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("仅含字符串");
        format!("{:x}", Sha256::digest(bytes))
    }

    fn describe(&self) -> AcpRegistryEntry {
        AcpRegistryEntry {
            kernel: self.kernel.clone(),
            label: self.label.clone(),
            revision: self.revision(),
            source: if self.local() { "local" } else { "npm" }.to_owned(),
            program: self.program.clone(),
            version: self.version.clone(),
            args: self.args.clone(),
        }
    }

    fn packageDir(&self, root: &ManagedRoot) -> PathBuf {
        root.0
            .join("packages")
            .join(&self.kernel)
            .join(self.revision())
    }

    fn adapter(&self, root: &ManagedRoot) -> Result<GenericVendor, AcpError> {
        let mut args = self.args.clone();
        let program = if self.local() {
            PathBuf::from(&self.program)
        } else {
            let (node, script) =
                jobs::packageEntry(root, &self.packageDir(root), &self.program, &self.version)?;
            args.insert(0, script);
            node
        };
        Ok(GenericVendor {
            key: self.kernel.clone(),
            program,
            args,
            version: self.version.clone(),
            controlDir: root.0.join("sessions").join(&self.kernel).join("control"),
        })
    }
}

fn custom(path: &Path) -> Result<Entries, AcpError> {
    let _guard = fsPath::readLock(path).map_err(|_| failed("暂时无法读取本机清单"))?;
    let mut result = Entries::new();
    for spec in readJson::<Vec<Local>>(path)? {
        if !spec.program.is_absolute() {
            return Err(invalid("自定义 ACP 程序须填写绝对路径"));
        }
        let program = dunce::canonicalize(&spec.program).map_err(failed)?;
        let entry = Entry {
            kernel: format!("ext-local-{}", spec.id),
            label: spec.name,
            program: program
                .to_str()
                .ok_or_else(|| invalid("程序路径须为 UTF-8"))?
                .to_owned(),
            args: spec.args,
            version: String::new(),
        };
        if !program.is_file()
            || !entry.valid()
            || result.insert(entry.kernel.clone(), entry).is_some()
        {
            return Err(invalid(format!(
                "自定义内核 {} 的标识、程序或参数无效，或标识重复",
                spec.id
            )));
        }
    }
    Ok(result)
}

async fn catalog() -> Result<Entries, AcpError> {
    let registry = jobs::officialCatalog().await?;
    let mut result = Entries::new();
    for agent in registry["agents"]
        .as_array()
        .ok_or_else(|| failed("ACP 目录格式错误"))?
    {
        let npx = &agent["distribution"]["npx"];
        let Some((package, version)) = npx["package"].as_str().and_then(|s| s.rsplit_once('@'))
        else {
            continue;
        };
        if !npx["env"].is_null() && !npx["env"].as_object().is_some_and(|env| env.is_empty()) {
            continue;
        }
        let args = match npx.get("args") {
            None => Vec::new(),
            Some(value) => match serde_json::from_value(value.clone()) {
                Ok(args) => args,
                Err(_) => continue,
            },
        };
        let id = agent["id"].as_str().unwrap_or_default();
        let entry = Entry {
            kernel: format!("ext-acp-{id}"),
            label: agent["name"].as_str().unwrap_or_default().to_owned(),
            program: package.to_owned(),
            version: version.to_owned(),
            args,
        };
        if entry.valid() && result.insert(entry.kernel.clone(), entry).is_some() {
            return Err(failed("ACP 目录存在重复的内核标识"));
        }
    }
    Ok(result)
}

pub(super) async fn candidates(control: &Control, official: bool) -> Result<Value, AcpError> {
    let root = requireHarness(control)?;
    let path = root.0.join("custom.json");
    let options = if official {
        catalog().await?
    } else {
        custom(&path)?
    };
    Ok(json!(AcpCandidates {
        candidates: options.values().map(Entry::describe).collect(),
        manifest: path.to_string_lossy().into_owned(),
    }))
}

impl Registry {
    pub(in crate::routes) fn list(&self, control: &Control) -> Result<Value, AcpError> {
        let root = requireHarness(control)?;
        let mut kernels = AcpVendorId::BUILTINS
            .iter()
            .map(|id| AcpRegistryEntry {
                kernel: id.asStr().to_owned(),
                label: id.displayName().to_owned(),
                source: "builtin".to_owned(),
                program: String::new(),
                args: Vec::new(),
                version: String::new(),
                revision: String::new(),
            })
            .collect::<Vec<_>>();
        kernels.extend(entries(&root)?.values().map(Entry::describe));
        Ok(json!(AcpRegistry { kernels }))
    }

    #[cfg(feature = "harness")]
    pub(in crate::routes) fn projectKernels(&self, control: &Control, directory: &str) -> Result<Vec<String>, AcpError> {
        let keys = entries(&requireHarness(control)?)?.into_keys().filter(|key| validKey(key)).collect();
        for slot in self.hubs.lock().values() {
            let hub = slot.try_read().map_err(|_| invalid("正在更新内核，请稍后再试"))?;
            if let Some(KernelHub::Acp(acp)) = hub.as_ref() && acp.projectBusy(directory) {
                return Err(AcpError::conflict("KERNEL_BUSY", "原文件夹有正在运行的会话"));
            }
        }
        Ok(keys)
    }

    pub(in crate::routes) async fn resolve(
        &self,
        control: &Control,
        key: &str,
    ) -> Result<OwnedRwLockReadGuard<Option<KernelHub>, KernelHub>, AcpError> {
        if !validKey(key) {
            return Err(invalid("未知的内核标识"));
        }
        let root = requireHarness(control)?;
        let slot = {
            let mut hubs = self.hubs.lock();
            if !hubs.contains_key(key) && !entries(&root)?.contains_key(key) {
                return Err(invalid("请先在设置中登记该内核"));
            }
            hubs.entry(key.to_owned()).or_default().clone()
        };
        let mut hub = slot.clone().read_owned().await;
        if hub.is_none() {
            drop(hub);
            let mut write = slot.write_owned().await;
            if write.is_none() {
                requireHarness(control)?;
                let entry = entries(&root)?
                    .remove(key)
                    .ok_or_else(|| invalid("该内核已被移除"))?;
                let vendor = entry.adapter(&root)?;
                let dir = root.0.join("sessions").join(key);
                let hub = AcpHub::new(
                    dir,
                    env!("CARGO_PKG_VERSION"),
                    Arc::new(vendor),
                );
                hub.setProjectHistory(control.kernels.history.clone());
                *write = Some(KernelHub::Acp(hub));
            }
            hub = tokio::sync::OwnedRwLockWriteGuard::downgrade(write);
        }
        Ok(OwnedRwLockReadGuard::map(hub, |value| {
            value.as_ref().expect("已创建中枢")
        }))
    }

    pub(super) async fn change(
        &self,
        control: &Control,
        change: AcpRegistryChange,
        job: &Arc<jobs::Job>,
    ) -> Result<Value, AcpError> {
        let root = requireHarness(control)?;
        let key = &change.kernel;
        if !validKey(key) || !matches!(change.action.as_str(), "register" | "remove") {
            return Err(invalid("无效的内核标识或动作"));
        }
        let previous = entries(&root)?.get(key).map(Entry::revision);
        if change.action == "register" && previous.as_deref() == Some(&change.revision) {
            return Ok(json!({ "ok": true }));
        }
        if previous != change.previous {
            return Err(AcpError::conflict(
                "KERNEL_BUSY",
                "登记状态已变更，请刷新后确认",
            ));
        }
        let replacement = if change.action == "remove" {
            if previous.as_ref() != Some(&change.revision) {
                return Err(invalid("请确认要移除的内核"));
            }
            None
        } else {
            let mut options = if key.starts_with("ext-local-") {
                custom(&root.0.join("custom.json"))?
            } else {
                catalog().await?
            };
            let entry = options
                .remove(key)
                .filter(|item| item.revision() == change.revision)
                .ok_or_else(|| invalid("来源已变更，请重新查看并确认内核"))?;
            if !entry.local() {
                jobs::installPackage(
                    job,
                    &root,
                    &entry.packageDir(&root),
                    &entry.program,
                    &entry.version,
                )
                .await?;
            }
            use coda_local_kernel::acp::AcpVendor;
            entry.adapter(&root)?.probe(&Default::default())?;
            Some(entry)
        };
        let slot = self.hubs.lock().entry(key.clone()).or_default().clone();
        let mut active = slot
            .try_write()
            .map_err(|_| AcpError::conflict("KERNEL_BUSY", "内核正在处理请求，请稍后操作"))?;
        if let Some(KernelHub::Acp(hub)) = active.as_ref() {
            hub.requireIdle()?;
        }
        // 下载不占用文件队列。提交时重读完整登记表，只变动刚核对的这一项。
        requireHarness(control)?;
        {
            let path = root.0.join("registry.json");
            let _guard = fsPath::writeLock(&[&path])
                .map_err(|_| AcpError::conflict("EBUSY", "内核登记表正在使用"))?;
            let mut next = readEntries(&path)?;
            if next.get(key).map(Entry::revision) != previous {
                return Err(AcpError::conflict(
                    "KERNEL_BUSY",
                    "登记状态已变更，请刷新后确认",
                ));
            }
            if let Some(entry) = replacement {
                next.insert(key.clone(), entry);
            } else {
                next.remove(key);
            }
            if next.len() > 64 {
                return Err(invalid("最多可登记 64 个内核"));
            }
            job.commitRegistry()?;
            crate::privateFile::writeAtomicFile(&path, &serde_json::to_vec(&next).map_err(failed)?)
                .map_err(failed)?;
        }
        if let Some(hub) = active.take() {
            hub.shutdown().await;
        }
        Ok(json!({ "ok": true }))
    }

    pub(in crate::routes) async fn shutdown(&self) {
        let slots = std::mem::take(&mut *self.hubs.lock());
        for slot in slots.into_values() {
            if let Some(hub) = slot.write().await.take() {
                hub.shutdown().await;
            }
        }
    }
}
