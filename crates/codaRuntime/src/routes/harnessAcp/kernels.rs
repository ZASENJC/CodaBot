//! 每个宿主按供应商惰性装配外部内核。脉搏和停服只能查看已启动的实例。
use super::super::toolkits::Toolkits;
use crate::{model::ModelAuthority, modelBridge::ModelBridge};
use coda_local_kernel::{
    acp::{AcpHub, AcpVendor, AcpVendorId, KernelHub, agy::AgyVendor, dsh::DshVendor},
    codex::CodexHub,
};
use std::{
    path::Path,
    sync::{Arc, OnceLock},
};

#[derive(Default)]
pub(in crate::routes) struct Kernels {
    agy: OnceLock<KernelHub>,
    dsh: OnceLock<KernelHub>,
    codex: OnceLock<KernelHub>,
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
        let slot = match vendor {
            AcpVendorId::Agy => &self.agy,
            AcpVendorId::Dsh => &self.dsh,
            AcpVendorId::Codex => &self.codex,
        };
        slot.get_or_init(|| {
            let root = data.join("harness");
            let version = env!("CARGO_PKG_VERSION");
            // dsh 和 codex 共用本机模型桥。agy 无需启动它。
            let bridge = || {
                self.modelBridge
                    .get_or_init(|| ModelBridge::new(model.cloned(), data))
                    .clone()
            };
            let vendor: Arc<dyn AcpVendor> = match vendor {
                AcpVendorId::Agy => Arc::new(AgyVendor),
                AcpVendorId::Dsh => {
                    let vendor = DshVendor::new(root.clone());
                    vendor.setModelHost(bridge());
                    Arc::new(vendor)
                }
                AcpVendorId::Codex => {
                    let hub = CodexHub::new(root, version);
                    hub.setModelHost(bridge());
                    hub.setMcpInjector(toolkits.injector());
                    return KernelHub::Codex(hub);
                }
            };
            let hub = AcpHub::new(root, version, vendor);
            hub.setMcpInjector(toolkits.injector());
            KernelHub::Acp(hub)
        })
    }

    /// 用过的内核；还没用过时为空，不会因此创建。
    #[cfg(feature = "harness")]
    pub(in crate::routes) fn known(&self, vendor: AcpVendorId) -> Option<&KernelHub> {
        match vendor {
            AcpVendorId::Agy => self.agy.get(),
            AcpVendorId::Dsh => self.dsh.get(),
            AcpVendorId::Codex => self.codex.get(),
        }
    }

    pub(in crate::routes) fn started(&self) -> impl Iterator<Item = &KernelHub> {
        [self.agy.get(), self.dsh.get(), self.codex.get()]
            .into_iter()
            .flatten()
    }

    pub(in crate::routes) async fn shutdown(&self) {
        for hub in self.started() {
            hub.shutdown().await;
        }
        if let Some(bridge) = self.modelBridge.get() {
            bridge.shutdown();
        }
    }
}
