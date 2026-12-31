# 工作区命令

[仓库工具](../readme.md) · [开发白皮书](../../docs/developerWhitepaper.md) · [交付细则](../../docs/rules/release.md)

从仓库根目录调用 [package.json](../../package.json) 中的命令。

| 入口 | 用途 |
| --- | --- |
| [featureMap.ts](./featureMap.ts) | `bun run map 关键词` 按[功能地图](../../docs/featureMap.md)定位入口，`bun run map --packages plugins` 查插件包 |
| [version.ts](./version.ts) | `bun run version` 查看版本与阶段，升版只写根清单，标签交给发布流程。变更规则见[分支与立项](../../docs/rules/release.md#分支与立项) |
| [runPluginWorkspace.ts](./runPluginWorkspace.ts) | `bun run dev:plugins` 构建开发产物，`bun run build:nodes`、`build:ext` 和 `build:teams` 分组构建，`bun run typecheck` 遍历工作区 |

包查询与 Linux 逐包执行通过 [workspaces.ts](./workspaces.ts) 读取根工作区中的独立目录和一层通配目录。插件产物与装配位置见[插件目录](../../plugins/readme.md)。
