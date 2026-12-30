# 共享画布（`@coda/canvas`）

[Work](../../modules/workbench/readme.md) 与 [Web](../../apps/web/readme.md) 共用的 Vue 画布。只通过公开子路径导入，应用负责工程、账号与节点装配。

- `/surface` 承载 Vue Flow、点阵、缩放、框选、吸附和连线。节点用 `node-*` 插槽提供，原生视口事件透传。`/canvasEmpty` 和 `/canvasControls` 装配空画布入口、工具栏、小地图与缩放菜单。
- [`/nodeCard`](src/nodeCard.vue) 提供标题编辑、编号、节点底板、缩放、进度和浮层，宿主通过插槽接入菜单、动作、内容与端口。`/nodePort` 和 `/nodeColors` 共用端口和手动配色界面。
- `/textContent` 显示文本预览和编辑入口。`/mediaEmpty`、`/mediaToolbar`、`/promptCard`、`/musicComposer` 提供媒体预览底板、素材工具栏和参数面板。`/modelPicker` 共用模型分组与名称，桌面端插入原有的详细选项。`/referenceList` 和 `/referenceTile` 支持参考素材排序和移除。
- `/musicEditor` 和 `/music` 处理音乐字段、模式与模型能力。`/videoSettings` 和 `/video` 共用参考素材匹配、首尾帧、时长与分辨率规则。`/imageSettings` 和 `/image` 共用图片分辨率与比例的面板和取舍规则。`/mediaPreview` 接收宿主提供的素材地址。
- `/host` 将连线、撤销重做、视口操作和页面隐藏保存交给当前画布宿主。使用同一份 Vue Flow 实例。
- `/mediaHost` 的 `createMediaClient` 绑定目录、提交和续查适配器，按实例拦截同编号并发操作。调用时传入宿主的取消信号。
- `/gallery` 是画布列表的瀑布流「排列」与幻灯片，`/gallerySwitch` 切换两者，`/galleryTypes` 提供条目、文案和展示方式的类型。宿主传入条目、文案和封面插槽，处理打开、新建、重命名、移除和右键菜单。外层须是定位容器，顶部留白取 `--windowInsetTop`。
- `/history` 保存最多 100 步结构变化。宿主成功恢复快照后才推进历史位置。
- `/shortcuts` 按画布契约匹配快捷键。应用判断当前焦点及允许执行的动作。
- `/selectionNodes` 处理分组、选区和拖放。`/layout` 处理尺寸检查、并发保护、取消与宿主批量编辑。独立的 `/arrangeCanvas` 负责全图布局，浏览器按需加载。

在仓库根目录运行 `bun run --cwd packages/canvas typecheck`。
