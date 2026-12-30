#![allow(non_snake_case)]
pub mod navigation;

mod autoStart;
mod child;
mod clipboard;
mod desktop;
#[cfg(any(target_os = "macos", windows))]
mod fileDrag;
mod handoff;
mod layout;
#[cfg(all(feature = "product-bot", target_os = "macos"))]
mod macAgenda;
#[cfg(all(feature = "product-bot", windows))]
mod winReminders;
#[cfg(all(feature = "product-bot", target_os = "linux"))]
mod linuxReminders;
mod native;
mod overlay;
mod page;
mod update;
mod window;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub startHidden: bool,
}

impl LaunchOptions {
    pub fn fromArgs<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let startHidden = args
            .into_iter()
            .any(|arg| arg.as_ref().to_str() == Some("--start-hidden"));
        Self { startHidden }
    }

    pub fn fromCurrentArgs() -> Self {
        Self::fromArgs(std::env::args_os().skip(1))
    }
}

pub fn runDesktop(options: LaunchOptions) {
    #[cfg(unix)]
    coda_core::supervisor::raiseFileLimit();
    coda_runtime::ensureCryptoProvider();
    desktop::run(options);
}
