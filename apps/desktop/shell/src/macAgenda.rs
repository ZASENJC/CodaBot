//! 用户从本机生活页主动添加的系统副本。EventKit 对象始终留在同一条阻塞线程。
#![allow(non_snake_case)]
use block2::RcBlock;
use coda_contracts::LifeEntry;
use objc2::{AnyThread, runtime::Bool};
use objc2_event_kit::{
    EKCalendarItem, EKEntityType, EKEvent, EKEventStore, EKRecurrenceFrequency, EKRecurrenceRule,
    EKReminder, EKSpan,
};
use objc2_foundation::{
    NSArray, NSCalendar, NSCalendarIdentifierGregorian, NSCalendarUnit, NSDate, NSError, NSNumber,
    NSString,
};
use std::{panic::AssertUnwindSafe, sync::mpsc, time::Duration};

pub async fn add(item: LifeEntry) -> Result<(), String> {
    if !super::window::notify::inAppBundle() {
        return Err("请使用已安装的 Coda 添加系统日程".into());
    }
    tokio::task::spawn_blocking(move || {
        objc2::exception::catch(AssertUnwindSafe(|| write(item)))
            .map_err(|_| "系统日历服务不可用".to_owned())?
    })
    .await
    .map_err(|_| "系统操作已中断".to_owned())?
}

fn write(item: LifeEntry) -> Result<(), String> {
    let event = item.kind == "event";
    let (send, receive) = mpsc::sync_channel(1);
    let completion = RcBlock::new(move |ok: Bool, _: *mut NSError| {
        let _ = send.try_send(ok.as_bool());
    });
    // SAFETY: 仅传递自有的堆上 block，store 与 block 保留至回调完成，旧系统只使用旧版选择器。
    let store = unsafe {
        let store = EKEventStore::new();
        let handler = RcBlock::as_ptr(&completion);
        if objc2::available!(macos = 14.0) {
            if event {
                store.requestWriteOnlyAccessToEventsWithCompletion(handler);
            } else {
                store.requestFullAccessToRemindersWithCompletion(handler);
            }
        } else {
            let entity = if event {
                EKEntityType::Event
            } else {
                EKEntityType::Reminder
            };
            #[allow(deprecated)]
            store.requestAccessToEntityType_completion(entity, handler);
        }
        store
    };
    if !receive
        .recv_timeout(Duration::from_secs(60))
        .map_err(|_| "等待系统授权超时")?
    {
        return Err("请在系统设置中允许访问日历或提醒事项".into());
    }
    let date = |at: i64| NSDate::dateWithTimeIntervalSince1970(at as f64 / 1000.);
    // SAFETY: 日期、周期和非空标题来自已校验的本机记录，日历与条目由同一 store 创建。
    unsafe {
        if event {
            let calendar = store.defaultCalendarForNewEvents().ok_or("没有可写日历")?;
            let entry = EKEvent::eventWithEventStore(&store);
            entry.setCalendar(Some(&calendar));
            entry.setStartDate(Some(&date(item.at)));
            entry.setEndDate(Some(&date(item.until.ok_or("缺少结束时间")?)));
            prepare(&entry, &item)?;
            store
                .saveEvent_span_error(&entry, EKSpan::ThisEvent)
                .map_err(|_| "保存系统日程失败")?;
        } else {
            let calendar = store
                .defaultCalendarForNewReminders()
                .ok_or("没有可写清单")?;
            let entry = EKReminder::reminderWithEventStore(&store);
            entry.setCalendar(Some(&calendar));
            let units = NSCalendarUnit::Calendar
                | NSCalendarUnit::TimeZone
                | NSCalendarUnit::Year
                | NSCalendarUnit::Month
                | NSCalendarUnit::Day
                | NSCalendarUnit::Hour
                | NSCalendarUnit::Minute;
            let gregorian = NSCalendar::calendarWithIdentifier(NSCalendarIdentifierGregorian)
                .ok_or("无法创建公历")?;
            let parts = gregorian.components_fromDate(units, &date(item.at));
            entry.setDueDateComponents(Some(&parts));
            prepare(&entry, &item)?;
            store
                .saveReminder_commit_error(&entry, true)
                .map_err(|_| "保存系统提醒失败")?;
        }
    }
    Ok(())
}

fn prepare(entry: &EKCalendarItem, item: &LifeEntry) -> Result<(), String> {
    let frequency = match item.cycle.as_deref() {
        Some("daily") => Some(EKRecurrenceFrequency::Daily),
        Some("weekly") => Some(EKRecurrenceFrequency::Weekly),
        Some("monthly") => Some(EKRecurrenceFrequency::Monthly),
        Some("yearly") => Some(EKRecurrenceFrequency::Yearly),
        _ => None,
    };
    // SAFETY: EventKit 复制标题与备注，重复规则以正数间隔创建。
    unsafe {
        entry.setTitle(Some(&NSString::from_str(&item.title)));
        if let Some(body) = &item.body {
            entry.setNotes(Some(&NSString::from_str(body)));
        }
        if let Some(frequency) = frequency {
            let rule = if matches!(item.cycle.as_deref(), Some("monthly" | "yearly")) {
                let gregorian = NSCalendar::calendarWithIdentifier(NSCalendarIdentifierGregorian)
                    .ok_or("无法创建公历")?;
                let anchor = NSDate::dateWithTimeIntervalSince1970(
                    item.anchor.unwrap_or(item.at) as f64 / 1000.,
                );
                let day = gregorian
                    .components_fromDate(NSCalendarUnit::Day, &anchor)
                    .day();
                let days = NSArray::from_retained_slice(&[
                    NSNumber::numberWithInteger(day),
                    NSNumber::numberWithInteger(-1),
                ]);
                let first = NSArray::from_retained_slice(&[NSNumber::numberWithInteger(1)]);
                let interval = if item.cycle.as_deref() == Some("yearly") {
                    12
                } else {
                    1
                };
                EKRecurrenceRule::initRecurrenceWithFrequency_interval_daysOfTheWeek_daysOfTheMonth_monthsOfTheYear_weeksOfTheYear_daysOfTheYear_setPositions_end(
                    EKRecurrenceRule::alloc(), EKRecurrenceFrequency::Monthly, interval, None, Some(&days), None, None, None, Some(&first), None)
            } else {
                EKRecurrenceRule::initRecurrenceWithFrequency_interval_end(
                    EKRecurrenceRule::alloc(),
                    frequency,
                    1,
                    None,
                )
            };
            entry.addRecurrenceRule(&rule);
        }
    }
    Ok(())
}
