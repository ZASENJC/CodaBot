import path from "node:path";
import express, { type ErrorRequestHandler } from "express";
import { z } from "zod";
import { error } from "@coda/server-kit/response";
import { createConcurrencyLimiter } from "@coda/server-kit/rateLimit";
import { http, requireAccount, reject } from "./auth";
import routes from "./router";

const app = express();
const limits = createConcurrencyLimiter();
app.disable("x-powered-by");
app.use((req, res, next) => {
  http.assertHost(req);
  res.set({
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "no-referrer",
    "Cross-Origin-Resource-Policy": "same-origin",
    "Content-Security-Policy": "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src blob:; frame-ancestors 'none'; base-uri 'none'; object-src 'none'",
  });
  next();
});
app.use("/api", (req, res, next) => {
  res.set("Cache-Control", "private, no-store");
  if (req.method === "POST") http.assertOrigin(req);
  else if (req.path !== "/cloud/auth/callback" && req.get("sec-fetch-site") === "cross-site") {
    reject(403, "访问来源无效");
  }
  next();
});
app.use("/api/media", requireAccount, (req, res, next) => {
  const release = limits.acquire(res.locals.session.sid, 12);
  res.once("close", release);
  next();
});
app.use("/api/media/generate", express.raw({ type: "multipart/form-data", limit: "26mb", inflate: false }));
app.use("/api/media/generate", express.json({ limit: "16mb", inflate: false }));
app.use("/api", express.json({ limit: "16kb", inflate: false }));
routes(app);
app.use("/api", (_req, res) => res.status(404).json(error("接口不存在", null, 404)));
const ui = path.resolve(import.meta.dirname, "../ui");
app.use("/assets", (req, res, next) => {
  res.vary("Accept-Encoding");
  if (process.env.CODA_WEB_GZIP === "1" && /^\/[\w.-]+\.(?:js|css)$/.test(req.path) && req.acceptsEncodings("gzip", "identity") === "gzip") {
    res.type(path.extname(req.path)).set("Content-Encoding", "gzip");
    req.url = req.path + ".gz";
  }
  next();
}, express.static(path.join(ui, "assets"), { immutable: true, maxAge: "1y", index: false }));
app.use(express.static(ui, { setHeaders: res => res.setHeader("Cache-Control", "no-cache") }));
const onError: ErrorRequestHandler = (cause, _req, res, next) => {
  if (res.headersSent) return next(cause);
  const status = cause instanceof z.ZodError ? 400 : Number(cause?.status) || 500;
  const message = status === 413 ? "请求过大，请减少参考素材"
    : status >= 500 ? "服务暂时不可用，请稍后查询"
    : cause instanceof z.ZodError || cause?.type ? "参数错误" : cause.message;
  res.status(status).json(error(message, null, status));
};
app.use(onError);
app.listen(3000, "0.0.0.0");
