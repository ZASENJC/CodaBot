# 浏览器接力与云端服务端

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。运行说明见[浏览器接力](../cloudRuntime.md)。

## 素材与工程

- 浏览器接力入口仅处理页面、账号、设置和接力票据。工程与素材遵循[存储细则](./storage.md#跨端接力)，接力入口不开放工作台、本地文件夹或素材上传接口。
- 浏览器和桌面均不得直传 S3，不为直传放宽 Bucket 策略或 CORS。
- B 站音频沿用[音乐来源直连规则](./identity.md#模型请求)。原有线上数据、服务和桶的操作权限见[生产部署](../../AGENTS.md#生产部署)。

## 浏览器接力与云端 Bun 服务端（`services/relayBrowser` 等）

- 云端服务端技术栈为 Bun、TypeScript、ESM、Express。
- **一个接口一个文件**：`services/relayBrowser/src/routes/**/*.ts` 中每个文件只注册一个方法与路径（文件内写 `"/"`），HTTP 方法由注册语句决定。路径由文件相对路径生成并加上 `/api` 前缀，`index.ts` 对应所在目录本身。`routes/` 下不放非路由文件。
- 中间件与响应格式复用 `@coda/server-kit`，不搭 controller / service 分层。
- 增删、移动接口文件后执行 `bun run --cwd services/relayBrowser routes`，不手改 `src/router.ts`。改动路径或方法前，先搜索并同步所有调用方。
- Node 内置模块用 `node:` 前缀，纯类型引用用 `import type`。代码使用双引号、分号、两空格缩进。
- 外部输入用 `validateFields` + Zod 校验，默认校验 body，query 和 params 需显式指定。
- 响应使用 `success` / `error` 包装成 `{ code, data, message }`，HTTP 状态码另用 `res.status()` 设置。普通异常交给统一错误处理，不吞掉写入失败。
