//! macOS 系统通知：WKWebView 不提供网页通知接口，任务完成、提问与授权提醒经 `UNUserNotificationCenter` 弹出。
//! 只在打包好的 `.app` 里可用：未打包的开发二进制没有 bundle，取通知中心会抛 Objective-C 异常。
use block2::RcBlock;
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::Retained,
    runtime::{Bool, NSObject, ProtocolObject},
};
use objc2_foundation::{NSError, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use std::{
    panic::AssertUnwindSafe,
    ptr::NonNull,
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tauri::AppHandle;
use tokio::sync::oneshot;

const unavailable: &str = "当前运行方式没有系统通知（需要打包好的 .app）";
/// 系统授权框可能一直没人点（收进通知中心后回调不来）：等这么久就按「尚未决定」返回，不让页面请求一直挂着。
const permissionWait: Duration = Duration::from_secs(20);
const receiptPrefix: &str = "receipt.";

struct DelegateIvars {
    app: AppHandle,
}

define_class!(
    // SAFETY: NSObject 没有子类化要求；NotifyDelegate 不实现 Drop。
    #[unsafe(super(NSObject))]
    #[ivars = DelegateIvars]
    struct NotifyDelegate;

    unsafe impl NSObjectProtocol for NotifyDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotifyDelegate {
        // 应用在前台时系统默认不弹横幅；「始终提醒」与试听需要照常显示并响铃（是否带声音由通知内容决定）。
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn willPresent(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            handler.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        // 点按通知：把主窗口带到前台（窗口关着或藏在托盘时也能回来）。
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn didReceive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let app = &self.ivars().app;
            super::activate(app);
            #[cfg(feature = "product-bot")]
            if let Some(raw) = response.notification().request().identifier().to_string().strip_prefix(receiptPrefix)
                && let Ok(target) = serde_json::from_str::<coda_contracts::LifeReceiptTarget>(raw)
            {
                super::openLifeReceipt(app, target);
            }
            #[cfg(not(feature = "product-bot"))]
            let _ = response;
            handler.call(());
        }
    }
);

static delegateInstalled: OnceLock<()> = OnceLock::new();

/// 启动时装好代理：上次留在通知中心的通知、或本次还没发过通知时点按，也能把主窗口带到前台。
pub fn install(app: &AppHandle) {
    let _ = center(app);
}

pub(crate) fn inAppBundle() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/"))
}

fn center(app: &AppHandle) -> Result<Retained<UNUserNotificationCenter>, String> {
    if !inAppBundle() {
        return Err(unavailable.to_owned());
    }
    let center = objc2::exception::catch(AssertUnwindSafe(
        UNUserNotificationCenter::currentNotificationCenter,
    ))
    .map_err(|_| unavailable.to_owned())?;
    delegateInstalled.get_or_init(|| {
        let delegate = NotifyDelegate::alloc().set_ivars(DelegateIvars { app: app.clone() });
        let delegate: Retained<NotifyDelegate> = unsafe { msg_send![super(delegate), init] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // 通知中心只弱引用代理：让它常驻到进程结束。
        std::mem::forget(delegate);
    });
    Ok(center)
}

/// 完成回调只会调用一次，但 block 是 `Fn`：用 `Mutex<Option<_>>` 取出发送端。
fn reply<T>(slot: &Mutex<Option<oneshot::Sender<T>>>, value: T) {
    if let Some(tx) = slot.lock().ok().and_then(|mut slot| slot.take()) {
        let _ = tx.send(value);
    }
}

fn authorizationStatus(center: &UNUserNotificationCenter) -> oneshot::Receiver<&'static str> {
    let (tx, rx) = oneshot::channel();
    let slot = Mutex::new(Some(tx));
    let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: 系统传入的设置对象在回调期间有效。
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        reply(
            &slot,
            match status {
                UNAuthorizationStatus::NotDetermined => "default",
                UNAuthorizationStatus::Denied => "denied",
                _ => "granted",
            },
        );
    });
    center.getNotificationSettingsWithCompletionHandler(&block);
    rx
}

fn requestAuthorization(center: &UNUserNotificationCenter) -> oneshot::Receiver<&'static str> {
    let (tx, rx) = oneshot::channel();
    let slot = Mutex::new(Some(tx));
    let block = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
        reply(
            &slot,
            if granted.as_bool() {
                "granted"
            } else {
                "denied"
            },
        );
    });
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &block,
    );
    rx
}

/// 系统通知授权：`"granted"`、`"denied"` 或尚未决定的 `"default"`；`request` 为真时尚未决定会弹系统授权框，
/// 最多等 `permissionWait`，没人作答按 `"default"` 返回。
pub async fn permission(app: &AppHandle, request: bool) -> Result<&'static str, String> {
    let rx = {
        let center = center(app)?;
        if request {
            requestAuthorization(&center)
        } else {
            authorizationStatus(&center)
        }
    };
    match tokio::time::timeout(permissionWait, rx).await {
        Ok(Ok(status)) => Ok(status),
        Ok(Err(_)) => Err("系统通知授权查询失败".to_owned()),
        Err(_) => Ok("default"),
    }
}

#[cfg(feature = "product-bot")]
pub async fn planLife(app: &AppHandle, scope: &str, notices: Vec<coda_runtime::routes::LifeNotice>) -> Result<Vec<String>, String> {
    use objc2_foundation::NSArray;
    use objc2_user_notifications::UNTimeIntervalNotificationTrigger;
    use std::{ptr::NonNull, time::SystemTime};

    let prefix = format!("life.{scope}.");
    let pending = {
        let owned = prefix.clone();
        let center = center(app)?;
        let (tx, rx) = oneshot::channel();
        let slot = Mutex::new(Some(tx));
        let block = RcBlock::new(move |list: NonNull<NSArray<UNNotificationRequest>>| {
            // SAFETY: 系统回调保证列表在本次调用内存活，只带出标识字符串。
            let list = unsafe { list.as_ref() };
            let keys: Vec<_> = (0..list.count()).map(|i| list.objectAtIndex(i).identifier().to_string())
                .filter_map(|id| id.strip_prefix(&owned).map(str::to_owned)).collect();
            reply(&slot, keys);
        });
        center.getPendingNotificationRequestsWithCompletionHandler(&block);
        rx
    };
    let keys = tokio::time::timeout(permissionWait, pending).await
        .map_err(|_| unavailable.to_owned())?.map_err(|_| unavailable.to_owned())?;
    {
        let obsolete: Vec<_> = keys.iter().filter(|id| !notices.iter().any(|n| &n.key == *id))
            .map(|id| NSString::from_str(&format!("{prefix}{id}"))).collect();
        if !obsolete.is_empty() {
            center(app)?.removePendingNotificationRequestsWithIdentifiers(&NSArray::from_retained_slice(&obsolete));
        }
    }
    if notices.is_empty() || permission(app, false).await? != "granted" { return Ok(Vec::new()); }
    let mut accepted = Vec::new();
    for notice in notices {
        if keys.contains(&notice.key) { accepted.push(notice.key); continue; }
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        let after = notice.fire as f64 / 1000. - now;
        if after < 1. { continue; }
        let rx = {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(&notice.title));
            content.setSound(Some(&UNNotificationSound::defaultSound()));
            let trigger = UNTimeIntervalNotificationTrigger::triggerWithTimeInterval_repeats(after, false);
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                &NSString::from_str(&format!("{prefix}{}", notice.key)), &content, Some(&trigger));
            let (tx, rx) = oneshot::channel();
            let slot = Mutex::new(Some(tx));
            let block = RcBlock::new(move |error: *mut NSError| reply(&slot, error.is_null()));
            center(app)?.addNotificationRequest_withCompletionHandler(&request, Some(&block));
            rx
        };
        if matches!(tokio::time::timeout(permissionWait, rx).await, Ok(Ok(true))) {
            accepted.push(notice.key);
        }
    }
    Ok(accepted)
}

/// 弹出一条系统通知，`silent` 为真时不带系统提示音。尚未决定授权时只弹出授权框、不等作答，这一条不发。
pub async fn show(
    app: &AppHandle,
    title: String,
    body: Option<String>,
    silent: bool,
    receipt: Option<coda_contracts::LifeReceiptTarget>,
) -> Result<(), String> {
    let status = {
        let center = center(app)?;
        authorizationStatus(&center)
    };
    match tokio::time::timeout(permissionWait, status).await {
        Ok(Ok("granted")) => {}
        Ok(Ok("default")) => {
            drop(requestAuthorization(&*center(app)?));
            return Err("系统通知尚未授权，已请求授权".to_owned());
        }
        _ => return Err("系统通知未获授权".to_owned()),
    }
    let rx = {
        let center = center(app)?;
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&title));
        if let Some(body) = body.as_deref() {
            content.setBody(&NSString::from_str(body));
        }
        if !silent {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        let key = match receipt {
            Some(target) => {
                let json = serde_json::to_string(&target).map_err(|_| "无效的账单通知")?;
                format!("{receiptPrefix}{json}")
            }
            None => uuid::Uuid::new_v4().to_string(),
        };
        let identifier = NSString::from_str(&key);
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &identifier,
            &content,
            None,
        );
        let (tx, rx) = oneshot::channel();
        let slot = Mutex::new(Some(tx));
        let block = RcBlock::new(move |error: *mut NSError| reply(&slot, error.is_null()));
        center.addNotificationRequest_withCompletionHandler(&request, Some(&block));
        rx
    };
    match tokio::time::timeout(permissionWait, rx).await {
        Ok(Ok(true)) => Ok(()),
        _ => Err("系统通知发送失败".to_owned()),
    }
}
