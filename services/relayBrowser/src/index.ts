import { relative, resolve } from "node:path";
import { createApp } from "./app";

const startTime = Date.now();
const port = Number(process.env.CODA_SERVER_PORT || 3000);
if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("CODA_SERVER_PORT 必须是 1–65535 之间的整数");
// 源码位于 services/relayBrowser/src，生产构建位于 build/relayBrowser，均从文件位置定位根目录。
const fromSource = import.meta.path.endsWith(".ts");
const appDirectory = resolve(import.meta.dirname, fromSource ? "../../.." : "../..");
// 在服务目录执行 dev / start 时，相对配置沿用迁移前的基准，避免另开会话库和进程锁。
const cwd = process.cwd();
const dataPathBase = relative(cwd, resolve(appDirectory, "services", "relayBrowser")) === ""
  ? resolve(appDirectory, "apps", "relay", "browser")
  : cwd;
const app = await createApp({
  dataDirectory: resolve(dataPathBase, process.env.CODA_DATA_DIR ?? resolve(appDirectory, "data")),
  webRoot: resolve(appDirectory, "build/webWorkbench"),
}).catch(() => {
  console.error("浏览器接力服务启动失败");
  process.exit(1);
});
const server = app.listen(port, process.env.CODA_SERVER_HOST || "0.0.0.0", (error?: Error) => {
  if (error) throw error;
  console.log(`[浏览器接力服务启动成功]: http://localhost:${port}`);
  console.log(`[启动耗时]: ${(Date.now() - startTime).toFixed(2)}ms`);
});
// 反向代理复用上游长连接；Bun 默认 5 秒关闭空闲连接，代理恰好复用时会得到 EOF（POST/PUT 无法重试）。空闲保持须长于代理侧。
server.keepAliveTimeout = 120_000;
