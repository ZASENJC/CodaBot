//! 配置和偏好只访问各自的定义表。规则的自动命中、账单关联和学习历史均不进入配置。
use super::*;
use coda_contracts::{LifePreference, LifeWallet};
use serde::Deserialize;

mod rules;

pub(super) use rules::{attached, conflict, describe, rememberVersion, suspend};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Account {
    pub name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Category {
    id: String,
    pub parentId: String,
    pub name: String,
    pub hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preference {
    pub rule: LifePreference,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
}

// 与 lifePreferenceKey 的固定项一致。分类和值只影响修订，本机 UUID 不参与跨端比较。
fn preferenceId(rule: &LifePreference) -> Result<String> {
    let key = serde_json::to_string(&(
        &rule.domain,
        &rule.subject,
        &rule.scene,
        rule.direction.as_deref().unwrap_or_default(),
    ))
    .map_err(|_| serviceError())?;
    Ok(Kind::Preference.id(&key))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Aliases {
    pub category: Category,
    pub names: Vec<String>,
}

fn child(db: &Connection, id: &str, minimal: bool) -> Result<Option<Category>> {
    db.query_row(
        "SELECT id,parentId,name,hidden,sort FROM lifeCategories c
         WHERE id=?1 AND (?2 OR NOT EXISTS (SELECT 1 FROM lifeCloudImplicit WHERE id=c.id))",
        params![id, minimal],
        |r| {
            Ok(Category {
                id: r.get(0)?,
                parentId: r.get(1)?,
                name: r.get(2)?,
                hidden: r.get(3)?,
                sort: if minimal { None } else { Some(r.get(4)?) },
            })
        },
    )
    .optional()
    .map_err(error)
}

fn preferenceRule(db: &Connection, id: &str) -> Result<Option<LifePreference>> {
    db.query_row(
        "SELECT domain,subject,scene,NULLIF(direction,''),categoryId,value
         FROM lifePreferences WHERE id=? AND tier='fixed'",
        [id],
        |r| {
            Ok(LifePreference {
                id: None,
                domain: r.get(0)?,
                subject: r.get(1)?,
                scene: r.get(2)?,
                direction: r.get(3)?,
                category_id: r.get(4)?,
                value: r.get(5)?,
                fixed: Some(true),
                count: None,
                last_used: None,
            })
        },
    )
    .optional()
    .map_err(error)
}

fn preference(db: &Connection, id: &str) -> Result<Option<Preference>> {
    let Some(rule) = preferenceRule(db, id)? else {
        return Ok(None);
    };
    let category = match &rule.category_id {
        Some(id) if uuid(id) => child(db, id, true)?,
        _ => None,
    };
    Ok(Some(Preference { rule, category }))
}

pub(super) fn objectId(db: &Connection, kind: Kind, key: &str) -> Result<String> {
    if kind == Kind::Preference {
        return preferenceId(&preferenceRule(db, key)?.ok_or_else(stale)?);
    }
    Ok(kind.id(key))
}

fn aliases(db: &Connection, id: &str) -> Result<Option<Aliases>> {
    let Some(category) = child(db, id, true)? else {
        return Ok(None);
    };
    let mut stmt = db
        .prepare_cached(
            "SELECT name FROM lifeCategoryNames WHERE categoryId=? AND name<>? ORDER BY name",
        )
        .map_err(error)?;
    let names = stmt
        .query_map(params![id, category::normalize(&category.name)], |r| {
            r.get(0)
        })
        .map_err(error)?
        .collect::<rusqlite::Result<Vec<String>>>()
        .map_err(error)?;
    Ok((!names.is_empty()).then_some(Aliases { category, names }))
}

pub(super) fn project(db: &Connection, kind: Kind, key: &str) -> Result<Option<Vec<u8>>> {
    match kind {
        Kind::Account => db
            .query_row("SELECT name FROM lifeAccounts WHERE name=?", [key], |r| {
                Ok(Account { name: r.get(0)? })
            })
            .optional()
            .map_err(error)?
            .as_ref()
            .map(encode)
            .transpose(),
        Kind::Category => child(db, key, false)?.as_ref().map(encode).transpose(),
        Kind::Alias => aliases(db, key)?.as_ref().map(encode).transpose(),
        Kind::Preference => preference(db, key)?.as_ref().map(encode).transpose(),
        Kind::Wallet | Kind::History => rules::project(db, kind, key),
        _ => Err(invalid()),
    }
}

pub(super) fn details(db: &Connection, kind: Kind, key: &str) -> Result<Vec<String>> {
    match kind {
        Kind::Account => Ok(vec![format!("账户：{key}")]),
        Kind::Preference => {
            let pref = preferenceRule(db, key)?.ok_or_else(stale)?;
            Ok(vec![format!("固定偏好：{} · {}", pref.subject, pref.scene)])
        }
        Kind::Wallet | Kind::History => rules::details(db, kind, key),
        _ => Ok(Vec::new()),
    }
}

fn checkCategory(value: &Category, minimal: bool) -> Result<()> {
    if !uuid(&value.id)
        || category::root(&value.parentId).is_none()
        || !text(&value.name, 100)
        || value.name != value.name.trim()
        || value.sort.is_some() == minimal
        || value
            .sort
            .is_some_and(|n| !(-9_007_199_254_740_991..=9_007_199_254_740_991).contains(&n))
    {
        return Err(invalid());
    }
    Ok(())
}

fn saveCategory(db: &Connection, value: &Category, minimal: bool) -> Result<()> {
    checkCategory(value, minimal)?;
    if let Some(old) = child(db, &value.id, true)? {
        if old.parentId != value.parentId {
            return Err(stale());
        }
        if minimal && old.name == value.name && old.hidden == value.hidden {
            return Ok(());
        }
        // 仅随偏好创建的最小定义可跟随同一来源更名。本人编辑或钱包配置到达后以正式定义为准。
        if minimal
            && (child(db, &value.id, false)?.is_some()
                || index::knownDeletion(db, &Kind::Category.id(&value.id))?)
        {
            return Err(stale());
        }
    }
    db.execute(
        "INSERT INTO lifeCategories(id,parentId,name,hidden,sort) VALUES(?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,hidden=excluded.hidden,sort=excluded.sort",
        params![value.id, value.parentId, value.name, value.hidden, value.sort.unwrap_or(0)],
    ).map_err(error)?;
    category::suggestions::bind(db, &value.parentId, &value.name, Some(&value.id))?;
    if minimal {
        db.execute("INSERT INTO lifeCloudImplicit VALUES(?)", [&value.id])
            .map_err(error)?;
    }
    Ok(())
}

fn savePreference(db: &Connection, item: &Item, value: Preference) -> Result<()> {
    let rule = value.rule;
    if rule.id.is_some()
        || preferenceId(&rule)? != item.id
        || rule.fixed != Some(true)
        || rule.count.is_some()
        || rule.last_used.is_some()
        || !text(&rule.subject, 100)
        || !text(&rule.scene, 100)
        || category::preference::subjectKey(&rule.subject) != rule.subject
        || category::normalize(&rule.scene) != rule.scene
    {
        return Err(invalid());
    }
    let direction = rule.direction.as_deref().unwrap_or_default();
    match rule.domain.as_str() {
        "ledger" | "transfer" => {
            let categoryId = rule.category_id.as_deref().ok_or_else(invalid)?;
            let parent = match value.category.as_ref() {
                Some(child) if child.id == categoryId => {
                    checkCategory(child, true)?;
                    &child.parentId
                }
                None => categoryId,
                _ => return Err(invalid()),
            };
            if rule.value.is_some()
                || !category::preference::specific(&rule.scene)
                || rule.domain == "transfer" && category::normalize(&rule.subject) == rule.scene
                || category::root(parent).is_none_or(|root| root.kind != direction)
            {
                return Err(invalid());
            }
        }
        "reminder" | "shopping" | "belonging" => {
            if rule.category_id.is_some()
                || value.category.is_some()
                || rule.direction.is_some()
                || rule.value.as_deref().is_none_or(|v| !text(v, 100))
            {
                return Err(invalid());
            }
        }
        _ => return Err(invalid()),
    }
    let id = index::activeKey(db, &item.id)?.unwrap_or_else(newId);
    if let Some(child) = &value.category {
        saveCategory(db, child, true)?;
    }
    // 只更新该云端对象已绑定的本机固定项，保留本机标识、反馈次数和使用时间。
    let changed = db.execute(
        "INSERT INTO lifePreferences(id,domain,subject,scene,direction,categoryId,value,tier,hits,lastUsed)
         VALUES(?,?,?,?,?,?,?,'fixed',0,0)
         ON CONFLICT(id) DO UPDATE SET categoryId=excluded.categoryId,value=excluded.value
         WHERE tier='fixed' AND domain=excluded.domain AND subject=excluded.subject
           AND scene=excluded.scene AND direction=excluded.direction",
        params![id, rule.domain, rule.subject, rule.scene, direction, rule.category_id, rule.value],
    ).map_err(error)?;
    if changed != 1 {
        return Err(stale());
    }
    Ok(())
}

fn clearAliases(db: &Connection, id: &str) -> Result<()> {
    let value = child(db, id, true)?.ok_or_else(stale)?;
    db.execute(
        "DELETE FROM lifeCategoryNames WHERE categoryId=? AND name<>?",
        params![id, category::normalize(&value.name)],
    )
    .map_err(error)?;
    Ok(())
}

fn saveAliases(db: &Connection, item: &Item, list: Aliases) -> Result<()> {
    let value = &list.category;
    if Kind::Alias.id(&value.id) != item.id
        || list.names.is_empty()
        || list.names.windows(2).any(|pair| pair[0] >= pair[1])
        || list
            .names
            .iter()
            .any(|s| !text(s, 100) || category::normalize(s) != *s)
    {
        return Err(invalid());
    }
    saveCategory(db, value, true)?;
    clearAliases(db, &value.id)?;
    for name in list.names {
        category::suggestions::bind(db, &value.parentId, &name, Some(&value.id))?;
    }
    Ok(())
}

pub(super) fn apply(db: &Connection, kind: Kind, item: &Item, bytes: &[u8]) -> Result<()> {
    match kind {
        Kind::Account => {
            let account: Account = decode(bytes)?;
            if !text(&account.name, 100) || Kind::Account.id(&account.name) != item.id {
                return Err(invalid());
            }
            db.execute(
                "INSERT INTO lifeAccounts VALUES(?) ON CONFLICT DO NOTHING",
                [&account.name],
            )
            .map_err(error)?;
            Ok(())
        }
        Kind::Category => {
            let value: Category = decode(bytes)?;
            if kind.id(&value.id) != item.id {
                return Err(invalid());
            }
            saveCategory(db, &value, false)
        }
        Kind::Preference => savePreference(db, item, decode(bytes)?),
        Kind::Alias => saveAliases(db, item, decode(bytes)?),
        Kind::Wallet | Kind::History => rules::apply(db, kind, item, decode(bytes)?),
        _ => Err(invalid()),
    }
}

pub(super) fn remove(db: &Connection, kind: Kind, key: &str) -> Result<()> {
    match kind {
        Kind::Account => {
            db.execute("DELETE FROM lifeAccounts WHERE name=?", [key])
                .map_err(error)?;
        }
        Kind::Category => {
            // 保留历史归属和其他授权下的固定引用。该定义只在明确编辑后重新参与配置同步。
            db.execute("UPDATE lifeCategories SET hidden=1 WHERE id=?", [key])
                .map_err(error)?;
            db.execute(
                "INSERT INTO lifeCloudImplicit VALUES(?) ON CONFLICT DO NOTHING",
                [key],
            )
            .map_err(error)?;
        }
        Kind::Preference => {
            db.execute(
                "DELETE FROM lifePreferences WHERE id=? AND tier='fixed'",
                [key],
            )
            .map_err(error)?;
        }
        Kind::Alias => clearAliases(db, key)?,
        Kind::Wallet | Kind::History => rules::remove(db, kind, key)?,
        _ => return Err(invalid()),
    }
    Ok(())
}
