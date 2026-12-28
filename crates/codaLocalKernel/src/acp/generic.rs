//! 主人在电脑上确认登记的 stdio ACP 程序。每个登记项独占中枢和历史索引。
use super::{
    AcpError, AcpVendor, AcpVendorId, LaunchSpec, SessionFeatures, VendorFeatures, VendorProbe,
    api::{AcpSettings, AcpSettingsUpdateRequest},
    vendor::{BoxFuture, isExecutableFile},
};
use crate::{kernels::pathWith, scope::AccessLevel};
use std::path::PathBuf;

pub fn validSessionId(id: &str) -> bool {
    !matches!(id, "__proto__" | "constructor" | "prototype")
        && (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub struct GenericVendor {
    pub key: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub version: String,
    pub controlDir: PathBuf,
}

impl AcpVendor for GenericVendor {
    fn id(&self) -> AcpVendorId {
        AcpVendorId::Generic
    }

    fn key(&self) -> &str {
        &self.key
    }

    fn features(&self) -> VendorFeatures {
        VendorFeatures {
            replay: false,
            steering: false,
            modes: false,
            plan: true,
            elicit: true,
            fork: false,
            actions: &[],
            usage: false,
            auth: true,
            historyLog: false,
            sessions: SessionFeatures {
                autoStart: false,
                lower: false,
                readOnly: false,
                toolBytes: None,
            },
        }
    }

    fn modeLevel(&self, _: Option<&str>) -> Option<AccessLevel> {
        None
    }

    fn probe(&self, _: &AcpSettings) -> Result<VendorProbe, AcpError> {
        // 列表与轻量探测只查文件，第三方 CLI 可能把 --version 当成第一条输入。
        if !self.program.is_absolute() || !isExecutableFile(&self.program) {
            return Err(AcpError::notFound(
                "ACP_NOT_FOUND",
                "已登记的 ACP 程序不可用，请检查本机内核设置",
            ));
        }
        Ok(VendorProbe {
            binary: self.program.clone(),
            version: self.version.clone(),
            supported: true,
            verified: Vec::new(),
            supportsProcessPerSession: false,
        })
    }

    fn launch<'a>(
        &'a self,
        probe: &'a VendorProbe,
        _: &'a AcpSettings,
        cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LaunchSpec, AcpError>> {
        Box::pin(async move {
            let workDir = cwd.is_none().then(|| self.controlDir.clone());
            if let Some(dir) = &workDir {
                std::fs::create_dir_all(dir)
                    .map_err(|err| AcpError::unavailable("ACP_SPAWN_FAILED", err.to_string()))?;
            }
            let dirs = probe
                .binary
                .parent()
                .map(PathBuf::from)
                .into_iter()
                .collect::<Vec<_>>();
            Ok(LaunchSpec {
                cleanEnv: true,
                program: probe.binary.clone(),
                args: self.args.clone(),
                displayArgs: self.args.clone(),
                env: vec![("PATH".into(), pathWith(&dirs))],
                cleanup: Vec::new(),
                ticket: None,
                workDir,
            })
        })
    }

    fn applyVendorSettings(&self, _: &mut AcpSettings, _: &AcpSettingsUpdateRequest) {}

    fn configuredPath<'a>(&self, _: &'a AcpSettings) -> &'a str {
        ""
    }

    fn previewArgs(&self, _: &AcpSettings) -> Vec<String> {
        self.args.clone()
    }

    fn restartsOn(&self, _: &AcpSettings, _: &AcpSettings) -> bool {
        false
    }
}
