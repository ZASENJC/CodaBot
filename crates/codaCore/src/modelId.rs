//! 模型条目编号怎么拆、旧编号怎么对回、查不到名称时怎么写。规则同前端 `@coda/contracts` 的 `customModel` 与 `modelCatalog`。
#![allow(non_snake_case, non_upper_case_globals)]

use serde_json::Value;

/// 关联站点账号的条目写成 `linked:<关联编号>:<版本>:<原条目>`。
pub const linkedPrefix: &str = "linked:";

/// 是不是关联站点账号的模型。它由那个账号付费：只在主人亲自选过时用，默认值和替补都不挑它；用不了时也不换成别的模型。
pub fn isLinked(id: &str) -> bool {
    id.trim_start().starts_with(linkedPrefix)
}

fn isUuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| {
            if matches!(at, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_hexdigit() }
        })
}

/// 拆出模型 ID 与分组。网关把主分组之外的条目编成 `<模型>@<URL 编码的分组>`；旧版 `@<UUID>` 认不出分组，
/// 后缀全是数字的（如 `@20240620`）是模型名的一部分，自定义供应商的 `custom:<供应商>:<模型>` 原样取模型。
pub fn splitModelId(id: &str) -> (&str, Option<String>) {
    if let Some(rest) = id.strip_prefix("custom:") {
        return (rest.split_once(':').map_or(id, |(_, model)| model), None);
    }
    match id.rsplit_once('@') {
        Some((model, suffix)) if !model.is_empty() && !suffix.bytes().all(|byte| byte.is_ascii_digit()) => {
            // 编码过的分组名里没有裸的 `+`、`&`、`=`，按表单规则解码就是原文。
            let group = url::form_urlencoded::parse(suffix.as_bytes()).next().map(|(name, _)| name.trim().to_owned());
            (model, group.filter(|_| !isUuid(suffix)))
        }
        _ => (id, None),
    }
}

/// 目录里查不到名称时怎么写：只写模型 ID，带分组的写成「模型 · 分组」。
pub fn displayModelId(id: &str) -> String {
    match splitModelId(id) {
        (model, Some(group)) => format!("{model} · {group}"),
        (model, None) => model.to_owned(),
    }
}

/// 对回旧编号时要看的条目信息。
#[derive(Clone, Copy, Debug, Default)]
pub struct ModelEntry<'a> {
    pub id: &'a str,
    pub upstream: Option<&'a str>,
    pub group: Option<&'a str>,
    pub isPrimary: bool,
}

impl<'a> ModelEntry<'a> {
    /// `meta` 是网关元数据或目录条目，字段名相同。
    pub fn of(id: &'a str, meta: &'a Value) -> Self {
        let text = |key: &str| meta.get(key).and_then(Value::as_str).map(str::trim);
        Self {
            id,
            upstream: text("upstreamModelId"),
            group: text("group"),
            isPrimary: meta.get("isPrimary").and_then(Value::as_bool) == Some(true),
        }
    }
}

/// 已保存的模型编号对回现在的条目，只在内存里换算，不改写用户文件：
/// 1. 精确命中原条目 ID；
/// 2. 旧版 `<模型>@<UUID>` 归到同模型的主条目，没有主条目时归到裸模型 ID 的条目；
/// 3. `<模型>@<分组>` 所在的分组成了主分组（主条目改用裸模型 ID，不再另列这一条），归到那条主条目。
pub fn resolveModelEntry<'a, 'm, T>(
    requested: &str,
    entries: &'a [T],
    entryOf: impl Fn(&'a T) -> ModelEntry<'m>,
) -> Option<&'a T> {
    if let Some(exact) = entries.iter().find(|item| entryOf(item).id == requested) {
        return Some(exact);
    }
    let (base, group) = splitModelId(requested);
    if base == requested || requested.starts_with("custom:") || isLinked(requested) {
        return None;
    }
    let primary = entries.iter().find(|item| {
        let entry = entryOf(item);
        !isLinked(entry.id)
            && entry.isPrimary
            && (entry.id == base || entry.upstream == Some(base))
            && (group.is_none() || entry.group == group.as_deref())
    });
    if primary.is_some() || group.is_some() {
        return primary;
    }
    entries.iter().find(|item| entryOf(item).id == base && !base.contains('@'))
}
