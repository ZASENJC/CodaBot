//! 本机启动时同步读已签名的小清单，后台刷新与安装程序的网络请求相互独立。
use super::super::{Control, files::fsPath, update::workbenchSourceUrls};
use coda_local_kernel::manifest::{Verified, revision};
use std::{fs, path::{Path, PathBuf}, time::Duration};
use url::Url;

const fileName: &str = "kernelCompatibility.sig.json";

fn cache(data: &Path) -> PathBuf {
    super::jobs::managedRoot(data).0.join(fileName)
}

fn read(path: &Path, client: &str) -> Option<Verified> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 { return None; }
    Verified::read(&fs::read(path).ok()?, client)
}

pub(in crate::routes) fn restore(data: &Path, client: &str) {
    let path = cache(data);
    if let Ok(_guard) = fsPath::readLock(&path)
        && let Some(policy) = read(&path, client) {
        policy.activate();
    }
}

fn accept(path: &Path, bytes: &[u8], client: &str) -> bool {
    let Some(next) = Verified::read(bytes, client).filter(Verified::valid) else { return false };
    let Ok(_guard) = fsPath::writeLock(&[path]) else { return false };
    if let Some(existing) = read(path, client) {
        existing.activate();
    }
    if next.revision() <= revision() { return next.revision() == revision(); }
    if crate::privateFile::writeAtomicFile(path, bytes).is_err() { return false; }
    next.activate();
    true
}

#[cfg(not(any(feature = "work", feature = "harness", feature = "science")))]
pub(super) async fn refresh(_: &Control) -> bool { false }

#[cfg(any(feature = "work", feature = "harness", feature = "science"))]
pub(super) async fn refresh(control: &Control) -> bool {
    let info = control.shell.updateInfo();
    let path = cache(&control.data);
    for source in workbenchSourceUrls(&control.data, &info) {
        let Ok(base) = Url::parse(&format!("{}/", source.trim_end_matches('/'))) else { continue };
        let Ok(url) = base.join(fileName) else { continue };
        let fetch = super::super::workbench::fetchSignature(url);
        if let Ok(Ok(bytes)) = tokio::time::timeout(Duration::from_secs(10), fetch).await
            && accept(&path, &bytes, &info.version) {
            return true;
        }
    }
    false
}
