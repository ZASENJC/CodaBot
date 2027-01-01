//! 每个宿主按供应商惰性装配外部内核。脉搏和停服只能查看已启动的实例。
use super::super::toolkits::Toolkits;
use crate::{builtinTools::BrowserModel, model::ModelAuthority, modelBridge::ModelBridge};
use coda_local_kernel::{
    acp::{AcpHub, AcpVendor, AcpVendorId, KernelHub, agy::AgyVendor, dsh::DshVendor, grok::GrokVendor},
    codex::CodexHub,
};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, OnceLock},
};

#[derive(Default)]
pub(in crate::routes) struct Kernels {
    pub(in crate::routes) history: Arc<coda_local_kernel::history::ProjectHistory>,
    #[cfg(feature = "harness")]
    pub(in crate::routes) editingProject: parking_lot::Mutex<()>,
    builtins: OnceLock<HashMap<AcpVendorId, OnceLock<KernelHub>>>,
    pub(in crate::routes) registry: super::super::harnessKernels::Registry,
    modelBridge: OnceLock<Arc<ModelBridge>>,
}

impl Kernels {
    pub(in crate::routes) fn hub(
        &self,
        vendor: AcpVendorId,
        data: &Path,
        model: Option<&ModelAuthority>,
        toolkits: &Toolkits,
    ) -> &KernelHub {
        let slots = self.builtins.get_or_init(|| {
            AcpVendorId::BUILTINS
                .into_iter()
                .map(|id| (id, OnceLock::new()))
                .collect()
        });
        let slot = &slots[&vendor];
        slot.get_or_init(|| {
            let root = data.join("harness");
            let version = env!("CARGO_PKG_VERSION");
            // dsh、Grok Build 和 Codex 共用本机模型桥。agy 无需启动它。
            let bridge = || {
                self.modelBridge
                    .get_or_init(|| ModelBridge::new(model.cloned(), data))
                    .clone()
            };
            let vendor: Arc<dyn AcpVendor> = match vendor {
                AcpVendorId::Agy => Arc::new(AgyVendor),
                AcpVendorId::Claude => Arc::new(coda_local_kernel::acp::claude::ClaudeVendor::new(&root, bridge())),
                AcpVendorId::Grok => Arc::new(GrokVendor::new(&root, bridge())),
                AcpVendorId::Dsh => {
                    let vendor = DshVendor::new(root.clone());
                    vendor.setModelHost(bridge());
                    Arc::new(vendor)
                }
                AcpVendorId::Generic => unreachable!("登记程序由 registry 解析"),
                AcpVendorId::Codex => {
                    let hub = CodexHub::new(root, version);
                    let _ = hub.projectHistory.set(self.history.clone());
                    hub.setModelHost(bridge());
                    let weak = Arc::downgrade(&hub);
                    let permissions = weak.clone();
                    hub.setMcpInjector(toolkits.injector(move |grant| {
                        weak.upgrade()?.browserModel(grant).map(BrowserModel::selected)
                    }, move |grant| permissions.upgrade().is_some_and(|h| h.grantToolsFull(grant))));
                    return KernelHub::Codex(hub);
                }
            };
            let vendorId = vendor.id();
            let bridge = self.modelBridge.get().map(Arc::downgrade);
            let hub = AcpHub::new(root, version, vendor);
            hub.setProjectHistory(self.history.clone());
            let weak = Arc::downgrade(&hub);
            let permissions = weak.clone();
            hub.setMcpInjector(toolkits.injector(move |grant| {
                let (id, ticket) = weak.upgrade()?.browserModel(grant)?;
                match ticket {
                    Some(ticket) => bridge.as_ref()?.upgrade()?.browserModel(vendorId, &ticket, id),
                    None => Some(BrowserModel::selected(id)),
                }
            }, move |grant| permissions.upgrade().is_some_and(|h| h.grantToolsFull(grant))));
            KernelHub::Acp(hub)
        })
    }

    /// 用过的内核；还没用过时为空，不会因此创建。
    #[cfg(feature = "harness")]
    pub(in crate::routes) fn known(&self, vendor: AcpVendorId) -> Option<&KernelHub> {
        self.builtins.get()?.get(&vendor)?.get()
    }

    pub(in crate::routes) fn started(&self) -> impl Iterator<Item = &KernelHub> {
        AcpVendorId::BUILTINS
            .into_iter()
            .filter_map(|id| self.builtins.get()?.get(&id)?.get())
    }

    #[cfg(feature = "harness")]
    pub(in crate::routes) async fn shutdownHarness(&self) {
        if let Some(hub) = self.known(AcpVendorId::Grok) {
            hub.shutdown().await;
        }
        if let Some(hub) = self.known(AcpVendorId::Claude) {
            hub.shutdown().await;
        }
        self.registry.shutdown().await;
    }

    pub(in crate::routes) async fn shutdown(&self) {
        self.registry.shutdown().await;
        for hub in self.started() {
            hub.shutdown().await;
        }
        if let Some(bridge) = self.modelBridge.get() {
            bridge.shutdown();
        }
    }
}
