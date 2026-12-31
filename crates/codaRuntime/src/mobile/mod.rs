//! 原生移动宿主通过进程内路由处理本机请求和电脑接力。
#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(feature = "bot")]
mod clear;
mod companion;
#[cfg(feature = "bot")]
mod direct;
mod native;
mod pairing;
mod platform;
#[cfg(feature = "bot")]
mod secure;
mod sessions;
mod signing;
mod transport;

pub use transport::MobileCall;

use crate::{
    dispatch::NativeDispatch,
    media::{BackgroundActivityHost, MediaTaskEngine, NativeMediaTasks},
    model::ModelAuthority,
    plugins::{NativeServicesConfig, PluginRuntime, PluginRuntimeConfig, PluginServices},
    routes::{
        Control, ControlRoutes, LocalUpdateInfo, MusicPulseFrame, RemoteClient, RemoteClientConfig,
        Shell, UpdateFault, UpdateProgressEvent, UpdateTarget, WorkbenchSource,
    },
    settings::SettingsStore,
    turn::TurnError,
};
use async_trait::async_trait;
use axum::http::StatusCode;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountConfig},
    gateway::{ExecutionDevice, NativeRoutes},
    lanTls,
    lease::Leases,
    offlineProviders::OfflineProviderStore,
};
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use std::{fs, io, path::PathBuf, sync::Arc};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

const defaultAccountOrigin: &str = "https://auth.codabot.app";
const defaultGatewayOrigin: &str = "https://gateway.codabot.app";
const defaultWorkbenchOrigin: &str = "https://web.codabot.app";

fn resolveServiceOrigin(envName: &str, baked: Option<&str>, fallback: &str) -> Option<String> {
    if let Ok(runtimeVal) = std::env::var(envName) {
        let trimmed = runtimeVal.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    if let Some(bakedVal) = baked {
        let trimmed = bakedVal.trim();
        return (!trimmed.is_empty()).then(|| trimmed.to_owned());
    }
    Some(fallback.to_owned())
}

pub struct MobileHostConfig {
    pub dataDir: PathBuf,
    pub botHome: PathBuf,
    pub webRoot: PathBuf,
    pub deviceName: String,
    pub deviceUniqueId: Option<String>,
    pub appVersion: String,
    pub initialLifecycleRevision: i64,
    pub initialAttached: bool,
    pub lifeChanged: extern "C" fn(),
}

struct MobileLifecycle {
    state: Mutex<(i64, bool)>,
}

impl MobileLifecycle {
    fn new(revision: i64, attached: bool) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new((revision, attached)),
        })
    }

    fn set(&self, revision: i64, attached: bool) -> bool {
        let mut state = self.state.lock();
        if revision <= state.0 {
            return false;
        }
        *state = (revision, attached);
        true
    }

    fn closeAccepting(&self) {
        self.state.lock().1 = false;
    }

    fn acceptingWork(&self) -> bool {
        self.state.lock().1
    }
}

impl BackgroundActivityHost for MobileLifecycle {
    fn check(&self) -> Result<(), TurnError> {
        if self.acceptingWork() {
            return Ok(());
        }
        Err(TurnError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "应用正在关闭，请回到应用后重试",
        ))
    }
}

struct MobileShell {
    updateInfo: LocalUpdateInfo,
}

#[async_trait]
impl Shell for MobileShell {
    fn activateWindow(&self) {}

    async fn accountChanged(&self) {}

    async fn pageReady(&self, _failed: bool) -> Result<(), String> {
        Ok(())
    }

    fn openDevTools(&self) -> Result<(), String> {
        Err("移动端不支持开发者工具".to_owned())
    }

    fn dispatchProtocol(&self, _action: &str, _detail: Value) -> Result<(), String> {
        Err("移动端不支持桌面协议派发".to_owned())
    }

    async fn readClipboardText(&self) -> Result<Option<String>, String> {
        Ok(None)
    }

    async fn writeClipboardText(&self, _text: String) -> Result<(), String> {
        Err("移动端请使用系统剪贴板".to_owned())
    }

    async fn readClipboardImage(&self) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }

    async fn writeClipboardImage(&self, _png: Vec<u8>) -> Result<(), String> {
        Err("移动端不支持写入图片到系统剪贴板".to_owned())
    }

    async fn selectDirectory(&self) -> Result<Option<PathBuf>, String> {
        Err("移动端不支持选择工作目录".to_owned())
    }

    async fn selectSaveFile(&self, _fileName: String) -> Result<Option<PathBuf>, String> {
        Err("移动端请使用系统导出保存".to_owned())
    }

    fn subscribeMusicPulse(&self) -> Option<broadcast::Receiver<MusicPulseFrame>> {
        None
    }

    fn updateInfo(&self) -> LocalUpdateInfo {
        self.updateInfo.clone()
    }

    async fn updateCheck(&self, _baseUrl: String) -> Result<UpdateTarget, UpdateFault> {
        Err(UpdateFault::local("移动端不支持桌面包更新"))
    }

    async fn updateDownload(
        &self,
        _baseUrl: String,
        _onProgress: Arc<dyn Fn(UpdateProgressEvent) + Send + Sync>,
    ) -> Result<UpdateTarget, UpdateFault> {
        Err(UpdateFault::local("移动端不支持桌面包更新"))
    }

    async fn updateVerify(
        &self,
        _baseUrl: String,
        _tarSha256: String,
    ) -> Result<UpdateTarget, UpdateFault> {
        Err(UpdateFault::local("移动端不支持桌面包更新"))
    }

    async fn updateApply(
        &self,
        _baseUrl: String,
        _onHandoffFailed: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<String, UpdateFault> {
        Err(UpdateFault::local("移动端不支持桌面包更新"))
    }

    fn finishUpdateApply(&self, _handoffId: String, _ok: bool) {}

    fn workbenchSource(&self) -> WorkbenchSource {
        WorkbenchSource::Unavailable
    }

    fn harnessSource(&self) -> WorkbenchSource {
        WorkbenchSource::Unavailable
    }

    fn scienceSource(&self) -> WorkbenchSource {
        WorkbenchSource::Unavailable
    }
}

pub struct MobileHost {
    historyGate: Arc<tokio::sync::RwLock<()>>,
    #[cfg(feature = "bot")]
    historyClear: clear::HistoryClear,
    signer: signing::Signer,
    companion: companion::Companion,
    #[cfg(feature = "bot")]
    direct: direct::Direct,
    lifecycle: Arc<MobileLifecycle>,
    remoteClient: Arc<RemoteClient>,
    controlRoutes: Arc<ControlRoutes>,
    dispatch: Arc<NativeDispatch>,
    shutdownToken: CancellationToken,
}

impl MobileHost {
    /// 原生 UI 在进程内调用路由，无需监听 HTTP 或下发浏览器启动票据。
    pub async fn startNative(config: MobileHostConfig) -> io::Result<Arc<Self>> {
        crate::ensureCryptoProvider();
        fs::create_dir_all(&config.dataDir)?;
        fs::create_dir_all(&config.botHome)?;
        platform::restoreHistory(&config.botHome)?;
        if coda_core::diagnostics::init(coda_core::diagnostics::Options {
            dir: config.dataDir.join("logs"),
            home: None,
            totalBytes: coda_core::diagnostics::mobileTotalBytes,
            development: cfg!(debug_assertions),
            trackExit: false,
            version: config.appVersion.clone(),
        })
        .is_ok()
        {
            tracing::info!(version = %config.appVersion, os = std::env::consts::OS, "Coda 本机宿主启动");
        }

        let ssoOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_ACCOUNT_ORIGIN",
            option_env!("CODA_DESKTOP_ACCOUNT_ORIGIN"),
            defaultAccountOrigin,
        );
        let gatewayOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_GATEWAY_ORIGIN",
            option_env!("CODA_DESKTOP_GATEWAY_ORIGIN"),
            defaultGatewayOrigin,
        );
        let workbenchOrigin = resolveServiceOrigin(
            "CODA_DESKTOP_WORKBENCH_ORIGIN",
            option_env!("CODA_DESKTOP_WORKBENCH_ORIGIN"),
            defaultWorkbenchOrigin,
        );

        let account = match ssoOrigin {
            Some(sso) => {
                let authority = DesktopAccountAuthority::new(DesktopAccountConfig {
                    dataDir: config.dataDir.clone(),
                    isolatedDataDir: false,
                    ssoOrigin: sso,
                    gatewayOrigin,
                    workbenchOrigin,
                })
                .map_err(|err| {
                    io::Error::other(format!("无法初始化手机账号权威：{}", err.code()))
                })?;
                Some(authority)
            }
            None => None,
        };
        let providers = OfflineProviderStore::open(&config.dataDir, false)
            .map_err(io::Error::other)?;
        let model = account.as_ref().map(|a| {
            ModelAuthority::new(
                a.clone(),
                providers.clone(),
                vec![config.botHome.clone()],
                config.appVersion.clone(),
            )
            .withUsageDir(config.dataDir.clone())
        });
        let settings = Arc::new(
            SettingsStore::open(&config.dataDir).map_err(|e| io::Error::other(e.to_string()))?,
        );
        settings
            .prepareOnStartup()
            .map_err(|err| io::Error::other(err.message))?;
        let memory = crate::desktop::memory::open(&config.dataDir).map_err(io::Error::other)?;

        let mediaEngine = MediaTaskEngine::forMobile(account.clone(), providers.clone());
        let mediaService = NativeMediaTasks::new(
            mediaEngine.clone(),
            Some((config.dataDir.clone(), settings.clone())),
        );
        let vaultProfile = lanTls::deriveVaultProfile(&config.dataDir, false)
            .map_err(|err| io::Error::other(format!("无法初始化安全存储配置：{}", err.code())))?;
        // 内置工具按编译目标装配，支持范围由原生适配层决定。
        let plugins = platform::builtinTools.then(|| {
            let runtime = PluginRuntime::new(
                PluginRuntimeConfig {
                    builtins: crate::builtinTools::catalog,
                    installDir: config.dataDir.join("toolsV2"),
                    productBundle: None,
                    builtinDir: None,
                    dataRoot: config.dataDir.clone(),
                },
                PluginServices::native(NativeServicesConfig {
                    dataRoot: config.dataDir.clone(),
                    account: account.clone(),
                    providers: Some(providers.clone()),
                    model: model.clone(),
                    media: Some(mediaService.clone()),
                    overlay: None,
                    profile: vaultProfile.clone(),
                }),
            );
            runtime.setProtectedRoots(config.botHome.clone(), vec![config.webRoot.clone()]);
            runtime
        });
        let (dispatch, desktopHost) = crate::desktop::routesWithRegistry(
            config.dataDir.clone(),
            config.botHome.clone(),
            model.clone(),
            None,
            vec![config.webRoot.clone()],
            config.appVersion.clone(),
            memory.clone(),
            None,
            plugins.clone(),
            None,
            Some(mediaService),
        )
        .map_err(io::Error::other)?;
        desktopHost.setMobile(true);
        if let Some(parent) = config.botHome.parent() {
            desktopHost.setUserHome(parent.to_path_buf());
        }

        dispatch
            .turns()
            .setBackground(mediaEngine.backgroundActivity().clone());

        let shell: Arc<dyn Shell> = Arc::new(MobileShell {
            updateInfo: LocalUpdateInfo {
                identifier: "app.codabot.ios".to_owned(),
                version: config.appVersion.clone(),
                channel: if cfg!(debug_assertions) {
                    "dev".to_owned()
                } else {
                    "stable".to_owned()
                },
                hash: String::new(),
                officialUrl: String::new(),
                githubUrl: String::new(),
                manualUpdate: true,
                unavailable: true,
                downloadUrl: None,
            },
        });

        let device = Arc::new(RwLock::new(ExecutionDevice::Local));
        let remoteClient = RemoteClient::open(RemoteClientConfig {
            dataDir: config.dataDir.clone(),
            vaultProfile,
            appVersion: config.appVersion.clone(),
            settings: settings.clone(),
            account: account.clone(),
            mobileLink: None,
            device,
            shell: shell.clone(),
            deviceName: Some(if config.deviceName.trim().is_empty() {
                platform::deviceName.to_owned()
            } else {
                config.deviceName.trim().to_owned()
            }),
            deviceUniqueId: config.deviceUniqueId,
        })?;

        let controlCore = Control::new(
            config.dataDir.clone(),
            config.botHome.clone(),
            account,
            providers,
            model,
            mediaEngine.clone(),
            shell,
            settings,
            memory,
            None,
            None,
            None,
            desktopHost.clone(),
            true,
        );
        controlCore.setRemoteClient(remoteClient.clone());
        // 只供联网搜索设置使用。`enabled` 为假，插件管理路由仍不开放。
        controlCore.setPluginAdminConfig(crate::routes::PluginAdminConfig {
            enabled: false,
            runtime: plugins,
            productToolsDir: None,
            v2BuiltinDir: None,
            nodesDir: None,
            extDir: None,
        });

        let innerRoutes: Arc<dyn NativeRoutes> = dispatch.clone();
        let controlRoutes = ControlRoutes::new(controlCore, dispatch.clone(), innerRoutes);
        desktopHost.setOperationRouter(controlRoutes.clone());

        let lifecycle =
            MobileLifecycle::new(config.initialLifecycleRevision, config.initialAttached);
        mediaEngine.backgroundActivity().setHost(lifecycle.clone());
        remoteClient.startHeartbeat(&tokio::runtime::Handle::current());
        #[cfg(feature = "bot")]
        let historyClear = clear::HistoryClear::default();
        #[cfg(feature = "bot")]
        historyClear.restore(&config.dataDir);
        let host = Arc::new(Self {
            historyGate: Default::default(),
            #[cfg(feature = "bot")]
            historyClear,
            signer: signing::Signer::default(),
            companion: Default::default(),
            #[cfg(feature = "bot")]
            direct: direct::Direct::new(config.lifeChanged),
            lifecycle,
            remoteClient,
            controlRoutes,
            dispatch,
            shutdownToken: CancellationToken::new(),
        });
        #[cfg(feature = "bot")]
        {
            host.refreshLifeActivity();
            let weak = Arc::downgrade(&host);
            let lifeChanged = config.lifeChanged;
            tokio::spawn(Self::watchDirect(weak.clone()));
            let runner = weak.clone();
            host.controlRoutes.control().setDirectRunner(Box::new(move |action| {
                let host = runner.upgrade();
                Box::pin(async move {
                    host.ok_or_else(TurnError::stopping)?.runDirect(action).await
                })
            }));
            tokio::spawn(Control::watchLifeCloud(
                Arc::downgrade(host.controlRoutes.control()),
                move || weak.upgrade()?.admitLifeSync(),
                move || lifeChanged(),
            ));
        }
        Ok(host)
    }

    #[cfg(feature = "bot")]
    fn refreshLifeActivity(&self) {
        let state = self.lifecycle.state.lock();
        let active = state.1 && !self.historyClear.paused();
        self.controlRoutes.control().lifeActive.send_replace(active);
        if active {
            self.direct.wake();
        }
    }

    pub fn setLifecycle(&self, revision: i64, attached: bool) {
        if !self.lifecycle.set(revision, attached) {
            return;
        }
        #[cfg(feature = "bot")]
        self.refreshLifeActivity();
        if !attached {
            #[cfg(feature = "bot")]
            self.historyClear.interrupt();
            self.signer.clear();
            self.companion.clear();
        }
    }

    pub async fn shutdown(&self) {
        self.lifecycle.closeAccepting();
        self.dispatch.closeAdmission();
        self.shutdownToken.cancel();
        self.remoteClient.shutdown();
        self.controlRoutes.control().shutdownA2a();
        self.controlRoutes.control().shutdownMedia().await;
        let _ = self.dispatch.shutdown().await;
        Leases::releaseAll();
    }
}
