import express from "express";
import { resolve } from "node:path";
import type { Request, Response, NextFunction } from "express";
import { errorFromCause } from "@coda/server-kit/response";
import { languageRequest } from "@coda/server-kit/i18n";
import { initialize } from "./runtime";
import routes from "./router";

export async function createApp({ dataDirectory, webRoot }: { dataDirectory: string; webRoot: string }) {
  const app = express();
  const runtime = await initialize(resolve(dataDirectory));
  app.locals.relayRuntime = runtime;
  app.use(languageRequest);
  app.use("/api", runtime.middleware);
  app.use(express.json({ limit: "1mb" }));
  routes(app);
  // 旧轻量页面注册过 Service Worker：返回自我注销脚本，清掉旧缓存后浏览器回到线上 Web 工作台。
  app.get("/cloudServiceWorker.js", (_req, res) => {
    res.set("Cache-Control", "no-store").type("text/javascript")
      .send("self.addEventListener('install',()=>self.skipWaiting());self.addEventListener('activate',e=>e.waitUntil(caches.keys().then(k=>Promise.all(k.map(n=>caches.delete(n)))).then(()=>self.registration.unregister()).then(()=>self.clients.matchAll()).then(c=>c.forEach(x=>x.navigate(x.url)))));");
  });
  // 线上只提供 Web 工作台构建产物；页面使用 hash 路由，入口只有根路径。
  app.use("/assets", express.static(resolve(webRoot, "assets"), { dotfiles: "deny", immutable: true, maxAge: "1y" }));
  app.get("/", (req, res, next) => {
    res.set("Cache-Control", "no-store");
    if (req.query.relay !== undefined) return void res.redirect(302, "/");
    // 工作树等绝对路径可能包含点号目录段，仅对已知入口文件放开 dotfiles，静态目录仍为 deny。
    res.sendFile(resolve(webRoot, "index.html"), { dotfiles: "allow" }, cause => { if (cause) next(cause); });
  });
  app.use(express.static(webRoot, { dotfiles: "deny", index: false }));
  app.use((cause: unknown, req: Request, res: Response, next: NextFunction) => {
    if (res.headersSent) return next(cause);
    const body = errorFromCause(cause);
    if (body.code >= 500) {
      console.error("浏览器接力请求失败", req.method, req.path, body.code);
      body.message = "服务暂时不可用，请稍后再试";
      body.data = null;
    }
    res.status(body.code).json(body);
  });
  return app;
}
