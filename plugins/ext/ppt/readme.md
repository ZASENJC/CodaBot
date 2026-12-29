# `ext-ppt`（PPT 演示文稿扩展）

## 清单与标识

[清单来源](./src/metadata.ts) · [同类插件](../readme.md) · [开发白皮书](../../../docs/developerWhitepaper.md#52-节点文件扩展团队与技能规范)

- 扩展 ID：`ext-ppt`
- 工作区包名：`@coda/ext-ppt`
- 版本和许可见 [package.json](./package.json)
- 资源类型：`file`
- 关联后缀：`pptx`、`pptm`、`ppsx`、`ppsm`、`potx`、`ppt`、`pps`、`pot`、`odp`
- 构建产物：`build/ext/ext-ppt.umd.js`

## 功能职责

作为 Coda for Work 文件面板（Dockview）的薄扩展壳，挂载 `@coda/doc-editors/ppt` 提供的原生 PPT 编辑器（加载失败时优雅降级至 `@coda/doc-editors/viewer` 的 `pptViewer`），支持左侧 Rust 缩略图拖拽重排、中央等比交互式矢量画布（187 种 ECMA-376 预设形状、8 向缩放与旋转手柄、多选框选与吸附对齐线、就地富文本与表格编辑、图片裁剪与替换）、右侧属性栏、底部 IME 安全演讲者备注栏、全屏激光笔放映、导出 `.pdf`/`.pptx` 及局部写回原样保留原生动画、切换与 SmartArt。

## 接口与能力

- 仅接收宿主注入的 `ExtContext`，不直接访问文件系统或导入 `apps/*`。
- 通过宿主暴露的 `@coda/doc-editors`（`window.codaDocEditorsHost`）按需加载 `loadDocPpt().pptEditor`，传输层复用宿主的 `DocHost`（`/api/docs/*`）。

## 配置规则

- `defaultSidebarOpen`（开关，默认 `true`）：打开 PPT 文档时默认展开左侧幻灯片缩略图栏。

## 运行环境与边界

- `environments: ["desktop"]`，由桌面工作台加载。
- 旧版二进制 `.ppt`/`.pps`/`.pot` 与 `.odp` 以只读大纲打开，支持一键升级导出为可编辑 `.pptx` 副本；`.potx` 模板默认不自动覆写原模板，可按模板新建 `.pptx` 副本。

## 构建与开发

```sh
bun run --cwd plugins/ext/ppt typecheck
bun run --cwd plugins/ext/ppt build
```

## 仓库与许可

- 仓库：`https://github.com/ZASENJC/codabot`
- 许可：MIT
