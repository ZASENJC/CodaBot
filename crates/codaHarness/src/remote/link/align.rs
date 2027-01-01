//! 开启联调前的检查（设计 §3.1，`L-D14`）：联调以远端的文件为准，只有本机有自己的东西会和它搅在一起时才请主人决定。
//! 本机没有自己的改动、与远端相同或只是落后时直接开启，远端有没有未提交的改动都不问：那正是联调要带过来的。

use super::clip;
use crate::remote::sync::gitSides::localSide;
use crate::remote::sync::gitSync::headName;
use crate::remote::sync::rules::RuleSet;
use crate::remote::sync::runtime::Runtime;
use crate::remote::syncApi::SyncGitRelation;
use crate::remote::{RemoteError, RemoteHub};

/// 提示里列出的样本路径数。
const sampleMax: usize = 5;

/// 本机有哪些东西会和远端搅在一起，逐条说明；空表示可以直接开启。调用方须持有 `rt.op`。
pub(super) async fn problems(hub: &RemoteHub, rt: &std::sync::Arc<Runtime>) -> Result<Vec<String>, RemoteError> {
    crate::remote::sync::gitSync::detect(hub, rt, false).await?;
    let (git, local, remote) = {
        let st = rt.st.lock();
        (st.git.clone(), st.localHead.clone(), st.remoteHead.clone())
    };
    if let Some(problem) = git.problem {
        return Ok(vec![problem]);
    }
    let (root, rules) = (rt.root(), RuleSet::new(&rt.binding().filter, Vec::new(), None));
    let side = match tokio::task::spawn_blocking(move || localSide(&root, &rules)).await.map_err(|_| RemoteError::new(500, None, "本机 Git 查询异常"))? {
        Ok(side) => side,
        Err(problem) => return Ok(vec![problem]),
    };
    let name = |h: &Option<crate::remote::syncApi::GitHead>| h.as_ref().map_or("（没有提交）".to_owned(), |h| clip(&headName(h), 80));
    let mut out = Vec::new();
    match git.relation {
        SyncGitRelation::Same | SyncGitRelation::Behind => {}
        SyncGitRelation::OtherBranch => out.push(format!("两边不在同一分支：本机在 {}，远端在 {}", name(&local), name(&remote))),
        SyncGitRelation::Rewritten => out.push(format!("远端改写过提交历史，本机还停在改写前的 {}", name(&local))),
        _ => out.push(format!("本机有 {} 个远端没有的提交（本机在 {}，远端在 {}）", git.ahead.max(1), name(&local), name(&remote))),
    }
    if let Some(operation) = &side.operation {
        out.push(format!("本机有做到一半的{operation}"));
    }
    if !side.changed.is_empty() {
        let samples: Vec<String> = side.changed.iter().take(sampleMax).map(|p| clip(p, 80)).collect();
        let more = if side.changed.len() > sampleMax { " 等" } else { "" };
        out.push(format!("本机有 {} 处没提交的改动（{}{more}）", side.changed.len(), samples.join("、")));
    }
    Ok(out)
}
