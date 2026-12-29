//! 本机内核会话的工具注入（仅 `localKernel` feature）：一个会话一个组合授权 ID，按开关签发各工具包，
//! 吊销与污点查询统一分派给已签发的各方。远程与会话工具包只随 `harness` 编译，协作空间只随 `work` 编译，受控浏览器只在桌面。
//! 工程记忆、会话与论文工具包在本目录。
#![allow(non_snake_case, non_upper_case_globals)]

pub(crate) mod grants;
#[cfg(feature = "harness")]
pub(crate) mod letter;
pub(crate) mod memory;
#[cfg(feature = "science")]
pub(crate) mod science;
#[cfg(feature = "harness")]
pub(crate) mod sessions;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use crate::browserToolkit::{BrowserToolkit, BrowserModelLookup};
#[cfg(feature = "harness")]
use crate::harnessToolkit::Toolkit;
#[cfg(feature = "work")]
use crate::workspaceToolkit::WorkspaceToolkit;
#[cfg(feature = "harness")]
use coda_local_kernel::acp::LetterGuard;
use coda_local_kernel::acp::{BrowserActivitySink, InjectOptions, InjectedServer, McpInjector};
use memory::MemoryToolkit;
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

/// 查询所属会话是否读过不可信内容。
pub(crate) type TaintProbe = Arc<dyn Fn() -> bool + Send + Sync>;

/// 一个会话已签发的各方授权。
#[derive(Clone, Default)]
struct Issued {
    /// 会话收到过远端来信，或换授权前已经读过不可信内容。
    tainted: bool,
    #[cfg(feature = "harness")]
    remote: Option<String>,
    #[cfg(feature = "work")]
    workspace: Option<String>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    browser: Option<String>,
    memory: Option<String>,
    #[cfg(feature = "harness")]
    sessions: Option<String>,
    #[cfg(feature = "science")]
    science: Vec<String>,
}

pub(crate) struct Injector {
    #[cfg(feature = "harness")]
    remote: Arc<Toolkit>,
    #[cfg(feature = "harness")]
    sessions: Arc<sessions::SessionsToolkit>,
    #[cfg(feature = "work")]
    workspace: Arc<WorkspaceToolkit>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    browser: Arc<BrowserToolkit>,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    browserModel: BrowserModelLookup,
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    toolsFull: crate::browserToolkit::AccessLookup,
    memory: Arc<MemoryToolkit>,
    #[cfg(feature = "science")]
    science: Arc<science::ScienceToolkit>,
    issued: Mutex<HashMap<String, Issued>>,
    me: Weak<Self>,
    /// 浏览器授权 → 组合授权，浏览器活动回调据此找到所属会话。
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    browserOwners: Arc<Mutex<HashMap<String, String>>>,
}

impl Injector {
    pub(crate) fn new(
        #[cfg(feature = "harness")] remote: Arc<Toolkit>,
        #[cfg(feature = "harness")] sessions: Arc<sessions::SessionsToolkit>,
        #[cfg(feature = "work")] workspace: Arc<WorkspaceToolkit>,
        #[cfg(any(target_os = "linux", target_os = "macos", windows))] browser: (Arc<BrowserToolkit>, BrowserModelLookup, crate::browserToolkit::AccessLookup),
        memory: Arc<MemoryToolkit>,
        #[cfg(feature = "science")] science: Arc<science::ScienceToolkit>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            #[cfg(feature = "harness")]
            remote,
            #[cfg(feature = "harness")]
            sessions,
            #[cfg(feature = "work")]
            workspace,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            browser: browser.0,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            browserModel: browser.1,
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            toolsFull: browser.2,
            memory,
            #[cfg(feature = "science")]
            science,
            issued: Default::default(),
            me: me.clone(),
            #[cfg(any(target_os = "linux", target_os = "macos", windows))]
            browserOwners: Default::default(),
        })
    }

    /// 已签发的各工具包一共列出多少字节的工具说明。
    #[cfg(feature = "harness")]
    fn listedBytes(&self, issued: &Issued) -> usize {
        let mut tools = Vec::new();
        if let Some(grant) = issued.remote.as_ref().and_then(|id| self.remote.grants().get(id)) {
            tools.extend(crate::harnessToolkit::grantTools(&grant));
        }
        #[cfg(feature = "work")]
        if let Some(grant) = issued.workspace.as_ref().and_then(|id| self.workspace.grants().get(id)) {
            tools.extend(crate::workspaceToolkit::grantTools(&grant));
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(id) = &issued.browser {
            tools.extend(self.browser.tool(id));
        }
        tools.extend(issued.memory.as_ref().and_then(|id| self.memory.grantTool(id)));
        sessions::toolBytes(&tools)
    }
}

impl McpInjector for Injector {
    fn issue(&self, cwd: &str, options: InjectOptions) -> Option<InjectedServer> {
        let grantId = format!("acp_{}", uuid::Uuid::new_v4().simple());
        let mut issued = Issued { tainted: options.tainted, ..Default::default() };
        let mut entries = Vec::new();
        // Science 会话只带论文工具包，工具的审查与执行都在进行中的研讨回合里。
        #[cfg(feature = "science")]
        if let Some(owner) = options.owner {
            (issued.science, entries) = self.science.issue(owner, options.browserDelegation)?;
        }
        #[cfg(feature = "harness")]
        if options.remoteToolkit
            && let Some(server) = self.remote.issue(cwd, options)
        {
            entries.extend(server.entries);
            issued.remote = Some(server.grantId);
        }
        #[cfg(feature = "work")]
        if options.workspaceToolkit
            && let Some((id, entry)) = self.workspace.issueAcp(cwd)
        {
            entries.push(entry);
            issued.workspace = Some(id);
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if options.browserToolkit
            && let Some((id, entry)) = self.browser.issueAcp(cwd, &grantId, self.browserModel.clone(), self.toolsFull.clone(), options.browserDelegation)
        {
            entries.push(entry);
            issued.browser = Some(id);
        }
        if options.memoryToolkit {
            let (owner, id) = (self.me.clone(), grantId.clone());
            let probe: TaintProbe = Arc::new(move || owner.upgrade().is_some_and(|i| i.tainted(&id)));
            if let Some((id, entry)) = self.memory.issue(cwd, probe) {
                entries.push(entry);
                issued.memory = Some(id);
            }
        }
        // 放在最后：内核装不下全部工具说明时，会话工具包让着其他几个。
        #[cfg(feature = "harness")]
        if options.sessionToolkit {
            let room = options.toolBytes.map(|limit| (limit as usize).saturating_sub(self.listedBytes(&issued)));
            if let Some((id, entry)) = self.sessions.issue(&grantId, room) {
                entries.push(entry);
                issued.sessions = Some(id);
            }
        }
        if entries.is_empty() {
            return None;
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(id) = &issued.browser {
            self.browserOwners.lock().insert(id.clone(), grantId.clone());
        }
        self.issued.lock().insert(grantId.clone(), issued);
        Some(InjectedServer { grantId, entries })
    }

    fn revoke(&self, grantId: &str) {
        let Some(issued) = self.issued.lock().remove(grantId) else {
            return;
        };
        #[cfg(feature = "harness")]
        if let Some(id) = issued.remote {
            McpInjector::revoke(self.remote.as_ref(), &id);
        }
        #[cfg(feature = "work")]
        if let Some(id) = issued.workspace {
            self.workspace.revokeGrant(&id);
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(id) = issued.browser {
            self.browser.revokeGrant(&id);
            self.browserOwners.lock().remove(&id);
        }
        if let Some(id) = issued.memory {
            self.memory.revoke(&id);
        }
        #[cfg(feature = "harness")]
        if let Some(id) = issued.sessions {
            self.sessions.revoke(&id);
        }
        #[cfg(feature = "science")]
        issued.science.iter().for_each(|id| self.science.revoke(id));
    }

    fn tainted(&self, grantId: &str) -> bool {
        let Some(issued) = self.issued.lock().get(grantId).cloned() else {
            return false;
        };
        if issued.tainted {
            return true;
        }
        #[cfg(feature = "harness")]
        if issued.remote.is_some_and(|id| McpInjector::tainted(self.remote.as_ref(), &id)) {
            return true;
        }
        #[cfg(feature = "work")]
        if issued.workspace.is_some_and(|id| self.workspace.grantTainted(&id)) {
            return true;
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if issued.browser.is_some_and(|id| self.browser.grantTainted(&id)) {
            return true;
        }
        false
    }

    #[cfg(feature = "harness")]
    fn guardLetter(&self, grantId: &str, guard: Weak<dyn LetterGuard>) {
        let issued = self.issued.lock().get_mut(grantId).map(|issued| {
            issued.tainted = true;
            issued.clone()
        });
        let Some(issued) = issued else {
            return;
        };
        if let Some(grant) = issued.remote.and_then(|id| self.remote.grants().get(&id)) {
            grant.letter.set(guard.clone());
        }
        if let Some(id) = issued.sessions {
            self.sessions.guardLetter(&id, guard.clone());
        }
        #[cfg(feature = "work")]
        if let Some(grant) = issued.workspace.and_then(|id| self.workspace.grants().get(&id)) {
            grant.letter.set(guard.clone());
        }
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(id) = issued.browser {
            self.browser.guardLetter(&id, guard);
        }
    }

    fn taint(&self, grantId: &str) {
        if let Some(issued) = self.issued.lock().get_mut(grantId) {
            issued.tainted = true;
        }
    }

    #[cfg(feature = "harness")]
    fn remoteLease(&self, grantId: &str) -> Option<String> {
        let issued = self.issued.lock();
        issued.get(grantId)?.remote.as_deref().map(crate::harnessToolkit::acpLease)
    }

    fn setBrowserSink(&self, sink: BrowserActivitySink) {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        {
            let owners = self.browserOwners.clone();
            self.browser.addActivitySink(Arc::new(move |id, browserSessionId| {
                let owner = owners.lock().get(id).cloned();
                if let Some(grantId) = owner {
                    sink(&grantId, browserSessionId);
                }
            }));
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        let _ = sink;
    }
}
