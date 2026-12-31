//! 版本查询与软件安装分离。只使用宿主识别的渠道和固定地址，不执行更新命令。
use crate::routes::verifiedDownload::{downloadClient, fetchFile};
use coda_local_kernel::{
    acp::{AcpVendorId, process::runQuickCommand},
    kernels::{InstallSource, npmPackage},
};
use parking_lot::Mutex;
use semver::Version;
use serde_json::Value;
use std::{collections::HashMap, path::PathBuf, time::{Duration, Instant}};
use tokio_util::sync::CancellationToken;

const ttl: Duration = Duration::from_secs(6 * 60 * 60);
const timeout: Duration = Duration::from_secs(12);

#[derive(Clone, Default)]
pub(super) struct Release {
    pub upstream: Option<String>,
    pub channel: Option<String>,
    pub failed: bool,
}

#[derive(Default)]
struct Seen {
    version: String,
    previous: Option<String>,
}

#[derive(Default)]
pub(super) struct Catalog {
    cache: Mutex<HashMap<(AcpVendorId, String), (Instant, Release)>>,
    seen: Mutex<HashMap<AcpVendorId, Seen>>,
}

impl Catalog {
    pub fn observe(&self, vendor: AcpVendorId, version: Option<&str>) -> Option<String> {
        let version = version?;
        let mut seen = self.seen.lock();
        let last = seen.entry(vendor).or_default();
        if last.version != version {
            let old = std::mem::replace(&mut last.version, version.to_owned());
            last.previous = (!old.is_empty()).then_some(old);
        }
        last.previous.clone()
    }

    pub async fn lookup(&self, vendor: AcpVendorId, source: Option<&InstallSource>, check: Option<&str>) -> Release {
        let channel = match source {
            Some(InstallSource::Brew { name, cask }) => format!("brew/{cask}/{name}"),
            Some(InstallSource::Winget) => "winget".to_owned(),
            Some(InstallSource::Npm { .. }) => "npm".to_owned(),
            _ => "native".to_owned(),
        };
        let key = (vendor, channel);
        let cached = self.cache.lock().get(&key).cloned();
        if check.is_none() || (check == Some("1") && cached.as_ref().is_some_and(|(at, item)| {
            at.elapsed() < if item.failed { Duration::from_secs(60) } else { ttl }
        })) {
            return cached.map(|(_, item)| item).unwrap_or_default();
        }
        let started = Instant::now();
        let (upstream, local) = tokio::join!(official(vendor), distribution(vendor, source));
        let upstream = upstream.ok();
        let channel = local.unwrap_or_else(|| upstream.clone());
        let failed = upstream.is_none() || channel.is_none();
        let release = Release { upstream, channel, failed };
        self.cache.lock().insert(key, (started, release.clone()));
        release
    }
}

pub(super) fn newer(latest: &str, current: &str) -> bool {
    matches!((Version::parse(latest), Version::parse(current)), (Ok(a), Ok(b))
        if a.cmp_precedence(&b).is_gt() && (a.pre.is_empty() || !b.pre.is_empty()))
}

pub(super) fn notes(vendor: AcpVendorId) -> &'static str {
    match vendor {
        AcpVendorId::Codex => "https://github.com/openai/codex/releases",
        AcpVendorId::Claude => "https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md",
        AcpVendorId::Grok => "https://github.com/xai-org/grok-build/tree/main/crates/codegen/xai-grok-shell/changelogs",
        AcpVendorId::Agy => "https://antigravity.google/changelog",
        AcpVendorId::Dsh => "https://www.npmjs.com/package/@deepseek-ai/dsh?activeTab=versions",
        AcpVendorId::Generic => "https://agentclientprotocol.com/get-started/registry",
    }
}

async fn official(vendor: AcpVendorId) -> Result<String, String> {
    let url = match vendor {
        AcpVendorId::Codex | AcpVendorId::Dsh => npmUrl(vendor),
        AcpVendorId::Claude => "https://downloads.claude.ai/claude-code-releases/latest".to_owned(),
        AcpVendorId::Grok => "https://x.ai/cli/stable".to_owned(),
        AcpVendorId::Agy => {
            let system = match std::env::consts::OS { "macos" => "darwin", other => other };
            let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };
            format!("https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{system}_{arch}.json")
        }
        AcpVendorId::Generic => return Err("请从 ACP 目录检查更新".into()),
    };
    query(&url).await
}

fn npmUrl(vendor: AcpVendorId) -> String {
    format!("https://registry.npmjs.org/{}/latest", npmPackage(vendor).unwrap_or_default())
}

/// 外层 None 表示与官方同源。已识别渠道查不到版本时不拿另一渠道的版本冒充。
async fn distribution(vendor: AcpVendorId, source: Option<&InstallSource>) -> Option<Option<String>> {
    let url = match source {
        Some(InstallSource::Brew { cask, name }) => {
            let kind = if *cask { "cask" } else { "formula" };
            format!("https://formulae.brew.sh/api/{kind}/{name}.json")
        }
        Some(InstallSource::Npm { .. }) if matches!(vendor, AcpVendorId::Grok | AcpVendorId::Claude) => npmUrl(vendor),
        Some(InstallSource::Winget) => return Some(tokio::task::spawn_blocking(wingetVersion).await.ok().flatten()),
        _ => return None,
    };
    Some(query(&url).await.ok())
}

pub(super) fn winget() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    let file = base.join("Microsoft").join("WindowsApps").join("winget.exe");
    (cfg!(windows) && file.is_absolute() && file.is_file()).then_some(file)
}

fn wingetVersion() -> Option<String> {
    let out = runQuickCommand(&winget()?, &[
        "show", "--id", "xAI.GrokBuild", "--exact", "--source", "winget", "--versions", "--disable-interactivity",
    ], timeout).ok()?;
    if !out.success { return None; }
    out.stdout.lines().filter_map(|line| Version::parse(line.trim()).ok())
        .filter(|v| v.pre.is_empty() && v.build.is_empty()).max().map(|v| v.to_string())
}

async fn query(url: &str) -> Result<String, String> {
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    let path = dir.path().join("latest");
    let client = downloadClient()?;
    tokio::time::timeout(timeout,
        fetchFile(&client, url, "版本信息", &path, 1024 * 1024, &CancellationToken::new(), |_, _| {}),
    ).await.map_err(|_| "查询超时".to_owned())??;
    let body = tokio::fs::read_to_string(path).await.map_err(|err| err.to_string())?;
    let value: Value = serde_json::from_str(&body).unwrap_or_default();
    let text = value["version"].as_str().or_else(|| value["versions"]["stable"].as_str())
        .or_else(|| value.as_str()).unwrap_or_else(|| body.trim());
    let text = if url.starts_with("https://formulae.brew.sh/") { text.split(',').next().unwrap_or("") } else { text };
    let version = text.strip_prefix('v').unwrap_or(text);
    if version.len() > 40 || !Version::parse(version).is_ok_and(|v| v.build.is_empty()) {
        return Err("版本信息无效".into());
    }
    Ok(version.to_owned())
}
