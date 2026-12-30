//! 仅为当前桌面会话安排一次性的 systemd 用户计时器。通知正文固定，个人内容不进入进程参数。
#![allow(non_snake_case)]
use coda_runtime::routes::LifeNotice;
use std::{
    collections::BTreeSet,
    path::Path,
    process::{Command, Stdio},
};

fn command(binary: &str) -> Command {
    let mut child = Command::new(binary);
    child
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .env("LC_ALL", "C");
    child
}

pub fn plan(id: String, notices: Vec<LifeNotice>) -> Result<Vec<String>, String> {
    let unavailable = "当前桌面环境没有可用的用户计时器和通知服务";
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        || !Path::new("/usr/bin/notify-send").is_file()
    {
        return Err(unavailable.into());
    }
    let prefix = format!("coda-life-{id}-");
    let listed = command("/usr/bin/systemctl")
        .args([
            "--user",
            "list-units",
            "--no-legend",
            "--no-pager",
            "--plain",
            "--state=active",
        ])
        .arg(format!("{prefix}*.timer"))
        .output()
        .map_err(|_| unavailable)?;
    if !listed.status.success() {
        return Err(unavailable.into());
    }
    let mut accepted = BTreeSet::new();
    for line in String::from_utf8_lossy(&listed.stdout).lines() {
        let Some(unit) = line.split_whitespace().next() else {
            continue;
        };
        let Some((key, deadline)) = unit
            .strip_prefix(&prefix)
            .and_then(|tail| tail.strip_suffix(".timer"))
            .and_then(|tail| tail.split_once('-'))
        else {
            continue;
        };
        if !key.starts_with("CL")
            || key.len() != 16
            || !key.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            continue;
        }
        let Ok(fire) = deadline.parse::<u128>() else {
            continue;
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        if fire <= now {
            // 正处于 systemd 向上取整与实际唤醒之间，由原计时器完成本次投递。
            accepted.insert(key.to_owned());
            continue;
        }
        if notices
            .iter()
            .any(|n| n.key == key && n.fire as u128 == fire)
        {
            accepted.insert(key.to_owned());
        } else if !command("/usr/bin/systemctl")
            .args(["--user", "stop", unit])
            .status()
            .is_ok_and(|status| status.success())
        {
            return Err(unavailable.into());
        }
    }
    for notice in notices {
        if accepted.contains(&notice.key) {
            continue;
        }
        let when = (notice.fire + 999) / 1000;
        let ok = command("/usr/bin/systemd-run")
            .args([
                "--user",
                "--quiet",
                "--collect",
                "--timer-property=AccuracySec=1s",
            ])
            .arg(format!("--unit={prefix}{}-{}", notice.key, notice.fire))
            .arg(format!("--on-calendar=@{when}"))
            .args([
                "/usr/bin/notify-send",
                "--app-name=Coda Bot",
                "Coda 生活",
                "有一项提醒已到期",
            ])
            .status()
            .is_ok_and(|status| status.success());
        if ok {
            accepted.insert(notice.key);
        }
    }
    Ok(accepted.into_iter().collect())
}
