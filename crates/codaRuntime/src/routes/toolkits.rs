//! 同一宿主内的 ACP 注入和 MCP 授权共享工具包。回调只在实际调用时升级宿主或工具包。
#[cfg(any(feature = "harness", feature = "work"))]
use super::RemoteClient;
#[cfg(all(
    feature = "localKernel",
    any(target_os = "linux", target_os = "macos", windows)
))]
use crate::browserToolkit::BrowserToolkit;
#[cfg(feature = "harness")]
use crate::harnessToolkit::Toolkit;
#[cfg(feature = "localKernel")]
use crate::kernelToolkit::{Injector, memory::MemoryToolkit};
#[cfg(feature = "harness")]
use crate::kernelToolkit::sessions::SessionsToolkit;
#[cfg(feature = "science")]
use crate::kernelToolkit::science::ScienceToolkit;
#[cfg(feature = "work")]
use crate::workspaceToolkit::WorkspaceToolkit;
use crate::{desktop::DesktopHost, mcpServer::access::Access};
use std::{
    path::PathBuf,
    sync::{Arc, OnceLock, Weak},
};

pub(super) struct Toolkits {
    #[cfg(any(feature = "harness", feature = "work"))]
    data: PathBuf,
    host: Weak<DesktopHost>,
    #[cfg(feature = "harness")]
    harness: OnceLock<Arc<Toolkit>>,
    #[cfg(feature = "harness")]
    sessions: OnceLock<Arc<SessionsToolkit>>,
    #[cfg(all(
        feature = "localKernel",
        any(target_os = "linux", target_os = "macos", windows)
    ))]
    browser: OnceLock<Arc<BrowserToolkit>>,
    #[cfg(feature = "localKernel")]
    memory: OnceLock<Arc<MemoryToolkit>>,
    #[cfg(feature = "science")]
    science: OnceLock<Arc<ScienceToolkit>>,
    #[cfg(feature = "work")]
    workspace: OnceLock<Arc<WorkspaceToolkit>>,
}

impl Toolkits {
    pub(super) fn new(data: PathBuf, host: &Arc<DesktopHost>) -> Self {
        #[cfg(not(any(feature = "harness", feature = "work")))]
        let _ = data;
        Self {
            #[cfg(any(feature = "harness", feature = "work"))]
            data,
            host: Arc::downgrade(host),
            #[cfg(feature = "harness")]
            harness: OnceLock::new(),
            #[cfg(feature = "harness")]
            sessions: OnceLock::new(),
            #[cfg(all(
                feature = "localKernel",
                any(target_os = "linux", target_os = "macos", windows)
            ))]
            browser: OnceLock::new(),
            #[cfg(feature = "localKernel")]
            memory: OnceLock::new(),
            #[cfg(feature = "science")]
            science: OnceLock::new(),
            #[cfg(feature = "work")]
            workspace: OnceLock::new(),
        }
    }

    // 客户端可能迟于工具包就绪，每次都通过本宿主的停服准入重新取端口。
    #[cfg(feature = "localKernel")]
    fn port(&self) -> impl Fn() -> Option<u16> + Send + Sync + 'static {
        let host = self.host.clone();
        move || host.upgrade()?.activeToolkit().ok()?.target.port()
    }

    #[cfg(feature = "harness")]
    pub(super) fn harness(&self) -> &Arc<Toolkit> {
        self.harness.get_or_init(|| {
            let host = self.host.clone();
            Toolkit::new(
                self.data.clone(),
                move || Some(host.upgrade()?.activeToolkit().ok()?.target.hub()),
                self.port(),
            )
        })
    }

    #[cfg(feature = "harness")]
    fn sessions(&self) -> &Arc<SessionsToolkit> {
        self.sessions
            .get_or_init(|| SessionsToolkit::new(self.host.clone(), self.port()))
    }

    #[cfg(all(
        feature = "localKernel",
        any(target_os = "linux", target_os = "macos", windows)
    ))]
    fn browser(&self) -> &Arc<BrowserToolkit> {
        self.browser.get_or_init(|| BrowserToolkit::new(self.host.clone()))
    }

    #[cfg(feature = "localKernel")]
    fn memory(&self) -> &Arc<MemoryToolkit> {
        self.memory
            .get_or_init(|| MemoryToolkit::new(self.host.clone(), self.port()))
    }

    #[cfg(feature = "science")]
    pub(super) fn science(&self) -> &Arc<ScienceToolkit> {
        self.science.get_or_init(|| {
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            let browser = {
                let toolkit = self.browser().clone();
                move || toolkit.isAvailable()
            };
            #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
            let browser = || false;
            ScienceToolkit::new(self.host.clone(), self.port(), browser)
        })
    }

    #[cfg(feature = "work")]
    pub(super) fn workspace(&self) -> &Arc<WorkspaceToolkit> {
        self.workspace.get_or_init(|| {
            let host = self.host.clone();
            WorkspaceToolkit::new(self.data.clone(), move || {
                let host = host.upgrade()?;
                if host.isMobile() || host.workbench().ok()? == crate::profile::Workbench::Missing {
                    return None;
                }
                host.workspaceHub().ok()
            })
        })
    }

    /// 每个内核独立记录自己签发的组合授权，同一宿主复用底层工具包。
    #[cfg(feature = "localKernel")]
    pub(super) fn injector(
        &self,
        browserModel: impl Fn(&str) -> Option<crate::builtinTools::BrowserModel> + Send + Sync + 'static,
        toolsFull: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Arc<Injector> {
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let _ = (browserModel, toolsFull);
        Injector::new(
            #[cfg(feature = "harness")]
            self.harness().clone(),
            #[cfg(feature = "harness")]
            self.sessions().clone(),
            #[cfg(feature = "work")]
            self.workspace().clone(),
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            (self.browser().clone(), Arc::new(browserModel), Arc::new(toolsFull)),
            self.memory().clone(),
            #[cfg(feature = "science")]
            self.science().clone(),
        )
    }

    pub(super) fn register(&self, access: &Access) {
        #[cfg(feature = "localKernel")]
        if let Some(host) = self.host.upgrade() {
            access.addGrantAuthority(crate::desktop::recall::prefix, host.recall.clone());
        }
        #[cfg(feature = "harness")]
        {
            access.addGrantAuthority(crate::harnessAccess::tokenPrefix, self.harness().clone());
            access.addGrantAuthority(crate::kernelToolkit::sessions::tokenPrefix, self.sessions().clone());
        }
        #[cfg(all(
            feature = "localKernel",
            any(target_os = "linux", target_os = "macos", windows)
        ))]
        access.addGrantAuthority(crate::browserToolkit::tokenPrefix, self.browser().clone());
        #[cfg(feature = "localKernel")]
        access.addGrantAuthority(crate::kernelToolkit::memory::tokenPrefix, self.memory().clone());
        #[cfg(feature = "science")]
        access.addGrantAuthority(crate::kernelToolkit::science::tokenPrefix, self.science().clone());
        #[cfg(feature = "work")]
        access.addGrantAuthority(
            crate::workspaceToolkit::grants::tokenPrefix,
            self.workspace().clone(),
        );
    }

    #[cfg(any(feature = "harness", feature = "work"))]
    pub(super) fn listen(&self, client: &RemoteClient) {
        #[cfg(feature = "harness")]
        let harness = Arc::downgrade(self.harness());
        #[cfg(feature = "work")]
        let workspace = Arc::downgrade(self.workspace());
        client.onLocalGatewayPort(Box::new(move |port| {
            #[cfg(feature = "harness")]
            if let Some(toolkit) = harness.upgrade() {
                toolkit.publishEndpoint(port);
            }
            #[cfg(feature = "work")]
            if let Some(toolkit) = workspace.upgrade() {
                toolkit.publishEndpoint(port);
            }
        }));
    }

    /// 调用方先清空端口监听器、关闭内核，最后才撤销授权并移除运行文件。
    pub(super) fn shutdown(&self) {
        #[cfg(feature = "harness")]
        if let Some(toolkit) = self.harness.get() {
            toolkit.shutdown();
        }
        #[cfg(feature = "harness")]
        if let Some(toolkit) = self.sessions.get() {
            toolkit.shutdown();
        }
        #[cfg(all(
            feature = "localKernel",
            any(target_os = "linux", target_os = "macos", windows)
        ))]
        if let Some(toolkit) = self.browser.get() {
            toolkit.shutdown();
        }
        #[cfg(feature = "localKernel")]
        if let Some(toolkit) = self.memory.get() {
            toolkit.shutdown();
        }
        #[cfg(feature = "science")]
        if let Some(toolkit) = self.science.get() {
            toolkit.shutdown();
        }
        #[cfg(feature = "work")]
        if let Some(toolkit) = self.workspace.get() {
            toolkit.shutdown();
        }
    }
}
