# Harness 远端助手

[Harness 后端](../readme.md) · [开发白皮书](../../../docs/developerWhitepaper.md) · [助手授权规则](../../../docs/rules/harness.md#可选远端助手)

[Cargo 包](./Cargo.toml) `coda-harness-agent` 生成 Linux 程序 `codaHarnessAgent`。它是根工作区的独立成员。桌面端负责连接和授权，远端助手随 SSH 通道退出。

## 入口与调用路径

| 场景 | 实现 |
| --- | --- |
| 启动与握手 | [桌面启动适配](../src/remote/helper/deploy.rs)经 SSH `exec` 运行程序。[主入口](./src/main.rs)处理 `hello` 和操作分派，[wire.rs](./src/wire.rs)负责 JSON 行与二进制载荷 |
| 镜像同步 | [路径校验](./src/paths.rs)和[忽略规则](./src/rules.rs)限定目录范围。[列举](./src/list.rs)、[摘要和分块读取](./src/digest.rs)、[写入与回收](./src/write.rs)分别处理数据 |
| 变更通知 | [watch.rs](./src/watch.rs)使用 Linux inotify，向桌面报告变更、重新扫描或降级 |
| 远程联调 | [link.rs](./src/link.rs)管理会话的 Unix 套接字并核对进程 UID。[客户端入口](./src/client.rs)处理 `link` 子命令，[mcp.rs](./src/mcp.rs)处理 stdio MCP |

从仓库根目录运行 `bun run map --crates coda-harness-agent` 查依赖。在 Linux 上用 `cargo check --locked -p coda-harness-agent` 检查本包。[打包入口](../../../apps/desktop/shell/scripts/packHarnessAgent.ts)使用 `agent` 构建档，目标为 Linux x86_64 和 aarch64 musl。桌面端的[产物校验](../src/remote/helper/artifact.rs)和[联调协议](../../../docs/harnessRemoteLinkDesign.md)分别说明安装与运行边界。
