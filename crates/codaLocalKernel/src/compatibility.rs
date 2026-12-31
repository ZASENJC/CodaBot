//! 将已知版本、已完成的协议握手和连接实际拒绝的功能投影为同一份状态。
//! 只保存本机已知的能力名，不保存第三方请求或回复内容。
use crate::acp::{AcpVendorId, VendorFeatures, dsh::supportedDshVersions, protocol::AcpConnection};
use coda_contracts::ClientKernelCompatibility;
use parking_lot::Mutex;
use std::sync::{Arc, Weak};

pub(crate) struct Observed {
    vendor: AcpVendorId,
    version: String,
    issues: Mutex<Vec<&'static str>>,
}

impl Observed {
    pub fn new(vendor: AcpVendorId, version: &str) -> Self {
        Self { vendor, version: version.to_owned(), issues: Mutex::default() }
    }

    pub fn missing(&self, name: &'static str) -> bool {
        let mut issues = self.issues.lock();
        if issues.contains(&name) { return false; }
        issues.push(name);
        true
    }

    pub fn report(&self) -> ClientKernelCompatibility {
        let mut result = candidate(self.vendor, Some(&self.version));
        if result.level == "blocked" { return result; }
        if result.level == "unknown" { result.level = "basic".into(); }
        for &issue in self.issues.lock().iter() {
            result.level = "partial".into();
            if issue == "clientRequest" {
                result.protocol_issue = Some(issue.into());
            } else if !result.disabled.iter().any(|v| v == issue) {
                result.disabled.push(issue.into());
            }
        }
        result
    }

    pub fn require(&self) -> Result<(), crate::acp::AcpError> {
        crate::manifest::require(self.vendor, &self.version)
    }

    pub fn allows(&self, name: &str) -> bool {
        let report = self.report();
        report.level != "blocked" && !report.disabled.iter().any(|v| v == name)
    }
}

/// 只承认仍在使用的同版连接。升级、断线或连接替换后，不把旧进程上的结论带到新进程。
#[derive(Clone, Default)]
pub(crate) struct Evidence {
    live: Vec<Weak<AcpConnection>>,
    rejected: Option<String>,
}

impl Evidence {
    pub fn connected(&mut self, conn: &Arc<AcpConnection>) {
        self.rejected = None;
        self.live.retain(|entry| entry.upgrade().is_some_and(|item| !item.isClosed()));
        self.live.push(Arc::downgrade(conn));
    }

    pub fn rejected(&mut self, version: &str) {
        self.rejected = Some(version.to_owned());
    }

    pub fn report(&self, vendor: AcpVendorId, version: Option<&str>, connected: bool) -> ClientKernelCompatibility {
        let mut result = candidate(vendor, version);
        if self.rejected.as_deref().is_some_and(|v| Some(v) == version)
            && !self.live.iter().filter_map(Weak::upgrade)
                .any(|conn| !conn.isClosed() && Some(conn.support.version.as_str()) == version)
        {
            result.level = "blocked".into();
            result.reason = Some("协议版本不兼容，请更换内核版本".into());
        }
        if !connected || result.level == "blocked" { return result; }
        for conn in self.live.iter().filter_map(Weak::upgrade) {
            if conn.isClosed() || Some(conn.support.version.as_str()) != version { continue; }
            if result.level == "unknown" { result.level = "basic".into(); }
            for &issue in conn.support.issues.lock().iter() {
                result.level = "partial".into();
                // 额度是供应商级入口。会话能力仅由绑定的连接裁剪，不能传播到其他工程或通道。
                if issue == "usage" && !result.disabled.iter().any(|name| name == issue) {
                    result.disabled.push(issue.into());
                } else if result.reason.is_none() {
                    result.reason = Some("部分已连接的会话缺少可选能力".into());
                }
            }
        }
        result
    }
}

pub fn candidate(vendor: AcpVendorId, version: Option<&str>) -> ClientKernelCompatibility {
    let (level, reason) = match (vendor, version) {
        (AcpVendorId::Dsh, Some(v)) if supportedDshVersions.contains(&v) => ("verified", None),
        (AcpVendorId::Dsh, Some(_)) => ("blocked", Some("请换用已验证的 DeepSeek Harness 版本".to_owned())),
        _ => ("unknown", None),
    };
    let mut report = ClientKernelCompatibility {
        level: level.into(), disabled: vec![], reason, minimum_client: None, protocol_issue: None,
    };
    if let Some(version) = version {
        crate::manifest::apply(vendor, version, &mut report);
    }
    report
}

pub(crate) fn restrict(mut features: VendorFeatures, report: &ClientKernelCompatibility) -> VendorFeatures {
    let enabled = |name: &str| report.level != "blocked" && !report.disabled.iter().any(|key| key == name);
    features.fork &= enabled("fork");
    features.steering &= enabled("steering");
    features.usage &= enabled("usage");
    features
}
