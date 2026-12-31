# Coda Bot 官网（`@coda/site`）

[应用目录](../readme.md) · [包清单](./package.json) · [开发白皮书](../../docs/developerWhitepaper.md)

`https://codabot.app` 的官网。页面是静态资源（Bun 打包，没有运行时依赖），部署为 Cloudflare Worker：Worker 处理首页语言分流与下载相关的两个路径，其余请求直接由 Assets 返回。视觉依据是 [设计规范](../../docs/designSystem.md) §11.9。

中英文首页在宽屏首屏用两张浮卡展示从会议记录到待办表的过程，提供 Coda、Work、Harness、Science、News 的界面预览。对话和画布可以交互演示。网页入口暂未开放，iOS 与 iPadOS 26 及以上仅提供源码构建入口。

首页按首屏、产品、对话、画布、权限、下载、常见问题和交流群分为八屏。每屏至少填满固定导航下方的可视高度，交流群与页脚共用最后一屏。内容较长或展开说明时可在屏内继续阅读。触摸和键盘沿用浏览器原生滚动吸附，滚轮在分区边界按同向累计距离翻页。

```sh
bun run dev        # Wrangler 预览，R2 使用远程绑定，需先核对授权环境
bun run build      # 输出到 dist/
bun run typecheck  # 需要先在仓库根目录 bun install
```

构建根和监听路径见[服务目录](../../services/readme.md#边缘-cloudflare-worker-统一约定)。远程资源的访问遵循[生产服务边界](../../AGENTS.md#生产部署)。

## 结构

| 位置 | 内容 |
| --- | --- |
| `src/index.html`、`src/en/index.html`、`src/404.html`、`src/en/404.html` | 中英文页面。所有文案都在这里和 `src/scripts/scenarios.ts`、`chat.ts`、`downloads.ts` |
| `src/worker.ts` | 根路径语言分流（Cookie `codaLang` 优先，其次按 `Accept-Language` 将非中文访客 302 到 `/en/`，爬虫保持 `200` 中文页）与下载接口：`GET /api/latest` 返回各平台最新安装包，`GET /download/<平台>` 302 到 `dl.codabot.app` 上的最新安装包 |
| `src/styles/` | `main.css` 引入 `@coda/tokens`，`tokens.css` 保留官网展示档。原生单选控件切换预览，桌面截图复用 [README 资源](../../docs/assets/readme/)，Coda 取合成图左侧桌面窗口 |
| `src/scripts/` | `locale.ts` 语言识别与切换记忆，`downloads.ts` 填入版本和排序，`chat.ts` 对话演示，`canvas.ts` 横向或纵向画布连线与播放，`main.ts` 导航、滚轮翻页、预览放大、分区转场、复制和初始化，`motion.ts` 动效 token 与减弱动效，`notFound.ts` 404 页语言适配 |
| `src/images/iosLight.webp`、`iosDark.webp` | 原生 iPhone 模拟器的 Coda 开场截图，随系统外观切换。宽屏与桌面并排展示，手机上单独展示 iOS |
| `src/images/moduleLogos/` | 复制自桌面端 `assets/moduleLogos/` 的浅色与深色产品标志 |
| `src/logoMark.svg`、`favicon.svg`、`appleTouchIcon.png` | 品牌标志，复制自 `brand/logo/`，`logoMark.svg` 使用白色剖影和黑色线条。宽屏首屏由 `main.ts` 的 `initHero` 采样为字符画。指针附近渐显原色线稿，移出恢复字符画。减弱动效时即时切换。宽度不超过 900px、主指针为粗指针或无法悬停时收起首屏大图及两张浮卡。品牌换图时一并替换 |
| `src/images/avatars/` | Coda 形象头像，复制自 `apps/desktop/ui/src/assets/codaAvatar.svg` 与 `assets/avatars/`；眼睛位置写在 `index.html` 里，取自 `components/bot/avatarFaces.ts`。产品换头像时一并同步 |
| `src/images/qqGroupQr.svg` | QQ 交流群二维码，内容是加群链接 `https://qm.qq.com/q/mMk1tXZAcw`（从产品里的 `qqCommunity.png` 解码后重新生成，不带旧品牌）。群号 1131025199 |
| `src/images/sample*.webp` | 画布示例图，AI 生成的示意，不是产品产物 |
| `public/` | 原样复制到站点根目录：`_headers`、`robots.txt`、`sitemap.xml`、`favicon.ico` 与 `ogImage.png`（复制自 `brand/logo/web/`）、`thirdPartyNotices.txt`（UTF-8 带 BOM，`_headers` 为该路径声明字符集） |

`www.codabot.app` 与根域名提供相同内容，页面声明根域名为 canonical。

## 下载链路

页面不写死版本号。Worker 绑定桌面更新主源 R2 桶 `coda-updates`（只读），每次请求现读：

- **Mac、Windows、Linux**：优先读 `desktop/stable-<平台>-<架构>-tauri-update.json` 的版本（尚未发布 Tauri 版的平台回退读旧清单 `desktop/stable-<平台>-<架构>-update.json`），再按 `apps/desktop/shell/scripts/releaseShared.ts` 的安装包命名拼出文件名。
- Mac 优先读取版本化 DMG，旧版回退固定文件名。Linux 的 `product=work|harness|science` 只查相应独立产品的更新清单与安装包。
- **Linux 格式**：`/download/linuxX64` 保持默认 DEB；`?format=rpm`、`?format=flatpak` 指向同版本对应格式，只接受 `deb`、`rpm`、`flatpak`。`/api/latest` 的 `platforms.linuxX64.formats` 只列桶中实际存在的格式，下载区按此显示额外按钮；旧版本只有 DEB 时不会显示 RPM/Flatpak 下载按钮。
- 安装包必须真的在桶里才给出；某平台没有时接口不含该平台，页面显示“暂未发布”并藏起按钮。
- 页面拿不到 `/api/latest` 时，按钮仍指向 `/download/<平台>`，由 Worker 当场重定向。

`publishRelease.ts` 发布后官网自动指向新版本（`/api/latest` 经 Workers Cache API 与 `Cache-Control` 边缘缓存 60 秒并支持 `stale-while-revalidate=300`），不需要重新部署官网。Worker 配置显式启用 Observability（Logs + Traces）、`limits.cpu_ms: 10000` 并关闭 `workers_dev` 与 `preview_urls`。改变安装包命名或新增平台时，同步 `src/worker.ts` 的平台表。

## 改内容时

- 页面面向不懂技术的用户：用“积木”“工作区”这类日常说法，不写 MCP、底层协议和内部模块名。
- 产品能力以 `docs/botMode.md` 与 `README.md` 为准，只写已实现的。平台状态不得写得比 README 更乐观，系统版本要求只写验证过的。
- 下载区提供各平台安装说明与发布校验文件入口。iOS 与 iPadOS 提供源码入口。
- 工具行与授权卡的文案对齐 `botToolLabels.ts` 和 `packages/bot` 的 `reviewToolCall`，产品改了这边跟着改。
- 改 token 时按规范 §15.1 / §15.5 修改 `@coda/tokens`，官网专有 token 改 `src/styles/tokens.css`。
