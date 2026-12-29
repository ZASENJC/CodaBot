# Vue 通用控件（`@coda/ui`）

[共享包](../readme.md) · [包清单](./package.json) · [开发白皮书](../../docs/developerWhitepaper.md)

[公开子路径](./package.json)按控件名导入。按钮、输入框、菜单、选择器、弹窗、反馈和动效由使用方单独加载，入口应用负责引入 [tokens.css](../tokens/src/tokens.css) 和提供 Vue 实例。样式通过 `@coda/ui/interaction` 复用交互状态层。

- [按钮](./src/actionButton.vue)与[开关](./src/toggleSwitch.vue)使用同一个[加载图标](./src/spinnerIcon.vue)。节点脚手架沿用 `nodeSpinner` 入口。
- [浮层](./src/floating.ts)管理当前页面的层级、定位和 Escape 顺序。桌面[适配入口](../../apps/desktop/ui/src/lib/floating.ts)接入协作窗口优先级、触摸判定和 Ctrl 单击行为。
- 桌面经既有宿主接口向产品包提供控件。接力选机页直接消费按钮和行内提示。账号、网络、工程及文件访问由调用方处理。

在仓库根目录执行 `bun run --cwd packages/ui typecheck`。界面与交互约定见[设计规范](../../docs/designSystem.md)。
