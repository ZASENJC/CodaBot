use super::{
    Connection, LifeCategory, LifeCommand, LifeResult, OptionalExtension, Result, TurnError, day,
    decode, direction, error, newId, normalize, params, resolve, root, roots, setCategory, valid,
};
use coda_contracts::{LifeCategoryChange, LifeCategoryPreview, LifeCategorySuggestion};
use sha2::{Digest, Sha256};

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS lifeCategories(
            id TEXT PRIMARY KEY, parentId TEXT NOT NULL, name TEXT NOT NULL,
            hidden INTEGER NOT NULL DEFAULT 0, sort INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS lifeCategoryOrder ON lifeCategories(parentId,sort);
         CREATE TABLE IF NOT EXISTS lifeCategoryNames(
            parentId TEXT NOT NULL, name TEXT NOT NULL, categoryId TEXT,
            PRIMARY KEY(parentId,name)
         );
         CREATE INDEX IF NOT EXISTS lifeCategoryPurpose ON lifeCategoryNames(name,parentId);",
    )
    .map_err(error)
}

pub(super) fn fromRow(row: &rusqlite::Row<'_>) -> rusqlite::Result<LifeCategory> {
    let parent: String = row.get(1)?;
    Ok(LifeCategory {
        id: row.get(0)?,
        kind: direction(&parent).into(),
        name: row.get(2)?,
        parent_id: Some(parent),
        hidden: row.get(3)?,
        sort: row.get(4)?,
    })
}

pub(super) fn matchName(
    db: &Connection,
    parent: &str,
    name: &str,
    includeHidden: bool,
) -> Result<Option<String>> {
    db.query_row(
        "SELECT c.id FROM lifeCategoryNames n JOIN lifeCategories c ON c.id=n.categoryId
         WHERE n.parentId=?1 AND n.name=?2 AND (?3 OR (c.hidden=0 AND NOT EXISTS (
             SELECT 1 FROM lifeCloudPaused p WHERE p.kind='alias' AND p.localKey=c.id)))",
        params![parent, normalize(name), includeHidden],
        |row| row.get(0),
    )
    .optional()
    .map_err(error)
}

pub(super) fn uniqueMatch(db: &Connection, kind: &str, name: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT min(c.id) FROM lifeCategoryNames n JOIN lifeCategories c ON c.id=n.categoryId
         WHERE n.name=?1 AND n.parentId LIKE ?2 AND c.hidden=0
           AND NOT EXISTS (SELECT 1 FROM lifeCloudPaused p WHERE p.kind='alias' AND p.localKey=c.id)
         HAVING count(*)=1",
        params![name, format!("{kind}.%")],
        |row| row.get(0),
    )
    .optional()
    .map_err(error)
}

// 预览按全部待推荐用途计数，列表再按一级分类截取前八。已忽略和已关联的名称都保留。
const minimumHits: i64 = 5;
const candidates: &str = "
    FROM lifeFeedback f JOIN lifeEntries e ON e.id=f.entryId AND e.revision=f.revision
    WHERE f.active=1 AND f.purpose<>'' AND f.categoryId=f.parentId
      AND e.at BETWEEN ?1 AND ?2 AND coalesce(e.conflict,0)=0
      AND NOT EXISTS(SELECT 1 FROM lifeCategoryNames n
                     WHERE n.parentId=f.parentId AND n.name=f.purpose)
    GROUP BY f.parentId,f.purpose HAVING count(*)>=?3";

pub(super) fn removedSuggestions(
    db: &Connection,
    domain: &str,
    preferenceId: Option<&str>,
) -> Result<i64> {
    let now = chrono::Utc::now().timestamp_millis();
    // 同一用途可能同时有记账和转账反馈。剩余贡献仍达门槛的建议会继续展示。
    db.query_row(
        &format!(
            "SELECT count(*) FROM (
                SELECT count(*) AS hits,
                       count(*) FILTER (WHERE f.domain=?4 AND (?5 IS NULL OR f.preferenceId=?5)) AS removed
                {candidates}
             ) WHERE hits-removed<?3"
        ),
        params![now - 30 * day, now, minimumHits, domain, preferenceId],
        |row| row.get(0),
    )
    .map_err(error)
}

fn list(db: &Connection, result: &mut LifeResult, withSuggestions: bool) -> Result<()> {
    result.categories = roots.iter().filter_map(|(id, _)| root(id)).collect();
    // 日常编辑只加载分类字典。仅管理页需要排序使用频次和汇总近一个月的反馈。
    let sql = if withSuggestions {
        "SELECT id,parentId,name,hidden,sort FROM lifeCategories c
         ORDER BY parentId,hidden,sort,
            (SELECT count(*) FROM lifeFeedback WHERE active=1 AND categoryId=c.id) DESC,name,id"
    } else {
        "SELECT id,parentId,name,hidden,sort FROM lifeCategories ORDER BY parentId,hidden,sort,name,id"
    };
    let mut children = db.prepare(sql).map_err(error)?;
    for row in children.query_map([], fromRow).map_err(error)? {
        result.categories.push(row.map_err(error)?);
    }
    result.total = result.categories.len() as i64;
    if !withSuggestions {
        return Ok(());
    }
    let now = chrono::Utc::now().timestamp_millis();
    let mut statement = db
        .prepare(&format!(
            "WITH counts AS (
            SELECT f.parentId,f.purpose,count(*) AS hits,sum(e.cents) AS cents,
                   min(e.at) AS firstAt,max(e.at) AS lastAt
            {candidates}
         ), ranked AS (
            SELECT *,row_number() OVER(
                PARTITION BY parentId ORDER BY hits DESC,lastAt DESC,purpose
            ) AS rank FROM counts
         )
         SELECT parentId,purpose,hits,cents,firstAt,lastAt FROM ranked
         WHERE rank<=8 ORDER BY parentId,rank"
        ))
        .map_err(error)?;
    result.category_suggestions = statement
        .query_map([now - 30 * day, now, minimumHits], |row| {
            Ok(LifeCategorySuggestion {
                parent_id: row.get(0)?,
                name: row.get(1)?,
                count: row.get(2)?,
                cents: row.get(3)?,
                start: row.get(4)?,
                end: row.get(5)?,
            })
        })
        .map_err(error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(error)?;
    Ok(())
}

fn target(db: &Connection, change: &LifeCategoryChange) -> Result<LifeCategory> {
    let id = change
        .id
        .as_deref()
        .ok_or_else(|| TurnError::bad("请选择已有二级分类"))?;
    resolve(db, id)?
        .filter(|row| row.parent_id.as_ref() == Some(&change.parent_id))
        .ok_or_else(|| TurnError::busy("请重新选择同一一级分类下的二级分类"))
}

// 空关联代表忽略。显式创建可以恢复该用途，重命名时旧名称继续指向原标识。
// 返回名称是否归该分类。已归其他分类时不改动。
pub(in crate::life) fn claim(
    db: &Connection,
    parent: &str,
    name: &str,
    id: Option<&str>,
) -> Result<bool> {
    let changed = db
        .execute(
            "INSERT INTO lifeCategoryNames(parentId,name,categoryId) VALUES(?1,?2,?3)
         ON CONFLICT(parentId,name) DO UPDATE SET categoryId=excluded.categoryId
         WHERE categoryId IS NULL OR categoryId=excluded.categoryId",
            params![parent, normalize(name), id],
        )
        .map_err(error)?;
    Ok(changed != 0)
}

fn bind(db: &Connection, parent: &str, name: &str, id: Option<&str>) -> Result<()> {
    if claim(db, parent, name, id)? {
        Ok(())
    } else {
        Err(TurnError::busy("该名称或用途已关联其他二级分类"))
    }
}

fn save(db: &Connection, change: &LifeCategoryChange) -> Result<LifeCategory> {
    let known = change.id.is_some().then(|| target(db, change)).transpose()?;
    let id = known.as_ref().map_or_else(newId, |row| row.id.clone());
    db.execute(
        "INSERT INTO lifeCategories(id,parentId,name,hidden,sort)
         VALUES(?1,?2,?3,coalesce(?4,0),coalesce(?5,0))
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,
            hidden=coalesce(?4,hidden),sort=coalesce(?5,sort)",
        params![
            id,
            change.parent_id,
            change.name.trim(),
            change.hidden,
            change.sort
        ],
    )
    .map_err(error)?;
    // 另一台设备送来的同名分类没有占到名称，不改名时仍可隐藏或排序。
    if known.is_some_and(|row| normalize(&row.name) == normalize(&change.name)) {
        claim(db, &change.parent_id, &change.name, Some(&id))?;
    } else {
        bind(db, &change.parent_id, &change.name, Some(&id))?;
    }
    if let Some(purpose) = &change.purpose {
        bind(db, &change.parent_id, purpose, Some(&id))?;
    }
    resolve(db, &id)?.ok_or_else(|| TurnError::busy("请刷新分类"))
}

fn backfill(
    db: &Connection,
    command: &LifeCommand,
    change: &LifeCategoryChange,
    result: &mut LifeResult,
) -> Result<()> {
    let category = target(db, change)?;
    let purpose = normalize(change.purpose.as_deref().unwrap_or(&change.name));
    if matchName(db, &change.parent_id, &purpose, false)?.as_ref() != Some(&category.id) {
        return Err(TurnError::busy("用途或分类已变化，请重新选择"));
    }
    let start = command.start.unwrap_or(0);
    let end = command.end.unwrap_or(i64::MAX);
    if start >= end {
        return Err(TurnError::bad("请核对回填时间范围"));
    }
    let apply = command.action == "backfillCategory";
    let mut statement = db
        .prepare(
            "SELECT e.id,e.revision,e.at,e.cents,CASE WHEN ?5 THEN e.entry END
         FROM lifeFeedback f JOIN lifeEntries e ON e.id=f.entryId AND e.revision=f.revision
         WHERE f.active=1 AND f.parentId=?1 AND f.purpose=?2 AND f.categoryId=f.parentId
           AND e.at>=?3 AND e.at<?4 AND coalesce(e.conflict,0)=0
         ORDER BY e.at,e.id LIMIT 1000",
        )
        .map_err(error)?;
    let mut rows = statement
        .query(params![change.parent_id, purpose, start, end, apply])
        .map_err(error)?;
    let mut digest = Sha256::new();
    digest.update(
        serde_json::to_vec(&(&category, &purpose, start, end))
            .map_err(|_| super::super::serviceError())?,
    );
    let mut preview = LifeCategoryPreview {
        count: 0,
        cents: 0,
        start: 0,
        end: 0,
        token: String::new(),
    };
    while let Some(row) = rows.next().map_err(error)? {
        let id: String = row.get(0).map_err(error)?;
        let revision: String = row.get(1).map_err(error)?;
        let at: i64 = row.get(2).map_err(error)?;
        let cents: i64 = row.get(3).map_err(error)?;
        if preview.count == 0 {
            preview.start = at;
        }
        preview.count += 1;
        preview.cents = preview
            .cents
            .checked_add(cents)
            .ok_or_else(|| TurnError::bad("回填金额过大"))?;
        preview.end = at;
        digest.update(
            serde_json::to_vec(&(&id, &revision, at, cents))
                .map_err(|_| super::super::serviceError())?,
        );
        if apply {
            let mut item = decode(row.get(4).map_err(error)?).map_err(error)?;
            if item.id.as_ref() != Some(&id)
                || item.revision.as_ref() != Some(&revision)
                || item.kind != category.kind
                || item.subcategory.is_some()
                || item.category_id.as_ref() != Some(&change.parent_id)
                || item.pending == Some(true)
                || item.conflict == Some(true)
            {
                return Err(TurnError::busy("历史账单已变化，请重新预览"));
            }
            setCategory(&mut item, category.clone());
            result.items.push(item);
        }
    }
    preview.token = format!("{:x}", digest.finalize());
    if apply && (preview.count == 0 || command.text.as_ref() != Some(&preview.token)) {
        return Err(TurnError::busy("请重新预览并确认本批账单"));
    }
    result.total = preview.count;
    result.category_preview = Some(preview);
    Ok(())
}

pub(super) fn handle(
    db: &Connection,
    command: &LifeCommand,
    result: &mut LifeResult,
) -> Result<()> {
    if matches!(command.action.as_str(), "categoryOptions" | "categories") {
        return list(db, result, command.action == "categories");
    }
    let change = command
        .category_change
        .as_ref()
        .ok_or_else(|| TurnError::bad("请提供分类信息"))?;
    if root(&change.parent_id).is_none()
        || !valid(&change.name, 100)
        || change.purpose.as_deref().is_some_and(|s| !valid(s, 100))
    {
        return Err(TurnError::bad("请核对一级分类、二级名称和用途"));
    }
    let purpose = change.purpose.as_deref().unwrap_or(&change.name);
    match command.action.as_str() {
        "saveCategory" => result.categories.push(save(db, change)?),
        "mergeCategory" => {
            let category = target(db, change)?;
            if category.hidden == Some(true) {
                return Err(TurnError::bad("请先恢复该二级分类"));
            }
            bind(db, &change.parent_id, purpose, Some(&category.id))?;
            result.categories.push(category);
        }
        "ignoreCategory" => bind(db, &change.parent_id, purpose, None)?,
        "previewCategory" | "backfillCategory" => return backfill(db, command, change, result),
        _ => return Err(TurnError::bad("未知分类操作")),
    }
    result.total = result.categories.len() as i64;
    Ok(())
}
