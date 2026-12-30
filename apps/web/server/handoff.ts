import { PassThrough } from "node:stream";
import { once } from "node:events";
import { pipeline } from "node:stream/promises";
import { setTimeout as delay } from "node:timers/promises";
import type { RequestHandler, Response } from "express";
import { createOidcRandom } from "@coda/identity/oidc";
import { identityTokenHash } from "@coda/identity/service";
import { reject, type Session } from "./auth";

// 把浏览器里的画布交给同一用户的本地 Coda。网页上传的分块直接写进桌面的下载响应，不落盘，也不留存内容。
export const partSize = 4 * 1024 * 1024;
const sizeLimit = 512 * 1024 * 1024;
const transferLimit = 32;
// 等待用户在桌面确认的时间，以及开始传输后相邻两块的最长间隔。
const waitLimit = 10 * 60000;
const idleLimit = 60000;

type Handoff = {
  session: Session;
  body: PassThrough;
  // 桌面开始下载时完成。
  opened: PromiseWithResolvers<void>;
  sending?: Promise<void>;
  next: number;
  size: number;
  waiting: number;
  seen: number;
  timer?: ReturnType<typeof setTimeout>;
  closed: AbortController;
};
const handoffs = new Map<string, Handoff>();

function find(ticket: string) {
  const item = handoffs.get(identityTokenHash(ticket));
  if (!item) reject(404, "交接已失效，请在网页重新打开");
  return item;
}

function own(session: Session, ticket: string) {
  const item = find(ticket);
  if (item.session !== session) reject(404, "交接已失效，请在网页重新打开");
  return item;
}

function limit(item: Handoff, milliseconds: number) {
  clearTimeout(item.timer);
  item.timer = setTimeout(() => item.closed.abort(), milliseconds);
  item.timer.unref();
}

// 同一会话只保留最近一次交接，旧链接随即失效。
export function create(session: Session) {
  for (const item of handoffs.values()) if (item.session === session) item.closed.abort();
  if (handoffs.size >= 1024) reject(429, "使用的人较多，请稍后再试");
  const ticket = createOidcRandom();
  const key = identityTokenHash(ticket);
  const item: Handoff = {
    session, body: new PassThrough(), opened: Promise.withResolvers(), next: 0, size: 0,
    waiting: 0, seen: Date.now(), closed: new AbortController(),
  };
  handoffs.set(key, item);
  // 中断时销毁数据流，桌面收到的是连接错误，不会把半个压缩包当成完整文件。
  item.body.on("error", () => {});
  item.closed.signal.addEventListener("abort", () => {
    handoffs.delete(key);
    clearTimeout(item.timer);
    item.body.destroy(new Error("交接已中断"));
  }, { once: true });
  session.lifetime.signal.addEventListener("abort", () => item.closed.abort(), { once: true, signal: item.closed.signal });
  limit(item, waitLimit);
  return { ticket, partSize };
}

// 网页在这里等桌面开始下载，每次最多挂起 25 秒。
export async function wait(session: Session, ticket: string, res: Response) {
  const item = own(session, ticket);
  const gone = new AbortController();
  const stop = AbortSignal.any([gone.signal, item.closed.signal]);
  res.once("close", () => gone.abort());
  item.waiting++;
  try {
    await Promise.race([item.opened.promise, delay(25000, undefined, { signal: stop }).catch(() => {})]);
  } finally {
    item.waiting--;
    item.seen = Date.now();
    gone.abort();
  }
  return { ready: !!item.sending };
}

// 桌面凭一次性票据下载，不带登录会话。
export async function download(ticket: string, res: Response) {
  const item = find(ticket);
  if (item.sending) reject(409, "这份画布已经在传输");
  if (!item.waiting && Date.now() - item.seen > 10000) reject(410, "网页已关闭，请重新打开");
  if ([...handoffs.values()].filter(other => other.sending).length >= transferLimit) reject(503, "使用的人较多，请稍后再试");
  limit(item, idleLimit);
  // 反向代理不缓存响应，分块随到随发。
  res.set({ "Content-Type": "application/zip", "X-Accel-Buffering": "no" });
  res.flushHeaders();
  item.sending = pipeline(item.body, res);
  item.opened.resolve();
  try { await item.sending; }
  catch { /* 桌面取消、断线或网页中止，两端各自提示。 */ }
  finally { item.closed.abort(); }
}

// 网页中途关闭、断线或分块出错时立刻结束桌面的下载，不让它等到间隔超时。
export const watchPart: RequestHandler = (req, res, next) => {
  const item = own(res.locals.session, String(req.query.ticket));
  res.once("close", () => { if (!res.writableFinished || res.statusCode !== 200) item.closed.abort(); });
  next();
};

export async function part(session: Session, ticket: string, index: number, last: boolean, data: Buffer) {
  const item = own(session, ticket);
  if (!item.sending || index !== item.next) reject(409, "交接顺序不一致，请重新打开");
  item.next++;
  item.size += data.length;
  if (item.size > sizeLimit) reject(413, "画布素材超过 512 MB");
  limit(item, idleLimit);
  try {
    if (!item.body.write(data)) await once(item.body, "drain", { signal: item.closed.signal });
    if (last) {
      item.body.end();
      await item.sending;
    }
  } catch {
    reject(409, "本地 Coda 已断开");
  }
}
