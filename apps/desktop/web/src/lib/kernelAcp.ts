import { harnessAcpApiBase } from "@coda/contracts/harnessAcp";
import { locale } from "@coda/i18n/vue";

// 本机内核的会话、状态与登录接口（`/api/harness/acp`）：Harness 会话页与两边共用的登录卡都经这里请求。
export type KernelRequestError = Error & { status: number; code: string };

export const kernelHeaders = () => ({ "x-coda-desktop": "1", "x-coda-workspace": "1", "Accept-Language": locale.value });

export function kernelError(status: number, code: string, message: string): KernelRequestError {
  return Object.assign(new Error(message), { status, code });
}

// 运行时失败信封为 `{ code: HTTP 状态, data: { code: 错误码 }, message }`：路由错误码在 `data.code`，顶层 `code` 是数字。
export function envelopeCode(result: unknown) {
  const envelope = result as { code?: unknown; data?: { code?: unknown } | null } | null;
  const code = envelope?.data?.code ?? envelope?.code;
  return typeof code === "string" ? code : "";
}

// 单次请求的客户端兜底超时：覆盖后端冷启动、模型目录拉取与 RPC 耗时，同时防止连接异常时界面无限转圈。
function timeoutMs(path: string): number {
  const clean = path.split("?", 1)[0] ?? "";
  if (clean === "/auth") return 330_000;
  // 冷启动可能串行等待初始化、目录、建线程与 turn/start，单轮合计可超过 110 秒。
  if (clean.endsWith("/prompt") || clean.endsWith("/action")) return 150_000;
  if (
    clean === "/status"
    || clean === "/sessions/list"
    || clean === "/sessions/create"
    || clean === "/sessions/open"
    || clean.endsWith("/fork")
  ) {
    return 90_000;
  }
  return 45_000;
}

export async function kernelRequest<T>(
  method: "GET" | "POST" | "PATCH" | "DELETE",
  path: string,
  body?: unknown,
  signal?: AbortSignal,
): Promise<T> {
  const headers: Record<string, string> = kernelHeaders();
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const timeoutSignal = AbortSignal.timeout(timeoutMs(path));
  const requestSignal = signal ? AbortSignal.any([signal, timeoutSignal]) : timeoutSignal;
  let response: Response;
  try {
    response = await fetch(`${harnessAcpApiBase}${path}`, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: requestSignal,
    });
  } catch (error) {
    if (signal?.aborted) throw error;
    if (timeoutSignal.aborted) throw kernelError(0, "TIMEOUT", "请求本机服务超时，请稍后重试");
    throw kernelError(0, "", "无法连接本机服务，请稍后重试");
  }
  const result = await response.json().catch(() => null) as { code?: unknown; data?: T; message?: unknown } | null;
  if (signal?.aborted) throw signal.reason;
  if (timeoutSignal.aborted) throw kernelError(0, "TIMEOUT", "请求本机服务超时，请稍后重试");
  if (!response.ok) {
    const message = typeof result?.message === "string" && result.message ? result.message : `ACP 请求失败（${response.status}）`;
    throw kernelError(response.status, envelopeCode(result), message);
  }
  return result?.data as T;
}
