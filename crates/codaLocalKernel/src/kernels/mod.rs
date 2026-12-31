//! 本机内核管理的纯本地部分：安装来源判断、npm 定位、Coda 自装目录布局与 `dsh` 插件清单（`plugins`）。
//! 下载、任务与路由在 `coda-runtime` 的 `routes/harnessKernels`；设计见 `docs/harnessKernelManagerDesign.md`。
//!
//! 只读可执行文件路径与包清单，不读取任何内核的凭据与用户配置。

pub mod plugins;

use crate::acp::{AcpVendorId, agy::augmentedPathEnv, vendor::isExecutableFile};
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Coda 自装 `dsh` 用的 Node.js 版本（满足 `dsh` 的 `engines.node`）。升级时同步 [`nodeAsset`] 的摘要。
pub const managedNodeVersion: &str = "26.15.1";
/// `dsh plugin` 用的 pnpm 版本（KM0 在 `0.2.2-rc.5` 与 `0.3.0-rc.4` 上实测）。
pub const managedPnpmVersion: &str = "11.29.1";

/// 当前平台的 Node.js 官方包：文件名后缀与 SHA-256（取自官方 `SHASUMS256.txt`）。
pub fn nodeAsset() -> Option<(&'static str, &'static str)> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => ("darwin-arm64.tar.gz", "61736b6519adcc3142aba5a7cffe0763cd750f96b58a27ea4c95f109d9fe6515"),
        ("macos", "x86_64") => ("darwin-x64.tar.gz", "e03baed9ebdf74d98987bff133984d3546458ace517fe6669c6e995ff0c61a32"),
        ("linux", "x86_64") => ("linux-x64.tar.gz", "1866b4e5a0116e006cdffd40c32980429760613406df18fa5e8900efd0a662cd"),
        ("linux", "aarch64") => ("linux-arm64.tar.gz", "445cbe20f8dd106dabd470c81bcb0f7758684dac81dc2b68dffcb8af6de927b5"),
        ("windows", "x86_64") => ("win-x64.zip", "d2547f11d5f9b9d227c73ae32ce7c47ea9acfdf1fe77421268909c5e0c37de1e"),
        ("windows", "aarch64") => ("win-arm64.zip", "41319cc1ed09ff2ec785fcc23343867d03e9479c5ebed3546a7fa50fb220729a"),
        _ => return None,
    })
}

/// 各内核的 npm 包名；`agy` 没有 npm 包。
pub fn npmPackage(vendor: AcpVendorId) -> Option<&'static str> {
    match vendor {
        AcpVendorId::Codex => Some("@openai/codex"),
        AcpVendorId::Dsh => Some("@deepseek-ai/dsh"),
        AcpVendorId::Claude => Some("@anthropic-ai/claude-code"),
        AcpVendorId::Grok => Some("@xai-official/grok"),
        AcpVendorId::Agy | AcpVendorId::Generic => None,
    }
}

/// 安装来源，决定更新方式（`KM-U3`：按原来的安装方式更新）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum InstallSource {
    /// 官方安装器装的独立版本。
    Official,
    /// npm 全局安装，`prefix` 为它所在的全局目录。
    Npm { prefix: PathBuf },
    /// Homebrew；`cask` 区分 cask 与 formula。
    Brew { cask: bool, name: &'static str },
    #[serde(rename = "winget")]
    Winget,
    /// Coda 自装（只有 `dsh`）。
    Managed,
    /// 判断不出来，不代为更新。
    Unknown,
}

/// 按可执行文件的真实路径判断来源。
pub fn detectSource(vendor: AcpVendorId, binary: &Path, managedRoot: &Path) -> InstallSource {
    if vendor == AcpVendorId::Dsh && binary.starts_with(managedRoot.join("dsh")) {
        return InstallSource::Managed;
    }
    let real = dunce::canonicalize(binary).unwrap_or_else(|_| binary.to_path_buf());
    if let Some(prefix) = npmPackage(vendor).and_then(|package| npmPrefix(package, binary, &real)) {
        return InstallSource::Npm { prefix };
    }
    let parts: Vec<_> = real.components()
        .map(|part| part.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    for pair in parts.windows(2) {
        let cask = pair[0] == "caskroom";
        if cask || pair[0] == "cellar" {
            let name = match (vendor, pair[1].as_str()) {
                (AcpVendorId::Codex, "codex") => "codex",
                (AcpVendorId::Agy, "antigravity-cli") if cask => "antigravity-cli",
                (AcpVendorId::Claude, "claude-code") if cask => "claude-code",
                (AcpVendorId::Claude, "claude-code@latest") if cask => "claude-code@latest",
                _ => return InstallSource::Unknown,
            };
            return InstallSource::Brew { cask, name };
        }
    }
    let home = std::env::home_dir();
    if cfg!(windows) && vendor == AcpVendorId::Grok
        && std::env::var_os("LOCALAPPDATA").is_some_and(|base| {
            let root = PathBuf::from(base).join("Microsoft").join("WinGet");
            let package = root.join("Packages").join("xAI.GrokBuild_Microsoft.Winget.Source_8wekyb3d8bbwe");
            let link = root.join("Links").join("grok.exe");
            root.is_absolute() && real.starts_with(package)
                && dunce::canonicalize(link).is_ok_and(|target| target == real)
        })
    {
        return InstallSource::Winget;
    }
    let official = match vendor {
        AcpVendorId::Codex => {
            parts.windows(2).any(|pair| pair[0] == "packages" && pair[1] == "standalone")
                || binary.ends_with(Path::new("OpenAI").join("Codex").join("bin").join("codex.exe"))
        }
        // `agy update` 由程序自己处理，直接是原生程序就算官方安装。
        AcpVendorId::Agy => !real.extension().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat") || ext.eq_ignore_ascii_case("js")
        }),
        AcpVendorId::Claude => home.is_some_and(|dir| {
            real.starts_with(dir.join(".local").join("share").join("claude").join("versions"))
                || (cfg!(windows) && real == dir.join(".local").join("bin").join("claude.exe"))
        }),
        AcpVendorId::Grok => home.is_some_and(|dir| {
            let root = dir.join(".grok");
            real.starts_with(root.join("downloads"))
                || real == root.join("bin").join(format!("grok{}", std::env::consts::EXE_SUFFIX))
        }),
        AcpVendorId::Dsh | AcpVendorId::Generic => false,
    };
    if official { InstallSource::Official } else { InstallSource::Unknown }
}

/// npm 全局安装的前缀目录。只认 npm 的标准布局；bun、pnpm、yarn 等的全局目录布局不同，返回 `None`。
fn npmPrefix(package: &str, binary: &Path, real: &Path) -> Option<PathBuf> {
    // Windows：`<前缀>\codex.cmd` 旁边就是 `node_modules`。
    if cfg!(windows) {
        for vendor in [AcpVendorId::Grok, AcpVendorId::Claude] {
            if Some(package) == npmPackage(vendor) {
                let dir = real.ancestors().find(|dir| dir.file_name().is_some_and(|n| n.eq_ignore_ascii_case("node_modules")))?.parent()?;
                return npmEntry(vendor, dir).filter(|entry| entry == binary || entry == real).map(|_| dir.to_path_buf());
            }
        }
        let dir = binary.parent()?;
        return dir.join("node_modules").join(package).join("package.json").is_file().then(|| dir.to_path_buf());
    }
    // 类 Unix：`<前缀>/bin/codex` 链到 `<前缀>/lib/node_modules/<包>/…`。
    real.ancestors().find_map(|dir| {
        let root = dir.join("lib").join("node_modules");
        (real.starts_with(root.join(package)) && !dir.join("package.json").is_file()).then(|| dir.to_path_buf())
    })
}

/// 目录能否写入（npm 全局目录属于系统时不代为更新，也不提权）。
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".coda-write-{}", uuid::Uuid::new_v4().simple()));
    let ok = std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_ok();
    if ok {
        let _ = std::fs::remove_file(&probe);
    }
    ok
}

/// 一套可用的 npm：以 `node <npm-cli.js>` 启动，不经垫片脚本。
#[derive(Clone, Debug)]
pub struct Npm {
    pub node: PathBuf,
    pub cli: PathBuf,
}

impl Npm {
    /// Coda 自装的 Node.js 自带的 npm。
    pub fn managed(nodeRoot: &Path) -> Option<Self> {
        let (node, cli) = if cfg!(windows) {
            (nodeRoot.join("node.exe"), nodeRoot.join("node_modules/npm/bin/npm-cli.js"))
        } else {
            (nodeRoot.join("bin/node"), nodeRoot.join("lib/node_modules/npm/bin/npm-cli.js"))
        };
        (isExecutableFile(&node) && cli.is_file()).then_some(Self { node, cli })
    }

    /// 用户自己的 npm：先看 `near`（包所在前缀的可执行目录），再看搜索目录。
    pub fn system(near: &[PathBuf]) -> Option<Self> {
        let path = augmentedPathEnv();
        near.iter().cloned().chain(std::env::split_paths(&path)).find_map(|dir| {
            if cfg!(windows) {
                let cli = dir.join("node_modules/npm/bin/npm-cli.js");
                let node = dir.join("node.exe");
                return (node.is_file() && cli.is_file()).then_some(Self { node, cli });
            }
            let node = dir.join("node");
            #[cfg(target_os = "linux")]
            {
                if !isExecutableFile(&node) {
                    return None;
                }
                if let Ok(cli) = dunce::canonicalize(dir.join("npm"))
                    && cli.ends_with("npm-cli.js")
                    && cli.is_file()
                {
                    return Some(Self { node, cli });
                }
                let fallback = dir.parent()?.join("lib/node_modules/npm/bin/npm-cli.js");
                fallback.is_file().then_some(Self { node, cli: fallback })
            }
            #[cfg(not(target_os = "linux"))]
            {
                let cli = dunce::canonicalize(dir.join("npm")).ok()?;
                (isExecutableFile(&node) && cli.ends_with("npm-cli.js")).then_some(Self { node, cli })
            }
        })
    }
}

/// 只从当前副本所属的 Homebrew 前缀选取 brew。
pub fn brewProgram(binary: &Path) -> Option<PathBuf> {
    let real = dunce::canonicalize(binary).ok()?;
    let roots = ["/opt/homebrew", "/usr/local", "/home/linuxbrew/.linuxbrew"].map(PathBuf::from);
    roots.into_iter().chain(std::env::home_dir().map(|home| home.join(".linuxbrew")))
        .filter(|base| real.starts_with(base.join("Caskroom")) || real.starts_with(base.join("Cellar")))
        .map(|base| base.join("bin").join("brew"))
        .find(|path| isExecutableFile(path))
}

/// Windows 只认官方包的已知入口。不读入或运行批处理中的任何命令。
pub fn npmEntry(vendor: AcpVendorId, dir: &Path) -> Option<PathBuf> {
    if !cfg!(windows) || !dir.is_absolute() || !dir.join(format!("{}.cmd", vendor.asStr())).is_file() {
        return None;
    }
    let package = npmPackage(vendor)?;
    let root = dir.join("node_modules").join(package);
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("package.json")).ok()?).ok()?;
    if value["name"] != package { return None; }
    let entry = value["bin"].as_str().or_else(|| value["bin"][vendor.asStr()].as_str())?;
    let entry = entry.strip_prefix("./").unwrap_or(entry);
    let (subdir, name) = match (vendor, entry) {
        (AcpVendorId::Claude, "bin/claude.exe") => ("bin", "claude.exe"),
        (AcpVendorId::Claude, "cli.js") => ("", "cli.js"),
        (AcpVendorId::Grok, "bin/grok") if root.join("bin").join("grok-native.exe").is_file() => ("bin", "grok-native.exe"),
        (AcpVendorId::Grok, "bin/grok" | "bin/grok.js") => ("bin", entry.split_once('/')?.1),
        _ => return None,
    };
    let path = root.join(subdir).join(name);
    let expected = dunce::canonicalize(dir).ok()?.join("node_modules").join(package).join(subdir).join(name);
    (isExecutableFile(&path) && dunce::canonicalize(&path).ok()? == expected).then_some(path)
}

/// 旧版 npm 只有 JS 入口。使用参数数组启动 Node.js，避免把用户指定的任意文件当成脚本。
pub(crate) fn vendorCommand(vendor: AcpVendorId, binary: &Path) -> Result<(PathBuf, Vec<String>), crate::acp::AcpError> {
    if !cfg!(windows) || binary.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
        return Ok((binary.to_path_buf(), Vec::new()));
    }
    let invalid = || crate::acp::AcpError::bad("ACP_VENDOR_INVALID", "请指定官方 CLI 程序，或检查 npm 安装和 Node.js");
    let prefix = npmPrefix(npmPackage(vendor).ok_or_else(invalid)?, binary, binary).ok_or_else(invalid)?;
    let node = std::iter::once(prefix).chain(std::env::split_paths(&augmentedPathEnv()))
        .filter(|dir| dir.is_absolute()).map(|dir| dir.join("node.exe"))
        .find(|file| isExecutableFile(file)).ok_or_else(invalid)?;
    Ok((node, vec![binary.to_string_lossy().into_owned()]))
}

/// Coda 自装内核的目录：`<data>/harness/kernels`。
#[derive(Clone, Debug)]
pub struct ManagedRoot(pub PathBuf);

impl ManagedRoot {
    pub fn nodeDir(&self) -> PathBuf {
        self.0.join("node").join(managedNodeVersion)
    }

    pub fn pnpmDir(&self) -> PathBuf {
        self.0.join("pnpm").join(managedPnpmVersion)
    }

    pub fn dshRoot(&self) -> PathBuf {
        self.0.join("dsh")
    }

    pub fn dshDir(&self, version: &str) -> PathBuf {
        self.dshRoot().join(version)
    }

    pub fn dshBinary(&self, version: &str) -> PathBuf {
        dshBinaryIn(&self.dshDir(version))
    }

    /// 只列受管目录实际装好的版本，过期版本可删除，选择时另查有效支持表。
    pub fn dshVersions(&self) -> Vec<String> {
        let mut versions: Vec<_> = std::fs::read_dir(self.dshRoot()).into_iter().flatten().flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|v| coda_core::update::validVersion(v) && isExecutableFile(&self.dshBinary(v)))
            .collect();
        versions.sort_by(|a, b| coda_core::update::compareVersions(b, a).unwrap_or(std::cmp::Ordering::Equal));
        versions
    }

    /// 某个可执行文件对应的 Coda 自装版本号。
    pub fn versionOf(&self, binary: &Path) -> Option<String> {
        let rest = binary.strip_prefix(self.dshRoot()).ok()?;
        rest.components().next().map(|part| part.as_os_str().to_string_lossy().into_owned())
    }
}

/// npm 前缀目录里的 `dsh` 入口。
pub fn dshBinaryIn(prefix: &Path) -> PathBuf {
    if cfg!(windows) { prefix.join("dsh.cmd") } else { prefix.join("bin").join("dsh") }
}

/// 可执行目录（npm 前缀下放命令的位置）。
pub fn binDir(prefix: &Path) -> PathBuf {
    if cfg!(windows) { prefix.to_path_buf() } else { prefix.join("bin") }
}

/// 把 `dirs` 放在搜索目录之前，给安装子进程用。
pub fn pathWith(dirs: &[PathBuf]) -> String {
    let base = augmentedPathEnv();
    std::env::join_paths(dirs.iter().cloned().chain(std::env::split_paths(&base)))
        .unwrap_or(base)
        .to_string_lossy()
        .into_owned()
}

/// 解开 `.tar.gz`（条目越界由 `tar` 拒绝）。
pub fn extractTarGz(archive: &Path, target: &Path) -> std::io::Result<()> {
    let file = std::io::BufReader::new(std::fs::File::open(archive)?);
    tar::Archive::new(flate2::read::GzDecoder::new(file)).unpack(target)
}

/// 让 `dsh` 固定使用 Coda 自装的 Node.js：放在 `dsh` 入口旁边，启动时优先于系统里的 `node`。
pub fn linkNode(root: &ManagedRoot, dshPrefix: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let _ = root;
        let target = Path::new("../../../node").join(managedNodeVersion).join("bin").join("node");
        std::os::unix::fs::symlink(target, binDir(dshPrefix).join("node"))
    }
    #[cfg(not(unix))]
    {
        let (from, to) = (root.nodeDir().join("node.exe"), dshPrefix.join("node.exe"));
        std::fs::hard_link(&from, &to).or_else(|_| std::fs::copy(&from, &to).map(|_| ()))
    }
}
