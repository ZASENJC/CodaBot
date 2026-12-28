//! 工作流的检查命令（harnessSessionToolkitDesign §6）：在终端里那个会话的目录下跑一条命令，等它结束。
//! 不用 `vpsExec`：它最长两分钟，超时不留输出，远端进程也不会停。

use super::RemoteError;
use super::RemoteHub;
use super::agentRead::cdTarget;
use super::execStream::{StreamClass, StreamItem};
use super::remoteShell::shellQuote;
use std::time::Duration;

/// 输出从这一行之后算起，前面是登录 shell 自己打印的。
const beginMarker: &str = "__CODA_CHECK_BEGIN__";
/// 命令结束的那一行，后面跟退出码。命令留下的后台进程可能一直占着通道，不能等通道关闭。
const endMarker: &str = "__CODA_CHECK_END__";

impl RemoteHub {
    /// 跑一条检查命令，返回退出码与两路输出合起来的最后 `keep` 字节，超过 `limit` 停掉的没有退出码。
    /// 丢弃返回的 future 即停下远端的进程。这里不问主人，由调用方先取得同意。
    pub async fn runCheck(&self, terminalId: &str, command: &str, limit: Duration, keep: usize) -> Result<(Option<i32>, String), RemoteError> {
        let term = self.terminals.get(terminalId)?;
        let view = term.view();
        let home = self.ccSessionOfTerminal(terminalId).map(|session| session.cwd).filter(|cwd| !cwd.is_empty()).or(view.cwd);
        let Some(home) = home.or_else(|| view.workDir.clone()) else {
            return Err(RemoteError::new(409, None, "还不知道这个会话在哪个目录"));
        };
        let script = checkScript(&home, view.workDir.as_deref().unwrap_or(&home), command);
        let mut stream = self.connections.openStream(term.hostId(), &script, StreamClass::Check, limit).await?;
        let mut output = Vec::new();
        let run = async {
            while let Some(item) = stream.items.recv().await {
                match item {
                    StreamItem::Stdout(data) => {
                        // 结束的那一行可能分两段到。
                        let from = output.len().saturating_sub(endMarker.len() + 8);
                        output.extend_from_slice(&data);
                        if let Some((at, code)) = ended(&output[from..]) {
                            output.truncate(from + at);
                            return Ok(code);
                        }
                        // 攒到两倍再裁，免得每来一段就搬一次。
                        if output.len() > 2 * keep {
                            output.drain(..output.len() - keep);
                        }
                    }
                    StreamItem::Stderr => {}
                    StreamItem::Exit(Some(_)) => return Err(RemoteError::new(409, None, "进不去这个会话所在的目录")),
                    StreamItem::Exit(None) => break,
                }
            }
            Err(RemoteError::new(502, Some("CONNECT_FAILED"), "和这台主机的连接断开了，不知道检查的结果"))
        };
        let code = tokio::time::timeout(limit, run).await.ok().transpose();
        self.nudgeSync(term.hostId());
        let code = code?;
        let begin = format!("\n{beginMarker}\n");
        let from = position(&output, &begin).map_or(0, |at| at + begin.len()).max(output.len().saturating_sub(keep));
        Ok((code, String::from_utf8_lossy(&output[from..]).trim().to_owned()))
    }
}

fn position(data: &[u8], text: &str) -> Option<usize> {
    data.windows(text.len()).position(|part| part == text.as_bytes())
}

/// 结束的那一行从哪里开始、退出码是多少；还没收全时为 `None`。
fn ended(data: &[u8]) -> Option<(usize, i32)> {
    let mark = format!("\n{endMarker} ");
    let at = position(data, &mark)?;
    let rest = &data[at + mark.len()..];
    let code = std::str::from_utf8(&rest[..position(rest, "\n")?]).ok()?;
    Some((at, code.parse().ok()?))
}

/// `home` 是会话启动时的目录，`now` 是它最近所在的目录：一般用前者（它可能只是进了子目录），
/// 换到同一个仓库的另一个工作树时用那边的根目录。进了子模块或嵌套的别的仓库不算换。
///
/// 命令经登录且交互式的 shell 启动，才有和 CLI 里一样的 `PATH`（同 `usage.rs`）。标准输入关闭即表示不要了：
/// 后台那一段把命令引出的整棵进程树停掉，2 秒后还在的强制结束。`ps` 只用 BusyBox 与 macOS 也有的写法。
fn checkScript(home: &str, now: &str, command: &str) -> String {
    let inner = format!("cd -- \"$CODA_CHECK_DIR\" || exit 126\nprintf '\\n{beginMarker}\\n'\nexec 2>&1\n{command}");
    format!(
        r#"D={home}
W={now}
top() {{ git -C "$1" rev-parse --show-toplevel 2>/dev/null; }}
repo() {{ (cd -- "$1" && G=$(git rev-parse --git-common-dir) && cd -- "$G" && pwd -P) 2>/dev/null; }}
T=$(top "$W")
R=$(repo "$W")
[ -n "$T" ] && [ -n "$R" ] && [ "$T" != "$(top "$D")" ] && [ "$R" = "$(repo "$D")" ] && D=$T
cd -- "$D" || exit 126
export CODA_CHECK_DIR="$PWD" CODA_CHECK={inner}
exec 3<&0
(
  S=${{SHELL:-/bin/sh}}
  case "${{S##*/}}" in
    csh|tcsh) exec /bin/sh -c "$CODA_CHECK" ;;
    sh|dash|ash) exec /bin/sh -l -c "$CODA_CHECK" ;;
  esac
  exec "$S" -l -i -c '/bin/sh -c "$CODA_CHECK"'
) </dev/null 3<&- &
P=$!
(
  cat <&3
  trap '' TERM
  T=$(ps -e -o pid=,ppid= || ps -o pid=,ppid=)
  A=$P
  N=$P
  while [ -n "$N" ]; do
    N=$(echo "$T" | while read -r p q; do for n in $N; do [ "$q" = "$n" ] && echo "$p"; done; done)
    A="$A $N"
  done
  kill $A
  sleep 2
  kill -9 $A
) >/dev/null 2>&1 &
W=$!
exec 3<&-
wait $P
C=$?
kill $W 2>/dev/null
printf '\n{endMarker} %s\n' "$C"
"#,
        home = cdTarget(home),
        now = cdTarget(now),
        inner = shellQuote(&inner),
    )
}
