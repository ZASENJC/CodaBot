# 跨平台、分支与桌面发布

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。命令与步骤见[开发指南](../development.md)。

## 构建与版本

- 桌面只使用 Tauri 2。Electrobun 用户需手动安装 Tauri 版。
- 开发与打包入口在 `apps/desktop/shell/scripts/`（`dev.ts`、`build.ts`、`packageTauri.ts`、`release.ts` 等），迁入 Rust 之前的约束见 [Rust 优先](./products.md#rust-优先)。
- 开发态由 Vite 提供前端热更新、Rust 宿主从源码 `cargo run` 启动。完整构建组装当前平台的 Tauri 应用，macOS 同时生成 DMG。
- 根 `appVersion.ts` 解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`），全仓唯一且递增。进入 Beta 即冻结功能。
- `apps/desktop/shell/tauri.conf.json` 定义基础配置，按 `CODA_APP_PRODUCT`（缺省 `"bot"`）汇总产品构建档：
  - Coda Bot 的系统包名为 `app.codabot.macos`、`app.codabot.windows`、`app.codabot.linux`，与原生 `app.codabot.ios` 同一命名方式。桌面使用 Cargo feature `product-bot`。
  - 独立桌面 App 在对应系统包名后追加 `.<product>`，以 `product-<product>` 特性裁剪（见[产品系列 §7.6](../productFamily.md#76-m6独立-app)）。
- 各 App 统一使用 SSO 公开原生客户端 `codaDesktop`，凭据按安装目录、bundle ID 与 vault profile 隔离。

## 分支与立项

代理在 `main`、立项分支与外部 PR 上的限制见[总纲](../../AGENTS.md#分支与发布)。

- **`main`** 是默认主分支与权威发布分支，只允许经本仓库 `dev` → `main` 的 PR、由代码所有者手动确认后以 merge commit 合入。
- **`dev`** 是日常开发分支，Windows、macOS、Linux 与原生 iOS 共用，不建长期平台分支或平台专属仓库。受规则集保护，禁止强推与删除。
- 本地开发代理与协作者的日常改动默认直接推送到 `dev`，独立功能走立项分支，外部贡献者的 PR 一律开向 `dev`（参与立项分支开发时开向该立项分支）。
- 启用 `protect-main`、`protect-dev`、`protect-plan` 和 `v*` 标签保护，限制仓库写权限。`v*` 标签仅允许仓库管理员创建，禁止删除或改指向。
- **立项分支** `plan/<小驼峰主题>` 的建立、设计先行、同步、分阶段合入与收尾，按[贡献指南「立项分支」](../../CONTRIBUTING.md#立项分支)执行，代理同样遵守。
- **进度登记**：总体进度写在设计文档开头的状态行，合入、验收或放弃时随同一改动更新，分期明细放在同一文档里。产品系列以 `docs/productFamily.md` 第 7 节状态表为准。`docs/docMap.md` 只登记入口，不写进度。
- 开 `dev` → `main` 的 PR 需要升版时，先在 `dev` 按指定阶段通过 `bun run version` 推进版本号并推送，再开 PR。

## 依赖与平台适配

- **依赖跨平台**：新依赖须能在 Windows x64、macOS arm64、Linux x64 上安装。不兼容时换跨平台依赖、用 `optionalDependencies` + `os` 字段按平台安装，或打补丁（`patchedDependencies`），不为单个平台维护另一份锁文件。
- **差异收口**，改到已有散落分支所在模块时顺带迁移：
  - 桌面外壳的平台差异收在 `apps/desktop/shell/src/` 对应的 Rust 平台实现，业务只调用平台接口。
  - 服务端与 packages 只在系统交互处判断平台，并收在所属模块的单个函数里，能共用的放 `@coda/file` 或 `@coda/server-kit`。
  - 前端只经 `@/lib/platform` 判断。
- **Windows 验证**：改动涉及平台分支、原生辅助程序、安装器、打包脚本或新依赖时，在 Windows x64 环境运行 `bun install --frozen-lockfile`、`bun run typecheck` 与 Windows 构建，如实报告结果。

## 更新和发布

### 更新链路

- 同一 R2 主源目录（`coda-updates/desktop`）内，Coda Bot 各平台读写 `stable-<平台>-<架构>-tauri-*` 前缀，独立 App 读写各自的 `stable-<product>-<平台>-<架构>-tauri-*` 前缀，互不兼容，也不覆盖 Coda Bot 文件与 GitHub `latest`。补丁基线同样按产品与平台读取。
- 发布可只选部分平台，未选平台的更新文件保持不动、直接跳过该版本。部分平台发布或独立 App 发布均不设为 GitHub latest，部分平台发布不同步 GitHub 备源。
- 更新信任根沿用 `apps/desktop/shell/updateKeys.json` 的官方默认公钥，构建期以 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` 配置。不得用运行时参数改写，也不另建 Tauri 或工作台用的信任根。
- `crates/codaCore` 的验证器沿用现行 Ed25519 信封与未压缩 tar 的 SHA-256。

### 自部署发布

构建入口、签名与产物见[发布与更新链路](../development.md#发布与更新链路)。

- 正式发布在 `dev` → `main` PR 经审查、由代码所有者手动合入后，由维护者在自有受控机器经 `apps/desktop/shell/scripts/selfBuild.ts` 与 `publishRelease.ts` 执行。不依赖 GitHub Actions 托管构建，也不在 GitHub 存放签名与发布密钥。
- 构建可由仓库管理员对指定提交提前触发，推送到 `dev` 不触发。提前构建须同时满足：
  - 合入前不得公开。
  - 不得向构建进程传入更新签名私钥与上传凭据。
  - 放行前须看过他人提交与推送的改动。
  - 合入后仅当 `main` 与该提交内容一致才可使用这批产物。
- 每个平台先完成实机启动检查（`smokeLaunch.ts` / `linuxSmoke.sh`）。线上清单已是更高版本时停止。
- 草稿 Release 带安装包与 `SHA256SUMS`，R2 传完才公开。latest 只给最高的全平台（桌面三端）正式版。
- GitHub Release 只带桌面安装包和 `SHA256SUMS`，不带终端程序。`stable-*` 更新文件与平台无关的 `workbench-<版本>.*`、`harness-<版本>.*`、`science-<版本>.*` 模块签名包只进 R2（每个版本只上传一次，先于平台清单）。

### 发布说明与贡献者

- 发布说明自动生成中英文并记录链入的 `codacli` 提交（独立 Harness 与 Science 不用它对话，不写），生成失败时照常发布并标记待补。
- 本版有仓库所有者以外的提交贡献者时，英文和中文说明分别列出 **Contributors** 和 **贡献者**，用 GitHub 的 `@用户名` 逐人致谢并说明提交数及可识别的改动范围。仅仓库所有者贡献时省略该节。
- 按本版发布区间的全部提交统计，包含分支原始提交、合并提交和 GitHub 识别的共同作者。每人每个提交只计一次。变更条目按[总纲](../../AGENTS.md#输出要求)筛选，单独核对署名，避免漏掉仅贡献文档的人。
- 以 GitHub 关联账号为准，排除自动化机器人。未关联账号时按提交短号致谢，遵守[公开仓库内容边界](../../AGENTS.md#公开仓库内容边界)。翻译失败时保留致谢，署名查询失败时标记待补，补写时按原版本区间重新核对。

## main 合入后的文档核对

每个 PR 合入 `main` 后，模型都要核对一次文档。此步骤补查遗漏，开发时仍须同步更新文档。

1. 按合并提交去重。比较它与第一父提交的实际差异，找出影响用户操作、接口、配置、模块边界或功能入口的变化。只读相关源码、目录说明、领域文档和索引。
2. 对照最新 `dev`。已同步或无影响时不改文件、不建空提交。若后续开发已改变行为，保留新说明，不能用旧版本覆盖。合入不代表已部署或通过实机验收。
3. 只在 `dev` 补齐确认的遗漏，核对命令、链接、锚点与源码，提交正文注明来源 PR、验证结果和限制。涉及强制规则须先走[规则变更审查](./review.md#规则变更)，不得借同步新增约束。不得直接写入 `main`、升版或触发发布。
4. 只有确认无需改动，或必要的文档补丁已提交并核实到达远端后，才标记该合并已处理。未完成的留待下次补查。
