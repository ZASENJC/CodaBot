# 对话展示（`@coda/bot-ui`）

[共享包](../readme.md) · [包清单](./package.json) · [开发白皮书](../../docs/developerWhitepaper.md)

通过[公开子路径](./package.json)取用对话展示组件与纯函数。会话请求、工具授权、输入法、文件读写和附件地址的获取与释放由宿主处理。协议与决策分别见[契约](../contracts/readme.md)和 [Bot 策略](../bot/readme.md)。

| 入口 | 运行边界 |
| --- | --- |
| [messageMarkdown](./src/messageMarkdown.vue) | 按消息维护流式分块缓存和引用定义，接收宿主提供的节点渲染器、预览开关与资源上下文。桌面[适配组件](../../apps/desktop/ui/src/components/messageMarkdown.vue)处理工作区路径、链接和图片访问权限 |
| [attachmentTile](./src/attachmentTile.vue) | 接收展示名、媒体类型与已取得的预览地址，向[附件宿主](../../apps/desktop/ui/src/components/agent/attachmentPreview.vue)发出预览、编辑、还原和移除事件 |
| [quoteList](./src/quoteList.vue)、[botReplyBubbles](./src/botReplyBubbles.ts)、[messageMotion](./src/messageMotion.ts) | 解析引用与气泡，处理虚拟列表滚动和动画。行高与引用展开状态由消息列表持有 |
| [composerLight](./src/composerLight.vue)、[contextUsage](./src/contextUsage.vue)、[pixelStatusIcon](./src/pixelStatusIcon.vue) | 呈现输入状态、上下文用量与等待动效。像素资源来自 [tokens](../tokens/readme.md) |
| [botTodoCard](./src/botTodoCard.vue)、[imageGenCard](./src/imageGenCard.vue) | 展示工具计划与图片生成进度，宿主提供工具结果和运行状态 |

在仓库根目录执行 `bun run --cwd packages/botUi typecheck`。共享范围见[平台设计](../../docs/platformLayoutDesign.md#3-共享到哪一层)。
