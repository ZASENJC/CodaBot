//! 经官方签名的精确版本规则。进程内所有会话（含 Bot）共用同一客户端版本和信任根。
use crate::acp::{AcpError, AcpVendorId, dsh::supportedDshVersions};
use coda_contracts::{ClientKernelCompatibility, KernelManifest, KernelRule};
use coda_core::update::{compareVersions, validVersion, verifyKernelCompatibility};
use parking_lot::RwLock;
use std::{collections::HashSet, sync::Arc, time::{SystemTime, UNIX_EPOCH}};

static active: RwLock<Option<Arc<Verified>>> = RwLock::new(None);

pub struct Verified {
    manifest: KernelManifest,
    client: String,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

impl Verified {
    // 读缓存时也核对签名。过期的有效签名仍可给出修订号下限，不能继续用于额外放行。
    pub fn read(bytes: &[u8], client: &str) -> Option<Self> {
        let manifest: KernelManifest = serde_json::from_value(verifyKernelCompatibility(bytes).ok()?).ok()?;
        if manifest.revision < 1 || manifest.issued < 1 || manifest.expires <= manifest.issued
            || manifest.expires - manifest.issued > 31 * 86400 || manifest.entries.len() > 96 {
            return None;
        }
        let mut seen = HashSet::new();
        let mut recommended = HashSet::new();
        for item in &manifest.entries {
            let vendor = AcpVendorId::parseHarness(&item.vendor)?;
            if !validVersion(&item.version) || item.version.len() > 40
                || !seen.insert((vendor, &item.version))
                || !matches!(item.level.as_str(), "verified" | "blocked" | "partial")
                || item.minimum_client.as_deref().is_some_and(|s| !validVersion(s))
                || item.reason.as_ref().is_some_and(|s| s.trim().is_empty() || s.len() > 512 || s.chars().any(char::is_control))
                || item.disabled.len() > 3
                || item.disabled.iter().any(|f| !matches!(f.as_str(), "fork" | "steering" | "usage"))
                || (!item.disabled.is_empty() && item.level != "partial")
                || (item.level != "verified" && item.reason.is_none())
                || (item.recommended && (item.level != "verified" || !recommended.insert(vendor)))
                || (vendor == AcpVendorId::Dsh && item.version.contains('-') && !item.version.contains("-rc."))
            {
                return None;
            }
        }
        Some(Self { manifest, client: client.to_owned() })
    }

    pub fn valid(&self) -> bool {
        (self.manifest.issued..self.manifest.expires).contains(&now())
    }

    pub fn revision(&self) -> i64 { self.manifest.revision }

    pub fn activate(self) {
        let mut current = active.write();
        if current.as_ref().is_none_or(|old| old.revision() < self.revision()) {
            *current = Some(Arc::new(self));
        }
    }

    fn applicable(&self, rule: &KernelRule) -> bool {
        rule.minimum_client.as_deref().is_none_or(|min| {
            compareVersions(&self.client, min).is_some_and(|order| !order.is_lt())
        })
    }

    fn find(&self, vendor: AcpVendorId, version: &str) -> Option<&KernelRule> {
        self.manifest.entries.iter().find(|r| r.vendor == vendor.asStr() && r.version == version)
    }
}

fn current() -> Option<Arc<Verified>> {
    active.read().as_ref().filter(|p| p.valid()).cloned()
}

pub fn revision() -> i64 {
    active.read().as_ref().map_or(0, |p| p.revision())
}

pub fn recommended(vendor: AcpVendorId) -> Option<String> {
    let policy = current()?;
    policy.manifest.entries.iter()
        .find(|rule| rule.vendor == vendor.asStr() && rule.recommended && policy.applicable(rule))
        .map(|rule| rule.version.clone())
}

pub(crate) fn apply(vendor: AcpVendorId, version: &str, report: &mut ClientKernelCompatibility) {
    let Some(policy) = current() else { return };
    let Some(rule) = policy.find(vendor, version) else { return };
    // dsh 未列入基线的版本只接受明确验证通过的条目。
    if report.level == "blocked" && rule.level == "partial" { return; }
    report.reason.clone_from(&rule.reason);
    if !policy.applicable(rule) {
        report.level = "blocked".into();
        report.minimum_client.clone_from(&rule.minimum_client);
        report.reason = Some("请先更新 Coda 再使用这个版本".into());
        return;
    }
    report.level.clone_from(&rule.level);
    report.disabled.clone_from(&rule.disabled);
}

pub fn require(vendor: AcpVendorId, version: &str) -> Result<(), AcpError> {
    let state = crate::compatibility::candidate(vendor, Some(version));
    if state.level != "blocked" { return Ok(()); }
    Err(AcpError::conflict("KERNEL_INCOMPATIBLE",
        state.reason.unwrap_or_else(|| "此版本暂不兼容，请在本机内核中选择其他版本".into())))
}

pub fn dshVersions() -> Vec<String> {
    let mut versions: Vec<_> = supportedDshVersions.iter().map(|s| (*s).to_owned()).collect();
    if let Some(policy) = current() {
        for rule in &policy.manifest.entries {
            if rule.vendor != "dsh" { continue; }
            let known = versions.contains(&rule.version);
            if rule.level == "blocked" || !policy.applicable(rule) {
                versions.retain(|v| *v != rule.version);
            } else if !known && rule.level == "verified" {
                versions.push(rule.version.clone());
            }
        }
        versions.sort_by(|a, b| compareVersions(b, a).unwrap_or(std::cmp::Ordering::Equal));
        if let Some(index) = versions.iter().position(|v|
            policy.find(AcpVendorId::Dsh, v).is_some_and(|rule| rule.recommended)) {
            versions[..=index].rotate_right(1);
        }
    }
    versions
}
