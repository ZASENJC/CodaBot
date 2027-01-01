//! 可选远端助手包的下载（设计 §6.10；界面上叫「联调程序」）：主人同意在某台主机上使用后，每次开启联调前核对本机的助手包
//! 是不是当前应用版本的，不是就从与前端模块包相同的更新源下载签名声明与各架构的静态二进制，逐项核对签名、大小与 SHA-256 后放入助手包目录。
//! 应用升级后助手包随之更新。手头有能用的旧包时只等一小会儿，没下完就先用旧包、在后台接着下，下次开启换上。
//! 验签复用 `coda_core::update::verifyHarnessAgent`（与模块包同一信任根、独立的 `harnessAgent` 签名类型）；
//! 助手包目录由 `coda_harness::remote::helperStoreDir` 给出，本机读取端上传前还会再核对一遍。
use super::super::{update::workbenchSourceUrls, workbench::httpClient};
use coda_core::update::{VerifiedAgent, verifyHarnessAgent};
use coda_harness::remote::helperProtocol;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;
use uuid::Uuid;

const signatureMax: usize = 16 * 1024;
const fileTimeout: Duration = Duration::from_secs(5 * 60);
/// 开启联调时最多等下载多久：没有能用的包时 / 手头有旧包时。到时下载仍在后台继续。
const ensureTimeout: Duration = Duration::from_secs(90);
const updateTimeout: Duration = Duration::from_secs(15);
const arches: [&str; 2] = ["linuxX64", "linuxArm64"];
static fetching: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn get(url: Url, limit: usize, sameOrigin: bool) -> Result<Vec<u8>, String> {
    let client = httpClient(sameOrigin).map_err(|_| "初始化下载客户端失败".to_owned())?;
    let response = client
        .get(url)
        .timeout(fileTimeout)
        .send()
        .await
        .map_err(|_| "下载联调程序失败，请检查网络后重试".to_owned())?;
    if !response.status().is_success() {
        return Err(format!(
            "下载联调程序失败：HTTP {}",
            response.status().as_u16()
        ));
    }
    let mut out = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|_| "下载联调程序连接中断".to_owned())?;
        if out.len().saturating_add(bytes.len()) > limit {
            return Err("联调程序文件大小超出签名声明".to_owned());
        }
        out.extend_from_slice(&bytes);
    }
    Ok(out)
}

/// 目录里签名有效、协议相同的助手包是哪个版本。
fn installed(store: &Path) -> Option<String> {
    let signature = fs::read(store.join("harnessAgent.sig.json")).ok()?;
    let verified = verifyHarnessAgent(&signature, helperProtocol).ok()?;
    Some(verified.version().to_owned())
}

async fn download(
    base: &str,
    version: &str,
) -> Result<(Vec<u8>, VerifiedAgent, Vec<(&'static str, Vec<u8>)>), String> {
    let base = Url::parse(&format!("{}/", base.trim_end_matches('/')))
        .map_err(|_| "更新源地址无效".to_owned())?;
    let sigUrl = base
        .join(&format!("harnessAgent-{version}.sig.json"))
        .map_err(|_| "联调程序签名地址无效".to_owned())?;
    let signature = get(sigUrl, signatureMax, true).await?;
    let verified = verifyHarnessAgent(&signature, helperProtocol)
        .map_err(|e| format!("联调程序签名校验失败：{e}"))?;
    if verified.version() != version {
        return Err("联调程序签名版本与应用版本不一致".to_owned());
    }
    let mut files = Vec::new();
    for arch in arches {
        let Some((size, sha)) = verified.file(arch) else {
            continue;
        };
        let url = base
            .join(&format!("harnessAgent-{version}-{arch}"))
            .map_err(|_| "联调程序文件地址无效".to_owned())?;
        let bytes = get(url, size as usize, false).await?;
        if bytes.len() as u64 != size || hex(&Sha256::digest(&bytes)) != sha {
            return Err("联调程序文件与签名不一致".to_owned());
        }
        files.push((arch, bytes));
    }
    Ok((signature, verified, files))
}

fn writeFile(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = path.with_file_name(format!(".tmp-{}", Uuid::new_v4().simple()));
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path).inspect_err(|_| {
        let _ = fs::remove_file(&temp);
    })
}

/// 二进制先于签名声明落盘：签名在场即表示本组文件完整。
fn install(
    store: &Path,
    signature: &[u8],
    files: &[(&'static str, Vec<u8>)],
) -> std::io::Result<()> {
    fs::create_dir_all(store)?;
    for (arch, bytes) in files {
        writeFile(&store.join(format!("harnessAgent-{arch}")), bytes)?;
    }
    writeFile(&store.join("harnessAgent.sig.json"), signature)
}

async fn fetchAll(store: PathBuf, version: String, urls: Vec<String>) -> Result<(), String> {
    let _turn = fetching.lock().await;
    if installed(&store).as_deref() == Some(version.as_str()) {
        return Ok(());
    }
    let mut errors = Vec::new();
    for url in urls {
        match download(&url, &version).await {
            Ok((signature, _, files)) => {
                let store = store.clone();
                return tokio::task::spawn_blocking(move || install(&store, &signature, &files))
                    .await
                    .map_err(|_| "写入联调程序包失败".to_owned())?
                    .map_err(|_| "写入联调程序包失败".to_owned());
            }
            Err(e) => errors.push(e),
        }
    }
    Err(errors.join("；"))
}

/// 开启联调前调用（同一时刻只下载一份）：本机的助手包不是当前应用版本时先换成当前的。
/// 返回没能更新的原因；手头还有能用的旧包时调用方照常开启。
/// 下载放在独立任务里：这里等不及、或请求中断，它都会下完。
pub(super) async fn ensure(control: &super::Control, harnessDir: &Path) -> Result<(), String> {
    let local = control.shell.updateInfo();
    let store = coda_harness::remote::helperStoreDir(harnessDir);
    let current = installed(&store);
    if local.version.is_empty() || current.as_deref() == Some(local.version.as_str()) {
        return Ok(());
    }
    let urls = workbenchSourceUrls(&control.data, &local);
    let wait = if current.is_some() {
        updateTimeout
    } else {
        ensureTimeout
    };
    let job = tokio::spawn(fetchAll(store, local.version, urls));
    match tokio::time::timeout(wait, job).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("下载联调程序的任务异常".to_owned()),
        Err(_) => Err("联调程序还没下载完，仍在后台继续，请稍后重试".to_owned()),
    }
}
