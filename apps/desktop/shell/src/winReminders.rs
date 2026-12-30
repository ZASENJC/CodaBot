//! 本机用户的到期提醒。任务只运行当前安装的固定提醒入口，单次执行并自动过期。
#![allow(non_snake_case)]
use coda_runtime::routes::LifeNotice;
use windows::{
    Win32::System::{
        Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        TaskScheduler::{ITaskService, TASK_CREATE, TASK_LOGON_INTERACTIVE_TOKEN, TaskScheduler},
        Variant::VARIANT,
    },
    core::BSTR,
};

pub fn plan(scope: String, notices: Vec<LifeNotice>) -> Result<Vec<String>, String> {
    let executable = std::env::current_exe().map_err(|_| "无法确定提醒入口")?;
    let path = executable
        .to_str()
        .ok_or("提醒入口路径无效")?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    // SAFETY: 整个 COM 会话在同一条阻塞线程完成，释放所有接口后再反初始化。
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = reconcile(&format!("CodaLife-{scope}-"), &path, &notices);
        CoUninitialize();
        result.map_err(|e| e.to_string())
    }
}

fn reconcile(
    prefix: &str,
    path: &str,
    notices: &[LifeNotice],
) -> windows::core::Result<Vec<String>> {
    let empty = VARIANT::default();
    let mut accepted = Vec::new();
    // SAFETY: 在调用方已初始化的 COM 单元内使用本机当前用户，参数均由本函数创建。
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        service.Connect(&empty, &empty, &empty, &empty)?;
        let folder = service.GetFolder(&BSTR::from("\\"))?;
        let registered = folder.GetTasks(0)?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        for index in 1..=registered.Count()? {
            let task = registered.get_Item(&VARIANT::from(index))?;
            let name = task.Name()?;
            let full = name.to_string();
            let Some((key, time)) = full.strip_prefix(prefix).and_then(|s| s.split_once('-'))
            else {
                continue;
            };
            let Ok(fire) = time.parse::<u128>() else {
                continue;
            };
            if !key.starts_with("CL")
                || key.len() != 16
                || !key.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                continue;
            }
            if notices
                .iter()
                .any(|n| n.key == key && n.fire as u128 == fire)
            {
                accepted.push(key.to_owned());
            } else if fire > now {
                folder.DeleteTask(&name, 0)?;
            }
        }
        for notice in notices {
            if accepted.contains(&notice.key) || notice.fire as u128 <= now {
                continue;
            }
            let Some((start, end)) = notice.window() else {
                continue;
            };
            let name = format!("{prefix}{}-{}", notice.key, notice.fire);
            let xml = format!(
                r#"<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
                <Triggers><TimeTrigger><StartBoundary>{start}</StartBoundary><EndBoundary>{end}</EndBoundary></TimeTrigger></Triggers>
                <Principals><Principal id="Owner"><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
                <Settings>
                    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
                    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
                    <StartWhenAvailable>true</StartWhenAvailable>
                    <DeleteExpiredTaskAfter>PT10M</DeleteExpiredTaskAfter>
                    <ExecutionTimeLimit>PT5M</ExecutionTimeLimit>
                </Settings>
                <Actions Context="Owner"><Exec><Command>{path}</Command><Arguments>--coda-life-reminder</Arguments></Exec></Actions>
            </Task>"#
            );
            if folder
                .RegisterTask(
                    &BSTR::from(name.as_str()),
                    &BSTR::from(xml.as_str()),
                    TASK_CREATE.0,
                    &empty,
                    &empty,
                    TASK_LOGON_INTERACTIVE_TOKEN,
                    &empty,
                )
                .is_ok()
            {
                accepted.push(notice.key.clone());
            }
        }
    }
    Ok(accepted)
}
