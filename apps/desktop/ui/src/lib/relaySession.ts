import axios from "axios";
import { createIdentityClient, type IdentityUser } from "@coda/identity/client";
import { isCloudRelay } from "./platform";

let user: IdentityUser | null = null;
let revision = 0;

export function sessionUser() {
  return user;
}

// axios.create 会复制默认适配器。接力页在业务模块求值前接管同源请求。
if (isCloudRelay) {
  const nativeFetch = globalThis.fetch.bind(globalThis);
  globalThis.fetch = Object.assign(async (input: Parameters<typeof fetch>[0], init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : input, location.href);
    if (url.origin !== location.origin || !url.pathname.startsWith("/api/")) return nativeFetch(input, init);
    const current = revision;
    const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
    if (user) headers.set("x-coda-user", user.id);
    const response = await nativeFetch(input, { credentials: "same-origin", cache: "no-store", ...init, headers });
    if (current !== revision) throw new DOMException("接力请求已过期", "AbortError");
    if (response.status === 401 || response.headers.get("x-coda-identity") === "mismatch") {
      // 离页可能被未保存文档拦下。只废弃旧响应，后续请求继续带原身份交给执行端校验。
      revision++;
      location.replace("/api/cloud/relay/exit");
      throw new DOMException("接力登录身份已变化", "AbortError");
    }
    return response;
  }, { preconnect: nativeFetch.preconnect }) as typeof fetch;
  axios.defaults.adapter = "fetch";
}

export async function bootRelaySession() {
  if (!isCloudRelay) return;
  const current = revision;
  try {
    user = await createIdentityClient(globalThis.fetch, "/api/desktop/account").me();
  } catch (cause) {
    if (current === revision) throw cause;
    // 等整页跳转完成，避免继续初始化已退出的电脑。
    await new Promise<void>(() => {});
  }
}
