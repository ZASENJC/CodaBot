# 视频生成节点（`@coda/node-video-generation`）

## 清单与标识

[清单来源](./vite.config.ts) · [同类插件](../readme.md) · [开发白皮书](../../../docs/developerWhitepaper.md#52-节点文件扩展团队与技能规范)

| 字段 | 值 |
| --- | --- |
| `schemaVersion` / `apiVersion` | `1` / `1` |
| `type` | `"node"` |
| `name` | `"videoGenerationNode"` |
| 包名 | `@coda/node-video-generation` |
| `displayName` | `"视频生成"` |
| `version` | `"0.0.1"`（取自 `package.json`） |
| `author` | `"Coda Bot"` |
| `repository` | `"https://github.com/ZASENJC/codabot"` |
| `license` | `"MIT"` |
| `environments` | `["desktop", "web"]` |
| 全局导出与构建产物 | `window.codaNodes.videoGenerationNode` / `build/nodes/videoGenerationNode.umd.js`（开发同步至 `data/nodes/`） |

## 功能职责

参数面板使用[共享提示词卡片](../../../packages/canvas/src/promptCard.vue)与[共享视频设置](../../../packages/canvas/src/videoSettings.vue)。面板、节点工具与 Web 使用[同一套参考和规格规则](../../../packages/canvas/src/video.ts)。

根据提示词与参考素材（文本、图片、视频、音频）调用视频模型生成视频，支持模型声明的文生视频、单图、首尾帧及多模态参考模式，并支持播放、把当前帧/首帧/尾帧截取为图片节点或创建逐帧拉片节点。

## 接口与能力

1. **连接端口（`handles`）**：
   - `in`（`target`，`["IMAGE", "VIDEO", "AUDIO", "STRING"]`）：接收图片、视频、音频和文本参考输入。
   - `video`（`source`，`"VIDEO"`）：输出生成的视频 `{ url, mimeType }`。
2. **注册的节点函数（`nodeTools.register`）**：
   - `getConfig`：读取当前配置、可选视频模型能力及适配当前引用的模式与 `durationResolutionMap`。
   - `setConfig` 可修改 `modelId`、`duration`、`resolution`、`ratio`、`mode` 或 `generateAudio`。切换模型时若省略模式，先按当前素材匹配模式，再校验时长与分辨率。要求素材的自适应比例在断开最后一份媒体引用时清除。
   - `setPrompt`：修改视频生成提示词（支持 `{{ref 1}}` 等参考标记）。
   - `generateVideo`：启动后台视频生成。
   - `getGenerationStatus`、`cancelGeneration`：由 `@coda/node-shared` 的 `useNodeGeneration` 统一注册，用于查询生成状态或请求停止。

## 配置规则

- `configRules: []`：本节点无独立插件配置表单，视频模型由宿主媒体服务提供。

## 运行环境与边界

- `environments` 声明为 `["desktop", "web"]`。桌面工作台加载该插件，`"web"` 保留清单兼容。
- 播放器与操作栏复用 `@coda/node-video/videoPlayer` 与 `@coda/node-video/videoActions`；视频画面截帧需启用 `imageNode` 插件。
- 视频模型来自当前账号网关目录与「设置 → 模型供应商」中已启用的自定义供应商（见 [媒体兼容层规范](../../../docs/mediaCompatibilityLayer.md)）；列表为空时提示登录账号或添加自定义供应商。

## 构建与开发

在仓库根目录执行：

```sh
bun run --cwd plugins/nodes/videoGenerationNode typecheck
bun run --cwd plugins/nodes/videoGenerationNode build
```

执行 `bun run --cwd plugins/nodes/videoGenerationNode dev` 或设置 `NODE_ENV=dev` 构建会自动同步至 `data/nodes/videoGenerationNode.umd.js`。

## 仓库与许可

- `repository`：`https://github.com/ZASENJC/codabot`
- `license`：`MIT`
