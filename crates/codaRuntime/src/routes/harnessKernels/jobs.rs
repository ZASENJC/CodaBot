//! 内核安装任务：每个内核同时最多一个，前端轮询状态。跨应用（Coda Bot 与独立的 Harness、Science）用用户级文件锁互斥。
use super::{PluginRequest, PluginVerb, Target, releases};
use sha2::{Digest, Sha256};
use crate::routes::verifiedDownload::{downloadClient, fetchFile};
use coda_local_kernel::{
    acp::{
        AcpError, AcpVendorId, KernelHub,
        agy::resolveAgyBinary,
        api::AcpSettingsUpdateRequest,
        dsh::{dshCommand, probeVersion, resolveDshBinary, verifyAcp},
        process::{holdKernel, runStreamedCommand},
    },
    codex::binary::{resolveCodexBinary, verifyCodex},
    kernels::{
        InstallSource, ManagedRoot, Npm, binDir, brewProgram, detectSource, dshBinaryIn, extractTarGz, linkNode,
        managedNodeVersion, managedPnpmVersion, nodeAsset, npmEntry, npmPackage, pathWith,
        plugins::{self, codaProfile},
        writable,
    },
};
use coda_local_kernel::manifest;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

const maxLogLines: usize = 200;
const maxScriptBytes: u64 = 1024 * 1024;
const maxNodeBytes: u64 = 200 * 1024 * 1024;
const installTimeout: Duration = Duration::from_secs(20 * 60);
/// 正在替换用户的程序时放宽：中途强停会留下残缺的程序，只用来兜住真正卡死的情况。
const replaceTimeout: Duration = Duration::from_secs(60 * 60);
/// 退出应用时最多等替换程序的任务这么久。
const shutdownWait: Duration = Duration::from_secs(120);
const officialRegistry: &str = "https://registry.npmjs.org/";
const mirrorRegistry: &str = "https://registry.npmmirror.com/";

/// 正在改动用户程序或插件、不能中断的任务数；桌面外壳据此放宽退出时限。
static criticalJobs: AtomicUsize = AtomicUsize::new(0);

pub(in crate::routes) fn critical() -> bool {
    criticalJobs.load(Ordering::SeqCst) > 0
}

type JobResult = Result<Option<String>, JobError>;

struct JobError {
    code: Option<&'static str>,
    message: String,
}

impl From<String> for JobError {
    fn from(message: String) -> Self {
        Self { code: None, message }
    }
}
impl From<&str> for JobError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}
impl From<AcpError> for JobError {
    fn from(error: AcpError) -> Self {
        Self { code: error.code, message: error.message }
    }
}

struct JobState {
    action: &'static str,
    phase: &'static str,
    step: String,
    received: u64,
    total: Option<u64>,
    cancellable: bool,
    error: Option<String>,
    code: Option<&'static str>,
    note: Option<String>,
    /// 插件操作的对象；被拦下的安装脚本只对同一个插件放行。
    plugin: Option<String>,
    /// 本次执行的插件命令；主人放行安装脚本后原样重跑，来源不由页面重传。
    pluginArgs: Vec<String>,
    blockedBuilds: Vec<String>,
    log: VecDeque<String>,
}

/// 一个任务。取消令牌与状态分开，命令输出线程只碰状态。
pub(super) struct Job {
    cancel: CancellationToken,
    state: Mutex<JobState>,
}

impl Job {
    fn new(action: &'static str, cancellable: bool, plugin: Option<String>) -> Arc<Self> {
        Arc::new(Self {
            cancel: CancellationToken::new(),
            state: Mutex::new(JobState {
                action,
                phase: "running",
                step: "准备中".to_owned(),
                received: 0,
                total: None,
                cancellable,
                error: None,
                code: None,
                note: None,
                plugin,
                pluginArgs: Vec::new(),
                blockedBuilds: Vec::new(),
                log: VecDeque::new(),
            }),
        })
    }

    fn step(&self, text: &str) {
        let mut state = self.state.lock();
        state.step = text.to_owned();
        state.received = 0;
        state.total = None;
    }

    /// 从这里开始不能取消：正在替换文件，中断会留下不完整的程序。
    fn commit(&self) -> Result<(), JobError> {
        let mut state = self.state.lock();
        if self.cancel.is_cancelled() {
            return Err("已取消".into());
        }
        if std::mem::replace(&mut state.cancellable, false) {
            criticalJobs.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    pub(super) fn commitRegistry(&self) -> Result<(), AcpError> {
        self.commit().map_err(|error| packageFailure(error.message))
    }

    fn line(&self, text: &str) {
        let text = cleanLine(text);
        if text.is_empty() {
            return;
        }
        let mut state = self.state.lock();
        if state.log.len() >= maxLogLines {
            state.log.pop_front();
        }
        state.log.push_back(text);
    }

    fn json(&self) -> Value {
        let state = self.state.lock();
        json!({
            "action": state.action,
            "phase": state.phase,
            "step": state.step,
            "received": state.received,
            "total": state.total,
            "cancellable": state.cancellable,
            "error": state.error,
            "code": state.code,
            "note": state.note,
            "plugin": state.plugin,
            "blockedBuilds": state.blockedBuilds,
            "log": state.log,
        })
    }

    fn running(&self) -> bool {
        self.state.lock().phase == "running"
    }

    /// 运行一条命令，输出进日志；失败时用最后几行说明原因。
    async fn run(
        self: &Arc<Self>,
        program: PathBuf,
        args: Vec<String>,
        env: Vec<(String, String)>,
        cwd: Option<PathBuf>,
    ) -> Result<Vec<String>, String> {
        let job = self.clone();
        tokio::task::spawn_blocking(move || {
            let lines: Arc<Mutex<Vec<String>>> = Arc::default();
            let (sink, output) = (job.clone(), lines.clone());
            let timeout = if job.state.lock().cancellable { installTimeout } else { replaceTimeout };
            let result = runStreamedCommand(
                &program,
                &args,
                &env,
                cwd.as_deref(),
                timeout,
                &|| job.cancel.is_cancelled() && job.state.lock().cancellable,
                Arc::new(move |text| {
                    sink.line(text);
                    let text = cleanLine(text);
                    let mut output = output.lock();
                    if !text.is_empty() && output.len() < 2000 {
                        output.push(text);
                    }
                }),
            );
            let lines = std::mem::take(&mut *lines.lock());
            match result {
                Ok(true) => Ok(lines),
                Ok(false) => Err(failureText(&lines)),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => Err("已取消".to_owned()),
                Err(error) if error.kind() == io::ErrorKind::TimedOut => Err("安装超时，请检查网络后重试".to_owned()),
                Err(error) => Err(format!("无法运行 {}：{error}", program.display())),
            }
        })
        .await
        .map_err(|_| "安装任务被中断".to_owned())?
    }
}

/// 去掉终端控制符，以及地址与参数里的账号、令牌。
fn cleanLine(text: &str) -> String {
    static ansi: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").expect("固定正则"));
    static userInfo: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"://[^/\s@]+@").expect("固定正则"));
    static token: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)((?:_authToken|_auth|_password|token|password|secret|bearer)[=:\s]+)\S+").expect("固定正则")
    });
    let text = ansi.replace_all(text, "");
    let text = userInfo.replace_all(&text, "://");
    let text = token.replace_all(&text, "$1***");
    text.chars().filter(|c| !c.is_control()).take(500).collect::<String>().trim().to_owned()
}

fn failureText(lines: &[String]) -> String {
    let important = lines.iter().rev().find(|line| {
        let lower = line.to_ascii_lowercase();
        (lower.contains("err") || lower.contains("fatal") || lower.contains("rejected") || lower.contains("failed"))
            && !lower.contains("a complete log of this run")
    });
    match important.or(lines.last()) {
        Some(line) => line.clone(),
        None => "命令执行失败，没有输出".to_owned(),
    }
}

pub(super) fn managedRoot(data: &Path) -> ManagedRoot {
    ManagedRoot(data.join("harness").join("kernels"))
}

fn resolveBinary(vendor: AcpVendorId, configured: &str) -> Result<PathBuf, AcpError> {
    match vendor {
        AcpVendorId::Agy => resolveAgyBinary(configured),
        AcpVendorId::Dsh => resolveDshBinary(configured),
        AcpVendorId::Codex => resolveCodexBinary(configured),
        AcpVendorId::Claude => coda_local_kernel::acp::claude::resolveBinary(configured),
        AcpVendorId::Grok => coda_local_kernel::acp::grok::resolveBinary(configured),
        AcpVendorId::Generic => Err(AcpError::unsupported("请从 ACP 目录管理通用内核")),
    }
}

// 不支持 agent stdio 的旧 Grok 仍可在管理页更新，不能因此进入会话。
async fn managementStatus(hub: &KernelHub, refresh: bool) -> coda_local_kernel::acp::api::AcpStatusResponse {
    let mut status = if refresh { hub.reprobe().await } else { hub.status(false).await };
    if hub.vendorId() == AcpVendorId::Grok && status.binaryPath.is_none() {
        let configured = status.configuredPath.clone();
        if let Ok(Some((path, version))) = tokio::task::spawn_blocking(move || {
            let path = resolveBinary(AcpVendorId::Grok, &configured).ok()?;
            let version = coda_local_kernel::acp::grok::probeVersion(&path).ok()?;
            Some((path, version))
        }).await {
            status.binaryPath = Some(path.to_string_lossy().into_owned());
            status.binaryVersion = Some(version);
        }
    }
    status
}

/// 同一用户的多个 Coda 应用共用的安装锁；返回的文件关闭即释放。
fn lockKernel(vendor: AcpVendorId) -> Result<File, AcpError> {
    let fail = |detail: String| AcpError::unavailable("KERNEL_LOCK_FAILED", format!("无法取得安装锁：{detail}"));
    let root = coda_core::lease::syncBindingLockRoot()
        .and_then(|path| Some(path.parent()?.join("kernelInstallLocks")))
        .ok_or_else(|| fail("找不到用户目录".to_owned()))?;
    #[cfg(target_os = "linux")]
    let file = {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&root)
            .map_err(|err| fail(err.to_string()))?;
        if let Ok(meta) = std::fs::symlink_metadata(&root)
            && meta.is_dir()
            && !meta.file_type().is_symlink()
        {
            let _ = std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700));
        }
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(root.join(format!("{}.lock", vendor.asStr())))
            .map_err(|err| fail(err.to_string()))?;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
        file
    };
    #[cfg(not(target_os = "linux"))]
    let file = {
        std::fs::create_dir_all(&root).map_err(|err| fail(err.to_string()))?;
        File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(format!("{}.lock", vendor.asStr())))
            .map_err(|err| fail(err.to_string()))?
    };
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err(AcpError::conflict("KERNEL_JOB_RUNNING", "另一个 Coda 应用正在安装或更新这个内核"))
        }
        Err(std::fs::TryLockError::Error(err)) => Err(fail(err.to_string())),
    }
}

/// 记住用户手填的 `dsh` 路径，切回「原有的」时恢复。
fn customPathFile(root: &ManagedRoot) -> PathBuf {
    root.0.join("existingPath.txt")
}

fn existingDsh(root: &ManagedRoot, configured: &str) -> Result<(String, PathBuf), AcpError> {
    let configured = if configured.is_empty() || Path::new(configured).starts_with(&root.0) {
        std::fs::read_to_string(customPathFile(root)).unwrap_or_default().trim().to_owned()
    } else {
        configured.to_owned()
    };
    match resolveDshBinary(&configured) {
        Ok(path) => Ok((configured, path)),
        // 手填的路径已经不在了：退回自动探测。
        Err(_) if !configured.is_empty() => Ok((String::new(), resolveDshBinary("")?)),
        Err(error) => Err(error),
    }
}

/// 用户原有 `dsh` 的路径与版本。
type ExistingProbe = Option<(PathBuf, Option<String>)>;

fn revision(
    vendor: AcpVendorId, binary: Option<&Path>, source: Option<&InstallSource>,
    version: Option<&str>, target: Option<&str>,
) -> String {
    let input = json!([vendor, binary, source, version, target, manifest::revision()]);
    format!("{:x}", Sha256::digest(input.to_string().as_bytes()))
}

#[derive(Default)]
pub(in crate::routes) struct Manager {
    jobs: Mutex<HashMap<&'static str, Arc<Job>>>,
    catalog: releases::Catalog,
    checking: tokio::sync::Mutex<Option<Instant>>,
    /// 用户原有 `dsh` 的版本；查一次要启动 Node.js，轮询时用缓存。
    existing: Arc<Mutex<ExistingProbe>>,
}

impl Manager {
    // 复用安装互斥与退出时的取消逻辑。窗口在下载中关闭时，由任务持有临时目录直到子进程退出。
    pub(super) async fn changeRegistry(
        self: &Arc<Self>,
        control: Arc<super::Control>,
        change: coda_contracts::AcpRegistryChange,
    ) -> Result<Value, AcpError> {
        let job = Job::new("install", true, None);
        let lock = self.begin(AcpVendorId::Generic, &job)?;
        tokio::spawn(async move {
            let _lock = lock;
            let result = control.kernels.registry.change(&control, change, &job).await;
            let state = result.as_ref().map(|_| None).map_err(|err| JobError {
                code: err.code, message: err.message.clone(),
            });
            Self::finish(&job, state);
            result
        }).await.map_err(|_| packageFailure("登记内核时任务中断"))?
    }

    fn cancelAll(&self) {
        for job in self.jobs.lock().values() {
            job.cancel.cancel();
        }
    }

    /// 退出应用：能取消的立即取消；正在替换用户程序的等它做完，避免留下残缺的程序。
    pub(in crate::routes) async fn shutdown(&self) {
        self.cancelAll();
        let deadline = Instant::now() + shutdownWait;
        while self.jobs.lock().values().any(|job| job.running()) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub(super) fn cancel(&self, vendor: AcpVendorId) -> Result<(), AcpError> {
        let job = self.jobs.lock().get(vendor.asStr()).cloned();
        if let Some(job) = job.filter(|job| job.running()) {
            // 与 `commit` 用同一把锁，避免刚开始替换文件时被取消。
            let state = job.state.lock();
            if !state.cancellable {
                return Err(AcpError::conflict("KERNEL_NOT_CANCELLABLE", "正在写入程序文件，请等它完成"));
            }
            job.cancel.cancel();
        }
        Ok(())
    }

    fn begin(self: &Arc<Self>, vendor: AcpVendorId, job: &Arc<Job>) -> Result<File, AcpError> {
        let mut jobs = self.jobs.lock();
        if jobs.get(vendor.asStr()).is_some_and(|job| job.running()) {
            return Err(AcpError::conflict("KERNEL_JOB_RUNNING", "这个内核正在安装或更新"));
        }
        let lock = lockKernel(vendor)?;
        if !job.state.lock().cancellable {
            criticalJobs.fetch_add(1, Ordering::SeqCst);
        }
        jobs.insert(vendor.asStr(), job.clone());
        Ok(lock)
    }

    fn finish(job: &Job, result: JobResult) {
        let mut state = job.state.lock();
        state.received = 0;
        state.total = None;
        if !std::mem::replace(&mut state.cancellable, false) {
            criticalJobs.fetch_sub(1, Ordering::SeqCst);
        }
        match result {
            Ok(note) => {
                state.phase = "completed";
                state.note = note;
            }
            Err(_) if job.cancel.is_cancelled() => state.phase = "cancelled",
            Err(error) => {
                state.phase = "failed";
                // 磁盘写满时 npm 可能照样报成功，只在日志里提一句，直接说明原因。
                let full = state.log.iter().any(|line| line.contains("ENOSPC") || line.contains("No space left"));
                state.code = if full { Some("KERNEL_DISK_FULL") } else { error.code };
                state.error = Some(if full { "磁盘空间不足，请清理后重试".to_owned() } else { error.message });
            }
        }
    }

    pub(super) async fn list(&self, control: &super::Control, hubs: &[KernelHub], root: &ManagedRoot, check: Option<&str>) -> Value {
        let mut guard = match check {
            Some(_) => Some(self.checking.lock().await),
            None => None,
        };
        if let Some(last) = guard.as_mut()
            && check != Some("local")
            && (check != Some("1") || last.is_none_or(|at| at.elapsed() >= Duration::from_secs(6 * 3600))) {
            let started = Instant::now();
            if !super::policy::refresh(control).await {
                tracing::debug!("未取得新的内核兼容清单，沿用有效缓存或内置版本");
            }
            **last = Some(started);
        }
        let list = futures_util::future::join_all(hubs.iter().map(|hub| async move {
            let vendor = hub.vendorId();
            let running = self.jobs.lock().get(vendor.asStr()).is_some_and(|job| job.running());
            let status = managementStatus(hub, check.is_some() && !running).await;
            let binary = status.binaryPath.as_ref().map(PathBuf::from);
            let source = binary.as_deref().map(|path| detectSource(vendor, path, &root.0));
            let version = status.binaryVersion.clone();
            let lookup = check.filter(|mode| *mode != "local" && (*mode != "auto" || binary.is_some()));
            let found = self.catalog.lookup(vendor, source.as_ref(), lookup).await;
            let latest = if vendor == AcpVendorId::Dsh {
                manifest::dshVersions().into_iter().next()
            } else {
                found.channel.clone()
            };
            let updateAvailable = match (vendor, &latest, &version) {
                (AcpVendorId::Dsh, Some(to), Some(current)) => to != current,
                (_, Some(latest), Some(current)) => releases::newer(latest, current),
                _ => false,
            };
            let release = coda_contracts::ClientKernelRelease {
                upstream_available: found.upstream.as_deref().zip(version.as_deref()).is_some_and(|(to, from)| releases::newer(to, from)),
                upstream: found.upstream,
                channel: found.channel,
                notes: releases::notes(vendor).into(),
                failed: found.failed,
                revision: revision(vendor, binary.as_deref(), source.as_ref(), version.as_deref(), latest.as_deref()),
                previous_version: self.catalog.observe(vendor, version.as_deref()),
                architecture: std::env::consts::ARCH.to_owned(),
            };
            let candidate = latest.as_deref().map(|v| coda_local_kernel::compatibility::candidate(vendor, Some(v)));
            let mut item = json!({
                "kernel": vendor,
                "compatibility": status.compatibility,
                "candidate": candidate,
                "recommended": manifest::recommended(vendor),
                "label": vendor.displayName(),
                "path": status.binaryPath,
                "configuredPath": status.configuredPath,
                "version": version,
                "release": release,
                "available": status.available && status.versionCheck.as_ref().is_none_or(|v| v.supported),
                "error": status.error,
                "errorCode": status.errorCode,
                "source": source,
                "latest": latest,
                "updateAvailable": updateAvailable,
                "job": self.jobs.lock().get(vendor.asStr()).map(|job| job.json()),
            });
            if vendor == AcpVendorId::Dsh {
                let root = root.clone();
                let configured = status.configuredPath.clone();
                let (cache, refresh) = (self.existing.clone(), check.is_some());
                let extra = tokio::task::spawn_blocking(move || {
                    let supported = manifest::dshVersions();
                    let existing = existingDsh(&root, &configured).ok().map(|(_, path)| {
                        let known = cache.lock().clone().filter(|(at, _)| !refresh && *at == path);
                        let version = known.map_or_else(|| probeVersion(&path).ok(), |(_, version)| version);
                        *cache.lock() = Some((path.clone(), version.clone()));
                        let source = detectSource(AcpVendorId::Dsh, &path, &root.0);
                        json!({
                            "revision": revision(vendor, Some(&path), Some(&source), version.as_deref(), supported.first().map(String::as_str)),
                            "path": path,
                            "supported": version.as_ref().is_some_and(|v| supported.contains(v)),
                            "version": version,
                            "source": source,
                        })
                    });
                    json!({
                        "supported": supported,
                        "existing": existing,
                        "managed": root.dshVersions(),
                        "active": root.versionOf(Path::new(&configured)),
                    })
                })
                .await
                .unwrap_or(Value::Null);
                item["dsh"] = extra;
            }
            item
        })).await;
        json!({ "kernels": list })
    }

    pub(super) async fn install(
        self: &Arc<Self>,
        hub: KernelHub,
        root: ManagedRoot,
        vendor: AcpVendorId,
        target: Target,
        mirror: bool,
        expected: String,
    ) -> Result<(), AcpError> {
        let isDsh = vendor == AcpVendorId::Dsh;
        let valid = match target {
            Target::Official => matches!(vendor, AcpVendorId::Codex | AcpVendorId::Agy),
            Target::Managed | Target::Existing => isDsh,
            Target::Update => !isDsh,
        };
        if !valid {
            return Err(AcpError::bad("KERNEL_TARGET_INVALID", "这个内核不支持该安装方式"));
        }
        let changed = || AcpError::conflict("KERNEL_VERSION_CHANGED", "内核来源或版本已改变，请重新检查并确认");
        let status = managementStatus(&hub, true).await;
        let detected = status.binaryPath.is_some();
        let configured = status.configuredPath;
        // 手填的路径已经失效：安装前改回自动探测，否则装好了也还是找不到。
        let staleSetting = target == Target::Official && !configured.is_empty();
        let probeRoot = root.clone();
        let current = tokio::task::spawn_blocking(move || {
            let binary = if target == Target::Existing {
                existingDsh(&probeRoot, &configured)?.1
            } else {
                resolveBinary(vendor, &configured)?
            };
            let source = detectSource(vendor, &binary, &probeRoot.0);
            let version = if target == Target::Existing {
                Some(probeVersion(&binary)?)
            } else {
                status.binaryVersion
            };
            Ok::<_, AcpError>((binary, source, version))
        })
        .await
        .map_err(|_| AcpError::unavailable("KERNEL_PROBE_FAILED", "探测内核被中断"))?;

        // Coda 自装的 `dsh` 装在新目录里，不影响正在运行的旧版本。
        let managed = target == Target::Managed;
        let (binary, origin, before) = match &current {
            Ok((path, source, version)) if target != Target::Managed || detected => {
                (Some(path.as_path()), Some(source), version.as_deref())
            }
            _ => (None, None, None),
        };
        let latest = if isDsh {
            manifest::dshVersions().into_iter().next()
        } else {
            self.catalog.lookup(vendor, origin, None).await.channel
        };
        if revision(vendor, binary, origin, before, latest.as_deref()) != expected {
            return Err(changed());
        }
        if let Some(version) = &latest {
            manifest::require(vendor, version)?;
        } else if isDsh {
            return Err(AcpError::conflict("KERNEL_INCOMPATIBLE", "当前没有可安装的已验证版本"));
        }
        if target == Target::Update && !latest.as_deref().zip(before).is_some_and(|(to, from)| releases::newer(to, from)) {
            return Err(changed());
        }
        if target == Target::Existing && !matches!(origin, Some(InstallSource::Npm { .. })) {
            return Err(changed());
        }
        let action = if matches!(target, Target::Update | Target::Existing) { "update" } else { "install" };
        let fresh = managed || target == Target::Official;
        let job = Job::new(action, true, None);
        if target == Target::Official && current.is_ok() {
            return Err(AcpError::conflict("KERNEL_INSTALLED", "已经装过这个内核，请用更新"));
        }
        let inPlace = if fresh { None } else { Some(current?) };
        let lock = self.begin(vendor, &job)?;
        let manager = self.clone();
        tokio::spawn(async move {
            let _lock = lock;
            let result = async {
                if managed {
                    return manager.installManaged(&job, &hub, &root, mirror, latest.as_deref().ok_or("没有已验证版本")?).await;
                }
                let Some((binary, source, previous)) = inPlace else {
                    if staleSetting {
                        setPath(&hub, "").await?;
                        // 默认位置本来就有一份能用的，不再重装。
                        if hub.reprobe().await.available {
                            return Ok(Some("原来指定的路径已失效，已改用自动找到的程序".to_owned()));
                        }
                    }
                    installOfficial(&job, vendor).await?;
                    return Ok(None);
                };
                let version = latest.as_deref().ok_or("未取得目标版本，请重新检查更新")?;
                let previous = previous.ok_or("无法确认原版本，请重新检查更新")?;
                updateInPlace(&job, &hub, &root, &binary, &source, &previous, version).await?;
                if target == Target::Existing {
                    manager.select(&hub, &root, None).await?;
                }
                Ok(None)
            }
            .await;
            let status = hub.reprobe().await;
            *manager.existing.lock() = None;
            // 命令成功不代表能用：以重新探测的结果为准。
            let result = match result {
                Ok(ref notice) if (!managed || notice.is_none()) && (!status.available || status.versionCheck.as_ref().is_some_and(|check| !check.supported)) => Err(JobError {
                    code: status.errorCode.as_deref().and(Some("KERNEL_UNUSABLE")),
                    message: status.error.unwrap_or_else(|| "安装完成，但没有找到可用的程序".to_owned()),
                }),
                Ok(None) if target == Target::Update && status.binaryVersion != latest => {
                    Ok(Some(format!("已按原渠道检查，实际版本为 {}", status.binaryVersion.as_deref().unwrap_or("未知"))))
                }
                other => other,
            };
            Self::finish(&job, result);
        });
        Ok(())
    }

    /// 下载 Node.js 并安装受支持的最新 `dsh`；全部检查通过后才移到正式目录。
    async fn installManaged(&self, job: &Arc<Job>, hub: &KernelHub, root: &ManagedRoot, mirror: bool, version: &str) -> JobResult {
        manifest::require(AcpVendorId::Dsh, version)?;
        clearLeftovers(root, AcpVendorId::Dsh);
        if !root.dshVersions().iter().any(|item| item == version) {
            let npm = ensureNode(job, root, mirror).await?;
            let parent = root.dshRoot();
            std::fs::create_dir_all(&parent).map_err(|err| err.to_string())?;
            let staging = tempfile::Builder::new().prefix(".staging-").tempdir_in(&parent).map_err(|err| err.to_string())?;
            let prefix = staging.path().join("dsh");
            std::fs::create_dir(&prefix).map_err(|err| err.to_string())?;
            job.step(&format!("安装 DeepSeek Harness {version}"));
            let package = format!("@deepseek-ai/dsh@{version}");
            npmInstall(job, &npm, &prefix, &package, Some((staging.path().join("cache"), mirror)), false).await?;
            job.step("检查能否启动");
            let binary = dshBinaryIn(&prefix);
            // 检查时程序还在临时目录，相对链接要到正式目录才成立，所以先放进同级目录再验证。
            let checking = parent.join(format!(".checking-{}", uuid::Uuid::new_v4().simple()));
            std::fs::rename(&prefix, &checking).map_err(|err| err.to_string())?;
            let outcome = async {
                linkNode(root, &checking).map_err(|err| format!("无法关联 Node.js：{err}"))?;
                let binary = checking.join(binary.strip_prefix(&prefix).unwrap_or(&binary));
                let home = staging.path().join("home");
                std::fs::create_dir(&home).map_err(|err| err.to_string())?;
                let probe = binary.clone();
                let actual = tokio::task::spawn_blocking(move || probeVersion(&probe))
                    .await
                    .map_err(|_| "检查被中断".to_owned())?
                    .map_err(|err| err.message)?;
                if actual != version {
                    return Err(format!("装到的版本是 {actual}，应为 {version}"));
                }
                manifest::require(AcpVendorId::Dsh, version).map_err(|error| error.message)?;
                verifyAcp(&binary, &home).await
            }
            .await;
            let outcome = outcome.map_err(JobError::from).and_then(|()| job.commit()).and_then(|()| {
                manifest::require(AcpVendorId::Dsh, version)?;
                let target = root.dshDir(version);
                // 目标目录存在但不完整（上次被中断）时先清掉。
                if target.exists() {
                    std::fs::remove_dir_all(&target).map_err(|err| JobError::from(err.to_string()))?;
                }
                std::fs::rename(&checking, &target).map_err(|err| JobError::from(err.to_string()))
            });
            if outcome.is_err() {
                let _ = std::fs::remove_dir_all(&checking);
            }
            outcome?;
        }
        match self.select(hub, root, Some(version)).await {
            Ok(()) => Ok(None),
            Err(error) if error.code == Some("KERNEL_BUSY") => {
                Ok(Some(format!("{version} 已装好。当前有对话在运行，结束后可在这里切换过去")))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// 切换 `dsh`：`Some` 为 Coda 自装的版本，`None` 为用户原有的。
    pub(super) async fn select(&self, hub: &KernelHub, root: &ManagedRoot, version: Option<&str>) -> Result<(), AcpError> {
        let configured = hub.status(false).await.configuredPath;
        let path = match version {
            Some(version) => {
                manifest::require(AcpVendorId::Dsh, version)?;
                if !root.dshVersions().iter().any(|item| item == version) {
                    return Err(AcpError::notFound("KERNEL_VERSION_MISSING", "这个版本还没有安装"));
                }
                let binary = root.dshBinary(version);
                let path = binary.to_string_lossy().into_owned();
                let actual = tokio::task::spawn_blocking(move || probeVersion(&binary)).await
                    .map_err(|_| AcpError::unavailable("KERNEL_PROBE_FAILED", "无法检查已安装版本"))??;
                if actual != version {
                    return Err(AcpError::conflict("KERNEL_VERSION_CHANGED", "受管目录内的版本已经改变"));
                }
                path
            }
            None => {
                let (configured, program) = existingDsh(root, &configured)?;
                let current = tokio::task::spawn_blocking(move || probeVersion(&program)).await
                    .map_err(|_| AcpError::unavailable("KERNEL_PROBE_FAILED", "无法检查原有版本"))??;
                manifest::require(AcpVendorId::Dsh, &current)?;
                configured
            }
        };
        if path == configured {
            return Ok(());
        }
        hub.releaseIdle().await?;
        if version.is_some() && !configured.is_empty() && !Path::new(&configured).starts_with(&root.0) {
            std::fs::write(customPathFile(root), &configured)
                .map_err(|err| AcpError::unavailable("KERNEL_STATE_FAILED", format!("无法保存原有路径：{err}")))?;
        }
        setPath(hub, &path).await
    }

    pub(super) async fn remove(&self, hub: &KernelHub, root: &ManagedRoot, version: &str) -> Result<(), AcpError> {
        // 只认受管目录内已装好的版本，路径不由页面拼出来。
        if !root.dshVersions().iter().any(|item| item == version) {
            return Err(AcpError::notFound("KERNEL_VERSION_MISSING", "这个版本还没有安装"));
        }
        if self.jobs.lock().get(AcpVendorId::Dsh.asStr()).is_some_and(|job| job.running()) {
            return Err(AcpError::conflict("KERNEL_JOB_RUNNING", "这个内核正在安装或更新"));
        }
        let _lock = lockKernel(AcpVendorId::Dsh)?;
        let configured = hub.status(false).await.configuredPath;
        let dir = root.dshDir(version);
        let inUse = || AcpError::conflict("KERNEL_IN_USE", "正在使用这个版本，请先切换到其他版本");
        if Path::new(&configured).starts_with(&dir) {
            return Err(inUse());
        }
        let _hold = holdKernel(vec![dir.clone()]).ok_or_else(inUse)?;
        tokio::task::spawn_blocking(move || std::fs::remove_dir_all(dir))
            .await
            .map_err(|_| AcpError::unavailable("KERNEL_REMOVE_FAILED", "删除被中断"))?
            .map_err(|err| AcpError::unavailable("KERNEL_REMOVE_FAILED", format!("删除失败：{err}")))
    }

    pub(super) async fn plugin(
        self: &Arc<Self>,
        hub: KernelHub,
        root: ManagedRoot,
        req: PluginRequest,
    ) -> Result<(), AcpError> {
        let invalid = || AcpError::bad("PLUGIN_INVALID", "没有找到这个插件");
        if !plugins::validPluginName(&req.name) {
            return Err(invalid());
        }
        let status = hub.status(false).await;
        let (binary, version) = match (&status.binaryPath, &status.versionCheck) {
            (Some(path), Some(check)) if check.supported => (PathBuf::from(path), check.current.clone()),
            _ => return Err(AcpError::conflict("DSH_NOT_READY", "请先装好受支持的 DeepSeek Harness")),
        };
        let home = plugins::dshHome().ok_or_else(invalid)?;
        let installed = plugins::listPlugins(&home);
        let own = installed.iter().find(|item| item.profile == codaProfile && item.name == req.name);
        let previous = own.and_then(|_| plugins::importSpec(&home, codaProfile, &req.name));
        // 放行安装脚本：来源沿用上一次被拦下的那条命令，页面只能确认，不能换来源。
        let approved = if req.allowBuilds.is_empty() {
            None
        } else {
            let last = self.jobs.lock().get(AcpVendorId::Dsh.asStr()).and_then(|job| {
                let state = job.state.lock();
                let same = state.plugin.as_deref() == Some(&req.name)
                    && req.allowBuilds.iter().all(|name| state.blockedBuilds.contains(name));
                let action = if own.is_some() { "pluginUpdate" } else { "pluginImport" };
                (same && state.action == action).then(|| state.pluginArgs.clone())
            });
            Some(last.ok_or_else(|| AcpError::bad("PLUGIN_BUILD_INVALID", "这些安装脚本没有等待确认"))?)
        };
        let args = match (req.action, own) {
            (PluginVerb::Import, None) if approved.is_some() => approved.unwrap_or_default(),
            (PluginVerb::Import, None) => {
                let profile = req.profile.as_deref().ok_or_else(invalid)?;
                vec!["add".to_owned(), plugins::importSpec(&home, profile, &req.name).ok_or_else(invalid)?]
            }
            (PluginVerb::Import, Some(_)) => {
                return Err(AcpError::conflict("PLUGIN_EXISTS", "Coda 里已经有这个插件"));
            }
            (PluginVerb::Update, Some(item)) if item.registry => {
                vec!["add".to_owned(), format!("{}@latest", req.name)]
            }
            (PluginVerb::Remove, Some(_)) => vec!["remove".to_owned(), req.name.clone()],
            _ => return Err(invalid()),
        };
        if !req.allowBuilds.is_empty() && req.action == PluginVerb::Remove {
            return Err(invalid());
        }
        let action = match req.action {
            PluginVerb::Import => "pluginImport",
            PluginVerb::Update => "pluginUpdate",
            PluginVerb::Remove => "pluginRemove",
        };
        let job = Job::new(action, false, Some(req.name.clone()));
        job.state.lock().pluginArgs = args.clone();
        let lock = self.begin(AcpVendorId::Dsh, &job)?;
        tokio::spawn(async move {
            let _lock = lock;
            let result = pluginCommand(&job, &root, &binary, &version, &req, args, previous).await;
            let result = match result {
                Ok(()) => {
                    // 插件在新进程里生效：空闲就断开，下次对话自动用新的；忙时交给用户处理。
                    let busy = hub.releaseIdle().await.is_err();
                    Ok(busy.then(|| "当前有对话在运行，结束后点「重启内核」生效".to_owned()))
                }
                Err(error) => Err(error),
            };
            Self::finish(&job, result);
        });
        Ok(())
    }
}

pub(super) async fn pluginList() -> Result<Value, String> {
    tokio::task::spawn_blocking(|| {
        let home = plugins::dshHome().ok_or("找不到用户目录")?;
        Ok(json!({ "plugins": plugins::listPlugins(&home) }))
    })
    .await
    .map_err(|_| "读取插件被中断".to_owned())?
}

/// 经 `dsh plugin --profile acp` 执行；安装脚本被拦下时恢复原状，并报告等待确认的包。
async fn pluginCommand(
    job: &Arc<Job>,
    root: &ManagedRoot,
    binary: &Path,
    version: &str,
    req: &PluginRequest,
    args: Vec<String>,
    previous: Option<String>,
) -> Result<(), JobError> {
    let pnpm = ensurePnpm(job, root, binary).await?;
    manifest::require(AcpVendorId::Dsh, version)?;
    let probe = binary.to_owned();
    let actual = tokio::task::spawn_blocking(move || probeVersion(&probe)).await
        .map_err(|_| "读取 dsh 版本被中断")??;
    if actual != version {
        return Err("dsh 版本已变化，请重新检查后再操作".into());
    }
    let (program, lead, path) = dshCommand(binary)?;
    let mut dirs = pnpm;
    dirs.extend(std::env::split_paths(&path));
    let env = vec![
        ("PATH".to_owned(), pathWith(&dirs)),
        ("DSH_TELEMETRY_DISABLED".to_owned(), "1".to_owned()),
        ("CI".to_owned(), "1".to_owned()),
    ];
    let run = async |tail: Vec<String>| {
        manifest::require(AcpVendorId::Dsh, version).map_err(|error| error.message)?;
        let mut all = lead.clone();
        all.extend(["plugin", "--profile", codaProfile].map(str::to_owned));
        all.extend(tail);
        job.run(program.clone(), all, env.clone(), None).await
    };
    job.step(match req.action {
        PluginVerb::Import => "安装插件",
        PluginVerb::Update => "更新插件",
        PluginVerb::Remove => "移除插件",
    });
    let mut args = args;
    if !req.allowBuilds.is_empty() {
        args.splice(1..1, req.allowBuilds.iter().map(|name| format!("--allow-build={name}")));
        // 在原插件上执行同一次 add，避免两条命令之间版本被停用后无法恢复旧插件。
    }
    let Err(message) = run(args).await else { return Ok(()) };
    let (blocked, incompatible) = {
        let state = job.state.lock();
        (blockedBuilds(&state.log), state.log.iter().any(|line| line.contains("is incompatible with dsh")))
    };
    if req.action != PluginVerb::Remove {
        job.step("恢复原状");
        let restore = match previous {
            Some(spec) => vec!["add".to_owned(), spec],
            None => vec!["remove".to_owned(), req.name.clone()],
        };
        // 装之前就被拒绝时本来就没有改动，恢复命令失败不影响结论；以清单为准判断是否真的恢复了。
        let hadPlugin = restore[0] == "add";
        let _ = run(restore).await;
        let present = plugins::dshHome().is_some_and(|home| {
            plugins::listPlugins(&home).iter().any(|item| item.profile == codaProfile && item.name == req.name)
        });
        if hadPlugin && !present {
            return Err(JobError {
                code: Some("PLUGIN_LOST"),
                message: format!("更新失败，且没能恢复原来的 {}，请重新导入。原因：{message}", req.name),
            });
        }
    }
    if !blocked.is_empty() {
        job.state.lock().blockedBuilds = blocked;
        return Err(JobError { code: Some("PLUGIN_BUILD_BLOCKED"), message: "这个插件要运行安装脚本，需要你确认".to_owned() });
    }
    if incompatible {
        return Err(JobError {
            code: Some("PLUGIN_INCOMPATIBLE"),
            message: "这个插件不支持当前的 DeepSeek Harness 版本".to_owned(),
        });
    }
    Err(message.into())
}

/// 解析 pnpm 的 `Ignored build scripts: a@1.0.0, @x/b@2.0.0`，只取合法包名。
fn blockedBuilds(log: &VecDeque<String>) -> Vec<String> {
    let mut names = Vec::new();
    for line in log {
        let Some((_, list)) = line.split_once("Ignored build scripts:") else { continue };
        for item in list.split(',').map(str::trim) {
            let end = item.char_indices().skip(1).find(|(_, c)| *c == '@').map_or(item.len(), |(at, _)| at);
            let name = item[..end].trim_end_matches('.');
            if plugins::validPluginName(name) && !names.iter().any(|known| known == name) {
                names.push(name.to_owned());
            }
        }
    }
    names
}

async fn installOfficial(job: &Arc<Job>, vendor: AcpVendorId) -> Result<(), JobError> {
    let url = match (vendor, cfg!(windows)) {
        (AcpVendorId::Codex, false) => "https://chatgpt.com/codex/install.sh",
        (AcpVendorId::Codex, true) => "https://chatgpt.com/codex/install.ps1",
        (AcpVendorId::Agy, false) => "https://antigravity.google/cli/install.sh",
        (AcpVendorId::Agy, true) => "https://antigravity.google/cli/install.ps1",
        (AcpVendorId::Dsh | AcpVendorId::Claude | AcpVendorId::Grok | AcpVendorId::Generic, _) => return Err("该内核没有官方安装脚本".into()),
    };
    job.step("下载官方安装脚本");
    let dir = tempfile::Builder::new().prefix("coda-kernel-").tempdir().map_err(|err| err.to_string())?;
    let script = dir.path().join(if cfg!(windows) { "install.ps1" } else { "install.sh" });
    let client = downloadClient()?;
    fetchFile(&client, url, "安装脚本", &script, maxScriptBytes, &job.cancel, |_, _| {}).await?;
    let head = std::fs::read_to_string(&script).map_err(|err| err.to_string())?;
    // 网络劫持或地区限制时常拿到网页，不当脚本运行。
    if head.trim_start().starts_with('<') || (!cfg!(windows) && !head.starts_with("#!")) {
        return Err("下载到的不是安装脚本，请检查网络后重试".into());
    }
    job.step("运行官方安装程序");
    let file = script.to_string_lossy().into_owned();
    let (program, args) = if cfg!(windows) {
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let program = system.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let args = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"];
        (program, args.map(str::to_owned).into_iter().chain([file]).collect())
    } else if vendor == AcpVendorId::Agy {
        #[cfg(target_os = "linux")]
        let bash = resolveBashProgram();
        #[cfg(not(target_os = "linux"))]
        let bash = PathBuf::from("/bin/bash");
        (bash, vec![file])
    } else {
        (PathBuf::from("/bin/sh"), vec![file])
    };
    let env = vec![("CODEX_NON_INTERACTIVE".to_owned(), "1".to_owned())];
    job.run(program, args, env, Some(dir.path().to_path_buf())).await?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn resolveBashProgram() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let fhs = PathBuf::from("/bin/bash");
    let executable = |path: &Path| {
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
    };
    if executable(&fhs) {
        return fhs;
    }
    let path = coda_core::linuxEnv::augmentedPath(None);
    if let Some(found) = std::env::split_paths(&path)
        .map(|dir| dir.join("bash"))
        .find(|candidate| executable(candidate))
    {
        return found;
    }
    fhs
}

/// 按原来的安装方式更新（`KM-U3`）。替换前断开空闲连接，并确认 Harness 与 Bot 都没有在用。
async fn updateInPlace(
    job: &Arc<Job>,
    hub: &KernelHub,
    root: &ManagedRoot,
    binary: &Path,
    source: &InstallSource,
    previous: &str,
    version: &str,
) -> Result<(), JobError> {
    let vendor = hub.vendorId();
    let real = dunce::canonicalize(binary).unwrap_or_else(|_| binary.to_path_buf());
    let mut roots = vec![binary.to_path_buf(), real.clone()];
    if let (InstallSource::Npm { prefix }, Some(package)) = (source, npmPackage(vendor)) {
        for modules in ["lib/node_modules", "node_modules"] {
            roots.push(prefix.join(modules).join(package));
        }
    }
    // 占住程序直到替换完成，期间 Harness 与 Bot 都不会从这里启动；之后不能取消。
    let hold = async || {
        manifest::require(vendor, version)?;
        let old = binary.to_path_buf();
        let actual = tokio::task::spawn_blocking(move || installedVersion(vendor, old))
            .await.map_err(|_| "原版本检查被中断")??;
        if actual != previous || detectSource(vendor, binary, &root.0) != *source
            || dunce::canonicalize(binary).ok().as_ref() != Some(&real)
        {
            return Err(JobError::from("安装位置或版本已改变，请重新检查更新"));
        }
        hub.releaseIdle().await?;
        let hold = holdKernel(roots.clone()).ok_or_else(|| JobError {
            code: Some("KERNEL_BUSY"),
            message: "Coda Bot 正在使用这个内核，请等它结束再更新".to_owned(),
        })?;
        manifest::require(vendor, version)?;
        job.commit()?;
        job.step("更新中");
        Ok::<_, JobError>(hold)
    };
    match (source, vendor) {
        (InstallSource::Official, AcpVendorId::Codex | AcpVendorId::Agy | AcpVendorId::Claude | AcpVendorId::Grok) => {
            let env = vec![("CODEX_NON_INTERACTIVE".to_owned(), "1".to_owned())];
            let _hold = hold().await?;
            job.run(binary.to_path_buf(), vec!["update".to_owned()], env, None).await?;
        }
        (InstallSource::Npm { prefix }, _) => {
            let package = npmPackage(vendor).ok_or("这个内核没有 npm 包")?;
            let modules = if cfg!(windows) { prefix.join("node_modules") } else { prefix.join("lib").join("node_modules") };
            if !writable(&modules) {
                return Err(JobError {
                    code: Some("KERNEL_NOT_WRITABLE"),
                    message: format!("没有权限写入 {}。请在终端用管理员权限运行：npm install -g {package}@{version}", modules.display()),
                });
            }
            let npm = Npm::system(&[binDir(prefix)]).ok_or("没有找到 npm，请确认 Node.js 可用")?;
            if vendor == AcpVendorId::Dsh {
                checkNode(job, &npm).await?;
            }
            // 先完整装到临时目录并试运行：慢的下载、装不上、跑不起来都发生在动用户的程序之前，可随时取消。
            clearLeftovers(root, vendor);
            std::fs::create_dir_all(&root.0).map_err(|err| err.to_string())?;
            let staging = tempfile::Builder::new().prefix(".staging-").tempdir_in(&root.0).map_err(|err| err.to_string())?;
            job.step("下载并检查新版本");
            npmInstall(job, &npm, staging.path(), &format!("{package}@{version}"), None, false).await?;
            let exact = checkStaged(vendor, staging.path(), package).await?;
            if exact != version {
                return Err("下载的内核与已确认的版本不一致".into());
            }
            let _hold = hold().await?;
            npmInstall(job, &npm, prefix, &format!("{package}@{exact}"), None, true).await?;
        }
        (InstallSource::Winget, AcpVendorId::Grok) => {
            let program = releases::winget().ok_or("找不到 WinGet")?;
            let query = ["list", "--id", "xAI.GrokBuild", "--exact", "--scope", "user", "--source", "winget", "--disable-interactivity"];
            let lines = job.run(program.clone(), query.map(str::to_owned).to_vec(), vec![], None).await?;
            if !lines.iter().any(|line| {
                let fields: Vec<_> = line.split_whitespace().collect();
                fields.windows(2).any(|pair| pair[0].eq_ignore_ascii_case("xAI.GrokBuild") && pair[1] == previous)
            }) {
                return Err("WinGet 无法确认当前用户的 Grok Build 版本，请按原安装方式更新".into());
            }
            let args = ["upgrade", "--id", "xAI.GrokBuild", "--exact", "--scope", "user", "--source", "winget",
                "--version", version, "--disable-interactivity"].map(str::to_owned);
            let _hold = hold().await?;
            job.run(program, args.to_vec(), vec![], None).await?;
        }
        (InstallSource::Brew { cask, name }, AcpVendorId::Codex | AcpVendorId::Agy | AcpVendorId::Claude) => {
            let brew = brewProgram(binary).ok_or("没有找到对应这份内核的 Homebrew")?;
            let mut args = vec!["upgrade".to_owned()];
            if *cask {
                args.push("--cask".to_owned());
            }
            args.push((*name).to_owned());
            let _hold = hold().await?;
            job.run(brew, args, vec![("HOMEBREW_NO_ENV_HINTS".to_owned(), "1".to_owned())], None).await?;
        }
        _ => {
            return Err(JobError {
                code: Some("KERNEL_SOURCE_UNKNOWN"),
                message: format!("无法判断 {} 的安装方式，请用原来的方式更新", binary.display()),
            });
        }
    }
    Ok(())
}

/// `agy` 只认 `agyPath`，其余只认 `path`，两个字段一起给。
async fn setPath(hub: &KernelHub, path: &str) -> Result<(), AcpError> {
    let patch: AcpSettingsUpdateRequest = serde_json::from_value(json!({ "path": path, "agyPath": path }))
        .map_err(|err| AcpError::unavailable("KERNEL_STATE_FAILED", err.to_string()))?;
    hub.updateSettings(patch).await?;
    Ok(())
}

/// 清掉上次退出或崩溃留下的临时目录（每份约 1 GB），只删 Coda 自己的固定前缀。
/// `node`、`pnpm`、`dsh` 三个子目录只在持有 `dsh` 安装锁时使用，也只在那时清；
/// 根目录下的临时目录 Codex 与 `dsh` 更新都会用，按修改时间留出一天，避免删掉另一个内核正在用的。
fn clearLeftovers(root: &ManagedRoot, vendor: AcpVendorId) {
    let day = Duration::from_secs(24 * 60 * 60);
    let mut dirs = vec![(root.0.clone(), true)];
    if vendor == AcpVendorId::Dsh {
        dirs.extend([root.dshRoot(), root.0.join("node"), root.0.join("pnpm")].map(|dir| (dir, false)));
    }
    for (dir, keepRecent) in dirs {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let recent = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < day));
            if (name.starts_with(".staging-") || name.starts_with(".checking-")) && !(keepRecent && recent) {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// `dsh` 新版要求的 Node.js；不够时不动用户原来的版本。
async fn checkNode(job: &Arc<Job>, npm: &Npm) -> Result<(), JobError> {
    let lines = job.run(npm.node.clone(), vec!["--version".to_owned()], Vec::new(), None).await?;
    let text = lines.first().map(|line| line.trim_start_matches('v').to_owned()).unwrap_or_default();
    let parts: Vec<u32> = text.split('.').filter_map(|part| part.parse().ok()).collect();
    let enough = matches!(parts[..], [major, minor, patch]
        if (major == 24 && (minor, patch) >= (22, 3)) || (major, minor, patch) >= (26, 13, 1));
    if enough {
        return Ok(());
    }
    Err(JobError {
        code: Some("KERNEL_NODE_OLD"),
        message: format!("你的 Node.js 是 {text}，新版 dsh 需要 24.22.3 以上的 24.x 或 26.13.1 以上。可以改选「Coda 新装一份」"),
    })
}

fn installedVersion(vendor: AcpVendorId, binary: PathBuf) -> Result<String, AcpError> {
    match vendor {
        AcpVendorId::Dsh => probeVersion(&binary),
        AcpVendorId::Grok => coda_local_kernel::acp::grok::probeVersion(&binary),
        AcpVendorId::Claude => coda_local_kernel::acp::claude::probeBinary(binary).map(|p| p.version),
        AcpVendorId::Codex => verifyCodex(&binary).map(|p| p.version),
        AcpVendorId::Agy => coda_local_kernel::acp::agy::probeAgy(&binary).map(|p| p.version),
        AcpVendorId::Generic => Err(AcpError::unsupported("请从 ACP 目录管理通用内核")),
    }
}

/// 试运行装在临时目录里的新版本，返回确切版本号。
async fn checkStaged(vendor: AcpVendorId, prefix: &Path, package: &str) -> Result<String, JobError> {
    let modules = if cfg!(windows) { prefix.join("node_modules") } else { prefix.join("lib").join("node_modules") };
    let manifest: Value = std::fs::read(modules.join(package).join("package.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or("下载的新版本不完整，请重试")?;
    let version = manifest["version"].as_str().ok_or("下载的新版本不完整，请重试")?.to_owned();
    if manifest["name"] != package {
        return Err("下载的程序包名称不符".into());
    }
    let name = vendor.asStr();
    let binary = if cfg!(windows) && matches!(vendor, AcpVendorId::Grok | AcpVendorId::Claude) {
        npmEntry(vendor, &binDir(prefix)).ok_or("暂存包未提供原生程序")?
    } else {
        binDir(prefix).join(if cfg!(windows) { format!("{name}.cmd") } else { name.to_owned() })
    };
    let actual = tokio::task::spawn_blocking(move || match vendor {
        AcpVendorId::Grok => coda_local_kernel::acp::grok::probeBinary(binary).map(|p| p.version),
        _ => installedVersion(vendor, binary),
    })
    .await
    .map_err(|_| "检查被中断".to_owned())??;
    if actual != version {
        return Err("暂存程序与包版本不一致".into());
    }
    Ok(version)
}

/// `isolated` 为 Coda 自装：独立缓存与指定源；`None` 时沿用用户自己的 npm 配置。
async fn npmInstall(
    job: &Arc<Job>,
    npm: &Npm,
    prefix: &Path,
    package: &str,
    isolated: Option<(PathBuf, bool)>,
    cached: bool,
) -> Result<(), String> {
    // 配置与工作目录保持空白，避免用户、全局和项目 .npmrc 覆写依赖的注册表。
    let config = tempfile::tempdir().map_err(|err| err.to_string())?;
    let mut args = vec![npm.cli.to_string_lossy().into_owned(),
        format!("--userconfig={}", config.path().join("user.npmrc").display()),
        format!("--globalconfig={}", config.path().join("global.npmrc").display())];
    args.extend(["install", "-g", "--no-audit", "--no-fund", "--no-update-notifier", "--prefix"].map(str::to_owned));
    args.push(prefix.to_string_lossy().into_owned());
    if cached {
        args.push("--prefer-offline".to_owned());
    }
    let registry = if let Some((cache, mirror)) = isolated {
        args.push(format!("--cache={}", cache.display()));
        if mirror { mirrorRegistry } else { officialRegistry }
    } else {
        officialRegistry
    };
    args.push(format!("--registry={registry}"));
    if let Some((scope, _)) = package.split_once('/') {
        args.push(format!("--{scope}:registry={registry}"));
    }
    // npm 11 默认不运行依赖的安装脚本。macOS 上只放行官方这一个：给 node-pty 自带的辅助程序补执行权限。
    if cfg!(target_os = "macos") && package.starts_with("@deepseek-ai/dsh@") {
        args.push("--allow-scripts=@deepseek-ai/dsh-subprocess-local".to_owned());
    }
    args.push(package.to_owned());
    let dirs: Vec<PathBuf> = npm.node.parent().map(Path::to_path_buf).into_iter().collect();
    let mut env = vec![("PATH".to_owned(), pathWith(&dirs))];
    if !cached && package.starts_with("@xai-official/grok@") {
        // 官方 postinstall 会更新 GROK_HOME 中的程序，暂存步骤限定在临时目录。
        env.push(("GROK_HOME".to_owned(), prefix.join(".grok").to_string_lossy().into_owned()));
    }
    job.run(npm.node.clone(), args, env, Some(config.path().to_path_buf())).await.map(|_| ())
}

fn packageFailure(err: impl std::fmt::Display) -> AcpError {
    AcpError::unavailable("KERNEL_REGISTRY_FAILED", err.to_string())
}

pub(super) async fn officialCatalog() -> Result<Value, AcpError> {
    let dir = tempfile::tempdir().map_err(packageFailure)?;
    let path = dir.path().join("registry.json");
    let client = downloadClient().map_err(packageFailure)?;
    let source = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";
    fetchFile(&client, source, "ACP 目录", &path, 4 * 1024 * 1024, &CancellationToken::new(), |_, _| {})
        .await.map_err(packageFailure)?;
    let bytes = tokio::fs::read(path).await.map_err(packageFailure)?;
    serde_json::from_slice(&bytes).map_err(packageFailure)
}

pub(super) fn validPackage(name: &str, version: &str) -> bool {
    static package: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]*$").expect("固定正则")
    });
    name.len() <= 214 && package.is_match(name)
        && semver::Version::parse(version).is_ok_and(|v| v.pre.is_empty() && v.build.is_empty())
}

/// 直接交给受管 Node.js 执行，避开 shell、系统 PATH 查找与 npm 生成的命令包装。
pub(super) fn packageEntry(
    root: &ManagedRoot, dir: &Path, name: &str, version: &str,
) -> Result<(PathBuf, String), AcpError> {
    let npm = Npm::managed(&root.nodeDir()).ok_or_else(|| packageFailure("缺少 Coda 管理的 Node.js"))?;
    let package = dir.join("node_modules").join(name);
    let base = dunce::canonicalize(&package).map_err(packageFailure)?;
    if !base.starts_with(dunce::canonicalize(dir).map_err(packageFailure)?) {
        return Err(packageFailure("内核包目录无效"));
    }
    let manifest = std::fs::read(base.join("package.json")).map_err(packageFailure)?;
    let info: Value = serde_json::from_slice(&manifest).map_err(packageFailure)?;
    if info["name"] != name || info["version"] != version {
        return Err(packageFailure("安装的包名或版本与 ACP 目录不一致"));
    }
    let bin = &info["bin"];
    let executable = bin.as_str().or_else(|| {
        let bins = bin.as_object()?;
        if bins.len() == 1 {
            bins.values().next()?.as_str()
        } else {
            bins.get(name.rsplit('/').next()?)?.as_str()
        }
    }).ok_or_else(|| packageFailure("该包没有唯一的命令行入口"))?;
    let file = dunce::canonicalize(base.join(executable)).map_err(packageFailure)?;
    if !file.starts_with(&base) || !file.is_file()
        || !matches!(file.extension().and_then(|ext| ext.to_str()), Some("js" | "mjs" | "cjs"))
    {
        return Err(packageFailure("仅支持包内的 Node.js 入口"));
    }
    Ok((npm.node, file.to_string_lossy().into_owned()))
}

pub(super) async fn installPackage(
    job: &Arc<Job>, root: &ManagedRoot, dir: &Path, name: &str, version: &str,
) -> Result<(), AcpError> {
    if !validPackage(name, version) {
        return Err(packageFailure("需要固定版本的 npm 包"));
    }
    // 与 dsh 的安装共用同一份经过校验的 Node.js。
    let npm = {
        let _nodeLock = lockKernel(AcpVendorId::Dsh)?;
        ensureNode(job, root, false).await.map_err(|err| packageFailure(err.message))?
    };
    if dir.exists() {
        return packageEntry(root, dir, name, version).map(|_| ());
    }
    let parent = dir.parent().ok_or_else(|| packageFailure("内核安装目录无效"))?;
    std::fs::create_dir_all(parent).map_err(packageFailure)?;
    let stage = tempfile::Builder::new().prefix(".staging-").tempdir_in(parent).map_err(packageFailure)?;
    let cwd = stage.path();
    std::fs::write(cwd.join("package.json"), r#"{"private":true}"#).map_err(packageFailure)?;
    let args = vec![
        npm.cli.to_string_lossy().into_owned(), "install".into(),
        "--no-audit".into(), "--no-fund".into(), "--ignore-scripts".into(), "--no-update-notifier".into(),
        "--prefix".into(), cwd.to_string_lossy().into_owned(),
        format!("--userconfig={}", cwd.join("user.npmrc").display()),
        format!("--globalconfig={}", cwd.join("global.npmrc").display()),
        format!("--cache={}", root.0.join("npmCache").display()),
        format!("--registry={officialRegistry}"), format!("{name}@{version}"),
    ];
    let dirs = npm.node.parent().map(Path::to_path_buf).into_iter().collect::<Vec<_>>();
    job.run(npm.node, args, vec![("PATH".into(), pathWith(&dirs))], Some(cwd.to_owned()))
        .await.map_err(packageFailure)?;
    packageEntry(root, cwd, name, version)?;
    std::fs::rename(cwd, dir).map_err(packageFailure)
}

async fn ensureNode(job: &Arc<Job>, root: &ManagedRoot, mirror: bool) -> Result<Npm, JobError> {
    let target = root.nodeDir();
    if let Some(npm) = Npm::managed(&target) {
        return Ok(npm);
    }
    let (suffix, digest) = nodeAsset().ok_or("暂不支持在这台电脑上自动安装 Node.js")?;
    let parent = root.0.join("node");
    std::fs::create_dir_all(&parent).map_err(|err| err.to_string())?;
    let staging = tempfile::Builder::new().prefix(".staging-").tempdir_in(&parent).map_err(|err| err.to_string())?;
    let name = format!("node-v{managedNodeVersion}-{suffix}");
    let base = if mirror { "https://registry.npmmirror.com/-/binary/node" } else { "https://nodejs.org/dist" };
    let archive = staging.path().join(&name);
    job.step(&format!("下载 Node.js {managedNodeVersion}"));
    let client = downloadClient()?;
    let url = format!("{base}/v{managedNodeVersion}/{name}");
    let (actual, _, _) = fetchFile(&client, &url, "Node.js", &archive, maxNodeBytes, &job.cancel, |received, total| {
        let mut state = job.state.lock();
        state.received = received;
        state.total = total;
    })
    .await?;
    if actual != digest {
        return Err("Node.js 文件校验失败，请重试".into());
    }
    job.step("解压 Node.js");
    let folder = name.trim_end_matches(".tar.gz").trim_end_matches(".zip").to_owned();
    if cfg!(windows) {
        // Windows 10 起自带 bsdtar，可以解 zip。
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let args = vec!["-xf".to_owned(), name.clone()];
        job.run(system.join(r"System32\tar.exe"), args, Vec::new(), Some(staging.path().to_path_buf())).await?;
    } else {
        let (from, to) = (archive.clone(), staging.path().to_path_buf());
        tokio::task::spawn_blocking(move || extractTarGz(&from, &to))
            .await
            .map_err(|_| "解压被中断".to_owned())?
            .map_err(|err| format!("解压 Node.js 失败：{err}"))?;
    }
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|err| err.to_string())?;
    }
    std::fs::rename(staging.path().join(folder), &target).map_err(|err| err.to_string())?;
    Npm::managed(&target).ok_or_else(|| "Node.js 安装不完整，请重试".into())
}

/// `dsh plugin` 需要 pnpm：用户自己的优先，没有就装一份到 Coda 目录。返回要放进 `PATH` 最前面的目录。
async fn ensurePnpm(job: &Arc<Job>, root: &ManagedRoot, dsh: &Path) -> Result<Vec<PathBuf>, JobError> {
    let program = if cfg!(windows) { "pnpm.cmd" } else { "pnpm" };
    let own = binDir(&root.pnpmDir());
    if own.join(program).is_file() {
        return Ok(vec![own]);
    }
    let (_, _, path) = dshCommand(dsh)?;
    if std::env::split_paths(&path).any(|dir| dir.join(program).is_file()) {
        return Ok(Vec::new());
    }
    let near: Vec<PathBuf> = dsh.parent().map(Path::to_path_buf).into_iter().collect();
    let npm = match Npm::managed(&root.nodeDir()).or_else(|| Npm::system(&near)) {
        Some(npm) => npm,
        None => ensureNode(job, root, false).await?,
    };
    job.step("准备插件工具 pnpm");
    let parent = root.0.join("pnpm");
    std::fs::create_dir_all(&parent).map_err(|err| err.to_string())?;
    let staging = tempfile::Builder::new().prefix(".staging-").tempdir_in(&parent).map_err(|err| err.to_string())?;
    let prefix = staging.path().join("pnpm");
    std::fs::create_dir(&prefix).map_err(|err| err.to_string())?;
    let package = format!("pnpm@{managedPnpmVersion}");
    npmInstall(job, &npm, &prefix, &package, Some((staging.path().join("cache"), false)), false).await?;
    if root.pnpmDir().exists() {
        std::fs::remove_dir_all(root.pnpmDir()).map_err(|err| err.to_string())?;
    }
    std::fs::rename(&prefix, root.pnpmDir()).map_err(|err| err.to_string())?;
    Ok(vec![own])
}
