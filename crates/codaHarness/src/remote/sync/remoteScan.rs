//! 远端侧扫描（设计 §6.5 第 3 步、§6.12）：一次往返列出整棵树、批量取摘要、按路径批量取状态与读取规则文件。
//! 全部经 `exec` 通道执行，**不用 SFTP 逐目录扫描**。依赖 GNU `find` / `xargs` / `sha256sum`（常见 Linux VPS 自带）。

use super::super::remoteExec::ExecOptions;
use super::super::remoteShell::shellQuote;
use super::super::syncApi::{SyncFilter, SyncFilterMode};
use super::super::{RemoteError, RemoteHub};
use super::model::{Entry, EntryKind};
use super::rules::RuleSet;
use bytes::Bytes;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// `find -printf` 的记录格式：类型、大小、修改时间、权限、硬链接数、链接目标、路径，均以 NUL 结尾。
const findFormat: &str = r"%y\0%s\0%T@\0%m\0%n\0%l\0%p\0";
const listTimeout: Duration = Duration::from_secs(180);
const outputMax: usize = 192 << 20;

pub(crate) struct RemoteScan {
    pub entries: HashMap<String, Entry>,
    pub rules: RuleSet,
}

/// 在远端以 `/bin/sh -c` 执行脚本，标准输入可选；返回标准输出（退出码非零且无输出时报错）。
pub(crate) async fn runSh(hub: &RemoteHub, hostId: &str, script: &str, stdin: Option<Vec<u8>>, timeout: Duration) -> Result<Vec<u8>, RemoteError> {
    let options = ExecOptions { timeout, maxOutput: outputMax, stdin: stdin.map(Bytes::from) };
    let command = format!("/bin/sh -c {}", shellQuote(script));
    let output = hub.connections.exec(hostId, &command, options).await?;
    if output.exitStatus == Some(3) {
        return Err(RemoteError::new(404, Some("FILE_NOT_FOUND"), "远端目录不存在"));
    }
    Ok(output.stdout)
}

fn fields(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.split(|b| *b == 0)
}

fn text(field: &[u8]) -> Option<String> {
    std::str::from_utf8(field).ok().map(str::to_owned)
}

/// 硬链接、特殊文件与目标含非法字符的符号链接不同步，返回 `None`。
fn entryFrom(kind: &[u8], size: &[u8], mtime: &[u8], mode: &[u8], nlink: &[u8], link: &[u8]) -> Option<Entry> {
    let num = |f: &[u8]| text(f).and_then(|s| s.parse::<u64>().ok());
    let mtimeMs = text(mtime).and_then(|s| s.parse::<f64>().ok()).map(|s| (s * 1000.0) as i64).unwrap_or(0);
    let modeBits = text(mode).and_then(|s| u32::from_str_radix(&s, 8).ok()).unwrap_or(0o644);
    match kind {
        b"f" => {
            (num(nlink).unwrap_or(1) <= 1).then(|| Entry { kind: EntryKind::File, size: num(size).unwrap_or(0), mtimeMs, mode: modeBits, linkTarget: None })
        }
        b"l" => {
            let target = text(link)?;
            Some(Entry { kind: EntryKind::Link, size: target.len() as u64, mtimeMs, mode: modeBits, linkTarget: Some(target) })
        }
        _ => None,
    }
}

/// 解析 `find -printf` 的 NUL 分隔输出（`%p` 以 `./` 开头）；文件名含非法字符的跳过。
fn parseListing(data: &[u8]) -> HashMap<String, Entry> {
    let mut entries = HashMap::new();
    let mut it = fields(data);
    while let Some(first) = it.next() {
        if first.is_empty() {
            continue;
        }
        let rest: Vec<&[u8]> = it.by_ref().take(6).collect();
        let [size, mtime, mode, nlink, link, path] = rest[..] else { break };
        let Some(path) = text(path) else { continue };
        let rel = path.trim_start_matches("./");
        if super::names::staysInside(rel)
            && let Some(entry) = entryFrom(first, size, mtime, mode, nlink, link)
        {
            entries.insert(rel.to_owned(), entry);
        }
    }
    entries
}

/// 远端目录是否存在、是否为 git 仓库根。
pub(crate) fn probeScript(root: &str) -> String {
    format!(
        "R={r}\nif [ ! -d \"$R\" ]; then echo missing; exit 0; fi\ncd -- \"$R\" || exit 3\nif [ -z \"$(ls -A 2>/dev/null | head -n 1)\" ]; then e=1; else e=0; fi\nif [ -e .git ]; then g=1; else g=0; fi\nn=0; if [ $g -eq 1 ]; then n=$(git status --porcelain -uall 2>/dev/null | wc -l); fi\necho \"ok $e $g $n $(uname -s) $(uname -m)\"\n",
        r = shellQuote(root)
    )
}

fn listScript(root: &str, useGit: bool) -> String {
    let prelude = format!("cd -- {} || exit 3\n", shellQuote(root));
    if useGit {
        format!(
            "{prelude}git -c core.excludesFile=/dev/null ls-files -z --cached --others --exclude-standard 2>/dev/null | sed -z 's|^|./|' | xargs -0 -r sh -c 'f=$1; shift; find \"$@\" -maxdepth 0 -printf \"$f\"' sh '{findFormat}' 2>/dev/null\nexit 0\n"
        )
    } else {
        format!("{prelude}find . \\( -name .git -o -path ./.coda -o -path ./.coda.json \\) -prune -o -not -type d -printf '{findFormat}' 2>/dev/null\nexit 0\n")
    }
}

fn nulList(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for path in paths {
        out.extend_from_slice(b"./");
        out.extend_from_slice(path.as_bytes());
        out.push(0);
    }
    out
}

/// 完整列出远端树：gitignore 模式且远端为 git 仓库根时用 `git ls-files` 剪枝，否则 `find`；
/// 随后取回各级 `.gitignore` 构造规则集，并以本机同一套判定函数二次过滤（两端规则对称）。
pub(crate) async fn scanRemote(hub: &RemoteHub, hostId: &str, root: &str, filter: &SyncFilter) -> Result<RemoteScan, RemoteError> {
    if let Some(scan) = super::super::helper::scanViaHelper(hub, hostId, root, filter).await {
        return Ok(scan);
    }
    let probe = String::from_utf8_lossy(&runSh(hub, hostId, &probeScript(root), None, Duration::from_secs(30)).await?).into_owned();
    if probe.trim() == "missing" {
        return Err(RemoteError::new(404, Some("FILE_NOT_FOUND"), "远端目录不存在"));
    }
    let isGit = probe.split_whitespace().nth(2) == Some("1");
    let gitMode = filter.mode == SyncFilterMode::Gitignore;
    let raw = runSh(hub, hostId, &listScript(root, gitMode && isGit), None, listTimeout).await?;
    let all = parseListing(&raw);
    let (gitignores, info) = if gitMode { fetchRules(hub, hostId, root, &all).await? } else { (Vec::new(), None) };
    let mut rules = RuleSet::new(filter, gitignores, None);
    if let Some(info) = info {
        rules.setInfo(&info);
    }
    let mut entries = HashMap::new();
    for (rel, entry) in all {
        if rules.allowed(&rel, false) {
            if entry.kind == EntryKind::Link && !entry.linkTarget.as_deref().is_some_and(|t| super::names::linkTargetInside(&rel, t)) {
                continue;
            } else {
                entries.insert(rel, entry);
            }
        }
    }
    Ok(RemoteScan { entries, rules })
}

type RuleFiles = (Vec<(String, String)>, Option<String>);

/// 取回规则文件内容与被忽略目录。
pub(crate) async fn fetchRules(hub: &RemoteHub, hostId: &str, root: &str, listing: &HashMap<String, Entry>) -> Result<RuleFiles, RemoteError> {
    let paths: Vec<String> = listing.keys().filter(|p| p.rsplit('/').next() == Some(".gitignore")).cloned().collect();
    let mut script = format!("cd -- {} || exit 3\n", shellQuote(root));
    if !paths.is_empty() {
        script.push_str("xargs -0 -r sh -c 'for f; do printf \"G\\0%s\\0%s\\0\" \"$f\" \"$(wc -c < \"$f\")\"; cat \"$f\"; printf \"\\0\"; done' sh\n");
    }
    script.push_str("[ -f .git/info/exclude ] && { printf 'G\\0.git/info/exclude\\0%s\\0' \"$(wc -c < .git/info/exclude)\"; cat .git/info/exclude; printf '\\0'; }\nexit 0\n");
    let out = runSh(hub, hostId, &script, Some(nulList(&paths)), Duration::from_secs(60)).await?;
    Ok(parseRules(&out))
}

fn parseRules(data: &[u8]) -> RuleFiles {
    let mut gitignores = Vec::new();
    let mut info = None;
    let mut pos = 0usize;
    let nextField = |pos: &mut usize| -> Option<&[u8]> {
        let rest = data.get(*pos..)?;
        let end = rest.iter().position(|b| *b == 0)?;
        *pos += end + 1;
        Some(&rest[..end])
    };
    while pos < data.len() {
        let Some(tag) = nextField(&mut pos) else { break };
        if tag != b"G" {
            continue;
        }
        let (Some(path), Some(len)) = (nextField(&mut pos).and_then(text), nextField(&mut pos).and_then(text).and_then(|l| l.trim().parse::<usize>().ok())) else { break };
        let Some(body) = data.get(pos..pos + len) else { break };
        pos += len + 1;
        let content = String::from_utf8_lossy(body).into_owned();
        let rel = path.trim_start_matches("./");
        if rel == ".git/info/exclude" {
            info = Some(content);
        } else {
            let dir = rel.strip_suffix(".gitignore").unwrap_or("").trim_end_matches('/').to_owned();
            gitignores.push((dir, content));
        }
    }
    (gitignores, info)
}

/// 这些已跟踪的路径里远端确实删掉了的：原处已经没有（自己换成了目录、上级换成了符号链接都算；断开的符号链接算还在），
/// 也不是稀疏检出有意没取下来的。上级换成的链接不在 `listed` 里（如指向工程外，带不过来）时不算：删掉就没有东西顶替了。
pub(crate) async fn deletedPaths(hub: &RemoteHub, hostId: &str, root: &str, paths: &[String], listed: &HashMap<String, Entry>) -> Result<Vec<String>, RemoteError> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let script = format!(
        r#"cd -- {} || exit 3
xargs -0 -r sh -c 'for f; do
  p=$f; l=
  while p=${{p%/*}}; [ "$p" != . ]; do [ -L "$p" ] && l=$p; done
  if [ -n "$l" ]; then printf "L%s\0" "$l"
  elif [ -L "$f" ] || {{ [ -e "$f" ] && [ ! -d "$f" ]; }}; then continue; fi
  printf "D%s\0" "$f"
done' sh
git ls-files -v -z 2>/dev/null | sed -z -n 's|^[Ss] |S./|p'
exit 0
"#,
        shellQuote(root)
    );
    let raw = runSh(hub, hostId, &script, Some(nulList(paths)), Duration::from_secs(60)).await?;
    let marked = |mark: u8| fields(&raw).filter(move |f| f.first() == Some(&mark)).filter_map(|f| text(&f[1..])).map(|p| p.trim_start_matches("./").to_owned());
    let (sparse, links): (HashSet<String>, HashSet<String>) = (marked(b'S').collect(), marked(b'L').collect());
    let gone = |p: &String| {
        let link = p.match_indices('/').map(|(i, _)| &p[..i]).find(|dir| links.contains(*dir));
        !sparse.contains(p) && link.is_none_or(|dir| listed.contains_key(dir))
    };
    Ok(marked(b'D').filter(gone).collect())
}

/// 批量取远端文件摘要；符号链接按目标文本在本地推算，不在此处理。
pub(crate) async fn hashPaths(hub: &RemoteHub, hostId: &str, root: &str, paths: &[String]) -> Result<HashMap<String, String>, RemoteError> {
    if let Some(hashes) = super::super::helper::hashViaHelper(hub, hostId, root, paths).await {
        return Ok(hashes);
    }
    let mut out = HashMap::new();
    for chunk in paths.chunks(800) {
        let script = format!("cd -- {} || exit 3\nxargs -0 -r sha256sum -z -- 2>/dev/null\nexit 0\n", shellQuote(root));
        let raw = runSh(hub, hostId, &script, Some(nulList(chunk)), Duration::from_secs(300)).await?;
        for record in fields(&raw) {
            let Some(line) = text(record) else { continue };
            // `sha256sum -z` 每条为「64 位十六进制 + 空格 + 空格或 * + 原样文件名」；只切掉这两个分隔字节，
            // 文件名自身开头的空格或 * 要保留。
            let bytes = line.as_bytes();
            if bytes.len() > 66 && bytes[..64].iter().all(u8::is_ascii_hexdigit) && bytes[64] == b' ' && matches!(bytes[65], b' ' | b'*') {
                let name = &line[66..];
                out.insert(name.strip_prefix("./").unwrap_or(name).to_owned(), line[..64].to_owned());
            }
        }
    }
    Ok(out)
}
