use super::{AutoStartSpec, AutoStartState, startHiddenArg, validateExePath, writeFileAtomic};
use std::{fs, io, path::PathBuf};

fn plistPath(safeId: &str) -> Result<PathBuf, String> {
    let home =
        crate::layout::user_home_dir().map_err(|err| format!("无法获取用户主目录：{err}"))?;
    Ok(home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{safeId}.plist")))
}

fn xmlEscape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn buildPlist(safeId: &str, exe: &str, startHidden: bool) -> String {
    let escapedId = xmlEscape(safeId);
    let escapedExe = xmlEscape(exe);
    let hiddenArgEntry = if startHidden {
        format!("\n        <string>{}</string>", xmlEscape(startHiddenArg))
    } else {
        String::new()
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{escapedId}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{escapedExe}</string>{hiddenArgEntry}
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
    <key>LimitLoadToSessionType</key>
    <string>Aqua</string>
</dict>
</plist>
"#
    )
}

// 只接管同一产品、同一可执行文件、内容与旧模板逐字一致的登录项。
fn previousItem(safeId: &str) -> Option<(PathBuf, bool)> {
    let id = match safeId {
        "app.codabot.macos" => "local.coda.desktop",
        "app.codabot.macos.work" => "local.coda.work",
        "app.codabot.macos.harness" => "local.coda.harness",
        "app.codabot.macos.science" => "local.coda.science",
        _ => return None,
    };
    let path = plistPath(id).ok()?;
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 16384 { return None; }
    let content = fs::read_to_string(&path).ok()?;
    let exe = validateExePath(&std::env::current_exe().ok()?).ok()?;
    let hidden = [true, false].into_iter().find(|hidden| buildPlist(id, &exe, *hidden) == content)?;
    Some((path, hidden))
}

fn removePrevious(safeId: &str) -> Result<(), String> {
    if let Some((path, _)) = previousItem(safeId) {
        fs::remove_file(path).map_err(|err| format!("清理旧版开机自启配置失败：{err}"))?;
    }
    Ok(())
}

pub(super) fn status(_spec: &AutoStartSpec, safeId: &str) -> Result<AutoStartState, String> {
    let path = plistPath(safeId)?;
    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if let Some((_, startHidden)) = previousItem(safeId) {
                return Ok(AutoStartState { supported: true, enabled: true, startHidden });
            }
            return Ok(AutoStartState {
                supported: true,
                enabled: false,
                startHidden: false,
            });
        }
        Err(err) => return Err(format!("检查开机自启配置失败：{err}")),
    };
    if !meta.is_file() {
        return Ok(AutoStartState {
            supported: true,
            enabled: false,
            startHidden: false,
        });
    }
    let content =
        fs::read_to_string(&path).map_err(|err| format!("读取开机自启配置失败：{err}"))?;
    let hiddenTag = format!("<string>{startHiddenArg}</string>");
    let startHidden = content.contains(&hiddenTag);
    Ok(AutoStartState {
        supported: true,
        enabled: true,
        startHidden,
    })
}

pub(super) fn apply(
    _spec: &AutoStartSpec,
    safeId: &str,
    enabled: bool,
    startHidden: bool,
) -> Result<AutoStartState, String> {
    let path = plistPath(safeId)?;
    if enabled {
        let exePath =
            std::env::current_exe().map_err(|err| format!("无法获取当前可执行文件路径：{err}"))?;
        let exe = validateExePath(&exePath)?;
        let content = buildPlist(safeId, &exe, startHidden);
        let existed = path.try_exists().map_err(|err| format!("检查开机自启配置失败：{err}"))?;
        writeFileAtomic(&path, &content)?;
        if let Err(error) = removePrevious(safeId) {
            // 保留用户原有登录项，只撤回本次新建且内容未被改动的副本。
            if !existed && fs::read_to_string(&path).is_ok_and(|saved| saved == content) {
                fs::remove_file(&path).map_err(|err| format!("{error}，撤回新版登录项失败：{err}"))?;
            }
            return Err(error);
        }
        return Ok(AutoStartState {
            supported: true,
            enabled: true,
            startHidden,
        });
    }
    removePrevious(safeId)?;
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("删除开机自启配置失败：{err}")),
    }
    Ok(AutoStartState {
        supported: true,
        enabled: false,
        startHidden,
    })
}
