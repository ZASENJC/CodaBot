# 仓库工具

[文档地图](../docs/docMap.md) · [开发白皮书](../docs/developerWhitepaper.md) · [开发指南](../docs/development.md)

| 目录 | 职责 | 根目录命令 |
| --- | --- | --- |
| [workspace](./workspace/readme.md) | 代码导航、统一版本、插件及全仓工作区命令 | `bun run map`、`bun run version`、`bun run dev:plugins`、`bun run typecheck` |
| [updateServer](./updateServer/readme.md) | 本地更新文件下载与版本快照 | `bun run start:updateServer`、`bun run publish:update <产物目录>` |

桌面启动、打包、签名和发布入口见[桌面外壳](../apps/desktop/shell/readme.md#开发构建与更新)。跨端契约生成见[契约包](../packages/contracts/readme.md)。插件和脚手架见[插件目录](../plugins/readme.md)。
