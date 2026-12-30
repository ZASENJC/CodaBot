import type { Account } from "./types";

export class ApiError extends Error {
  constructor(message: string, readonly status: number) {
    super(message);
  }
}

export async function request(path: string, account?: Account | null, body?: unknown, signal?: AbortSignal) {
  const binary = body instanceof FormData || body instanceof Blob;
  const timeout = AbortSignal.timeout(binary ? 300000 : path === "media/asset" ? 150000 : 45000);
  const response = await fetch("/api/" + path, {
    method: body === undefined ? "GET" : "POST",
    headers: {
      ...(body === undefined || binary ? {} : { "Content-Type": "application/json" }),
      ...(account ? { "x-coda-tenant": account.tenant, "x-coda-user": account.id } : {}),
    },
    body: binary ? body : JSON.stringify(body),
    signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
    redirect: "error",
  });
  if (!response.ok) {
    if (account && (response.status === 401 || response.headers.has("x-coda-identity"))) {
      window.dispatchEvent(new Event("identityChanged"));
    }
    const result = await response.json().catch(() => null);
    throw new ApiError(result?.message || "请求失败，请稍后再试", response.status);
  }
  return response;
}

export async function api<T>(path: string, account?: Account | null, body?: unknown, signal?: AbortSignal): Promise<T> {
  const response = await request(path, account, body, signal);
  return (await response.json()).data;
}
