# 桌面产品模块（`modules`）

[文档地图](../docs/docMap.md) · [开发白皮书](../docs/developerWhitepaper.md)

[桌面宿主](../apps/desktop/ui/readme.md)负责窗口、模块选择和能力注入。本目录存放各模块的页面、交互和独立构建入口。装配、签名与下载见[模块规则](../docs/rules/modules.md)，接口与后端归属见[模块边界](../docs/moduleBoundaries.md)。

| 前端包 | 公开入口 | 页面 | Rust 业务 |
| --- | --- | --- | --- |
| [Work](./workbench/readme.md) | `@coda/workbench`、`@coda/workbench/canvasShortcuts` | 首页、画布、文件与协作空间 | [codaWork](../crates/codaWork/readme.md) |
| [Harness](./harness/readme.md) | `@coda/harness` | 编程会话与终端 | [codaHarness](../crates/codaHarness/readme.md) |
| [Science](./science/readme.md) | `@coda/science` | 科研工程、文献与研讨 | [codaScience](../crates/codaScience/readme.md) |
| [News](./news/readme.md) | `@coda/news` | 资讯页与伴随抽屉 | [codaNews](../crates/codaNews/readme.md) |

在仓库根目录执行 `bun run map --packages modules` 查询包入口。单包构建和类型检查分别运行 `bun run --cwd modules/workbench build` 与 `bun run --cwd modules/workbench typecheck`，其他包替换目录名。

[自建协作空间](../services/workspace/readme.md)与[资讯聚合](../services/news/readme.md)按独立服务构建。跨端接口由[共享契约](../packages/contracts/readme.md)维护。
