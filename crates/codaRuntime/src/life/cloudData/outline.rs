//! 直连冲突供本人比较的名称和要点。只在自己的两台设备上显示，内容取自冲突里保存的两侧副本。
use super::{configuration, ledger, *};
use coda_contracts::{LifeWallet, LifeWalletGroup};

fn category(db: &Connection, id: &str) -> Result<String> {
    if let Some(root) = category::root(id) {
        return Ok(root.name);
    }
    db.query_row("SELECT name FROM lifeCategories WHERE id=?", [id], |row| row.get(0))
        .optional()
        .map(|name| name.unwrap_or_else(|| "未知分类".into()))
        .map_err(error)
}

fn day(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map_or_else(String::new, |time| {
        time.with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M")
            .to_string()
    })
}

// 条件多时只列前几条，够本人分辨两份规则即可。
const shown: usize = 6;

fn conditions(label: &str, groups: &[LifeWalletGroup]) -> Option<String> {
    let list: Vec<_> = groups
        .iter()
        .flat_map(|group| &group.conditions)
        .filter_map(configuration::describe)
        .collect();
    if list.is_empty() {
        return None;
    }
    let more = if list.len() > shown {
        format!(" 等 {} 条", list.len())
    } else {
        String::new()
    };
    let text = list[..list.len().min(shown)].join("、");
    Some(format!("{label} {text}{more}"))
}

fn wallet(rule: &LifeWallet) -> String {
    let mut parts = vec![
        rule.name.clone(),
        if rule.enabled { "启用" } else { "停用" }.to_owned(),
        rule.start
            .map_or_else(|| "全部历史".into(), |start| format!("{} 起", day(start))),
    ];
    parts.extend(conditions("收录", &rule.include));
    parts.extend(conditions("排除", &rule.exclude));
    if let Some(at) = rule.updated_at {
        parts.push(format!("保存于 {}", day(at)));
    }
    parts.join(" · ")
}

/// 返回名称和要点。
pub(in crate::life) fn outline(db: &Connection, id: &str, bytes: &[u8]) -> Result<(String, String)> {
    let kind = Kind::fromId(id).ok_or_else(invalid)?;
    Ok(match kind {
        Kind::Wallet | Kind::History => {
            let rule: LifeWallet = decode(bytes)?;
            let label = if kind == Kind::Wallet { "" } else { "的历史规则" };
            (format!("子钱包「{}」{label}", rule.name), wallet(&rule))
        }
        Kind::Preference => {
            let saved: configuration::Preference = decode(bytes)?;
            let rule = saved.rule;
            let value = match (rule.value, saved.category, rule.category_id) {
                (Some(value), ..) => value,
                (None, Some(child), _) => child.name,
                (None, None, Some(id)) => category(db, &id)?,
                _ => return Err(invalid()),
            };
            (format!("偏好「{} · {}」", rule.subject, rule.scene), value)
        }
        Kind::Alias => {
            let list: configuration::Aliases = decode(bytes)?;
            (format!("「{}」的用途别名", list.category.name), list.names.join("、"))
        }
        Kind::Category => {
            let value: configuration::Category = decode(bytes)?;
            let state = if value.hidden { "已隐藏" } else { "显示中" };
            let parent = category(db, &value.parentId)?;
            (format!("分类「{}」", value.name), format!("{parent} · {state}"))
        }
        Kind::Account => {
            let value: configuration::Account = decode(bytes)?;
            (format!("账户「{}」", value.name), "保留这个账户名称".into())
        }
        Kind::Choice => {
            let link: ledger::Choice = decode(bytes)?;
            let bill = database::get(db, &link.entryId)?
                .map_or_else(|| "尚未收到的账单".into(), |row| row.title);
            let name: Option<String> = db
                .query_row(
                    "SELECT json_extract(definition,'$.name') FROM lifeWallets WHERE id=?",
                    [&link.walletId],
                    |row| row.get(0),
                )
                .optional()
                .map_err(error)?;
            let action = if link.choice == "include" { "加入" } else { "移出" };
            let name = name.unwrap_or_else(|| "未知子钱包".into());
            (format!("账单「{bill}」的归属"), format!("{action}「{name}」"))
        }
        Kind::Entry | Kind::Reference | Kind::File => return Err(invalid()),
    })
}
