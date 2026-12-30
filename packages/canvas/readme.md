# 共享画布（`@coda/canvas`）

[Work](../../modules/workbench/readme.md) 与 [Web](../../apps/web/readme.md) 共用的 Vue 画布。只通过公开子路径导入，应用负责工程、账号与节点装配。

- `/surface` 承载 Vue Flow、点阵、缩放、框选、吸附和连线。节点用 `node-*` 插槽提供，原生视口事件透传。
- `/musicEditor` 和 `/music` 处理音乐字段、模式与模型能力。`/videoSettings` 和 `/video` 共用参考素材匹配、首尾帧、时长与分辨率规则。`/mediaPreview` 接收宿主提供的素材地址。
- `/history` 保存最多 100 步结构变化。宿主成功恢复快照后才推进历史位置。
- `/shortcuts` 按画布契约匹配快捷键。应用判断当前焦点及允许执行的动作。
- `/selectionNodes` 处理分组、选区和拖放。独立的 `/arrangeCanvas` 负责全图布局，浏览器按需加载。

在仓库根目录运行 `bun run --cwd packages/canvas typecheck`。
