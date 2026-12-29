//! 运行平台由编译目标确定。设备名只用于展示，工具装配不能由调用方开启。
use std::{io, path::Path};

pub(super) const builtinTools: bool = cfg!(target_os = "ios");
pub(super) const deviceName: &str = if cfg!(target_os = "ios") {
    "Coda Bot iOS"
} else {
    "Coda Bot"
};
pub(super) const companionName: &str = if cfg!(target_os = "ios") {
    "Coda iOS"
} else {
    "Coda"
};

pub(super) fn restoreHistory(_botHome: &Path) -> io::Result<()> {
    #[cfg(target_os = "ios")]
    crate::history::ios::restore(_botHome)?;
    Ok(())
}
