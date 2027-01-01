//! 目录列举（`list`）：按规则集剪枝遍历整棵树。
//! 条目以数组紧凑编码：`[相对路径, 类型, 大小, 修改时间毫秒, 权限位, 链接目标]`，类型 `f` 为普通文件、`l` 为符号链接。

use crate::paths::{linkInside, openRoot, validRel};
use crate::rules::{Rules, Verdict};
use crate::{Fail, Reply, Request};
use serde_json::{Value, json};
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// 单次响应的条目上限（防止异常目录撑爆内存）。
const entryMax: usize = 1_500_000;
const ruleFileMax: u64 = 1 << 20;

fn mtimeMs(meta: &Metadata) -> i64 {
    meta.mtime() * 1000 + meta.mtime_nsec() / 1_000_000
}

/// 把一个目录项编码为条目；特殊文件、硬链接与逃逸符号链接返回 `None`。
fn entryOf(abs: &Path, rel: &str, meta: &Metadata) -> Option<Value> {
    let kind = meta.file_type();
    let mode = meta.mode() & 0o7777;
    if kind.is_file() {
        return (meta.nlink() <= 1).then(|| json!([rel, "f", meta.len(), mtimeMs(meta), mode, null]));
    }
    if kind.is_symlink() {
        let target = std::fs::read_link(abs).ok()?.to_str()?.to_owned();
        return linkInside(rel, &target).then(|| json!([rel, "l", target.len(), mtimeMs(meta), mode, target]));
    }
    None
}

fn childRel(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_owned() } else { format!("{dir}/{name}") }
}

fn readSmall(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > ruleFileMax {
        return None;
    }
    String::from_utf8(std::fs::read(path).ok()?).ok()
}

struct Walk {
    entries: Vec<Value>,
    ruleFiles: Vec<Value>,
    ignoredDirs: Vec<String>,
}

/// 完整遍历：进入目录前先读取其 `.gitignore`，再按判定结果剪枝。
fn walk(root: &Path, rules: &mut Rules) -> Result<Walk, Fail> {
    let mut out = Walk { entries: Vec::new(), ruleFiles: Vec::new(), ignoredDirs: Vec::new() };
    if rules.gitignoreMode()
        && let Some(text) = readSmall(&root.join(".git/info/exclude"))
    {
        rules.setInfo(&text);
        out.ruleFiles.push(json!([".git/info/exclude", text]));
    }
    let mut stack = vec![String::new()];
    while let Some(dir) = stack.pop() {
        let abs = if dir.is_empty() { root.to_path_buf() } else { root.join(&dir) };
        if rules.gitignoreMode()
            && let Some(text) = readSmall(&abs.join(".gitignore"))
        {
            rules.addLevel(&dir, &text);
            out.ruleFiles.push(json!([childRel(&dir, ".gitignore"), text]));
        }
        let Ok(reader) = std::fs::read_dir(&abs) else { continue };
        for item in reader.flatten() {
            visit(&item, &dir, rules, &mut out, &mut stack);
        }
        if out.entries.len() > entryMax {
            return Err(Fail::new("tooMany", "条目过多"));
        }
    }
    Ok(out)
}

fn visit(item: &std::fs::DirEntry, dir: &str, rules: &Rules, out: &mut Walk, stack: &mut Vec<String>) {
    let Some(name) = item.file_name().to_str().map(str::to_owned) else { return };
    let rel = childRel(dir, &name);
    if !validRel(&rel) {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(item.path()) else { return };
    let isDir = meta.is_dir();
    match rules.decide(&rel, isDir) {
        Verdict::Include => {}
        Verdict::Hard => return,
        Verdict::Excluded => {
            if isDir && rules.gitignoreMode() {
                out.ignoredDirs.push(format!("{rel}/"));
            }
            return;
        }
    }
    if isDir {
        stack.push(rel);
    } else if let Some(entry) = entryOf(&item.path(), &rel, &meta) {
        out.entries.push(entry);
    }
}

/// `list {root, rules}`：整棵树的条目、规则文件与被忽略目录。
pub fn list(request: &Request) -> Result<Reply, Fail> {
    let root = openRoot(&request.root)?;
    let mut rules = Rules::new(&request.rules);
    let walked = walk(&root, &mut rules)?;
    let isGit = root.join(".git").exists();
    Ok(Reply::json(json!({"entries": walked.entries, "ruleFiles": walked.ruleFiles, "ignoredDirs": walked.ignoredDirs, "isGit": isGit})))
}
