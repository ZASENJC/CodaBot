import type {
  AcpAuthResponse,
  AcpCreateSessionRequest,
  AcpListSessionsResponse,
  AcpPromptAttachment,
  AcpPromptResponse,
  AcpSessionDetail,
  AcpSetConfigRequest,
  AcpSetConfigResponse,
  AcpSettingsUpdateRequest,
  AcpStatusResponse,
  LocalAcpVendor,
  HarnessAccountQuota,
  KernelAction,
  KernelActionResult,
} from "@coda/contracts/harnessAcp";
import { useHost } from "../host";

// 外部 ACP 内核路由封装：路径相对 `/api/harness/acp`，请求头与信封由宿主 `acp` 桥处理。
// 每个专用内核和通用登记项各一套：所有请求（含事件流）都带查询参数 `vendor`，由后端选对应的中枢；路径已有查询参数时用 `&` 接上。
export function createAcpApi(vendor: LocalAcpVendor) {
  const withVendor = (path: string) => `${path}${path.includes("?") ? "&" : "?"}vendor=${vendor}`;
  const req = <T>(method: "GET" | "POST" | "PATCH" | "DELETE", path: string, body?: unknown, signal?: AbortSignal) =>
    useHost().acp.request<T>(method, withVendor(path), body, signal);
  const sessionPath = (sessionId: string, action: string) => `/sessions/${encodeURIComponent(sessionId)}/${action}`;

  return {
    fetchAcpStatus: (connect = true, signal?: AbortSignal) =>
      req<AcpStatusResponse>("GET", `/status?connect=${connect ? "1" : "0"}`, undefined, signal),

    fetchAcpUsage: (force = false, signal?: AbortSignal) =>
      req<HarnessAccountQuota>("GET", `/usage${force ? "?force=1" : ""}`, undefined, signal),

    updateAcpSettings: (patch: AcpSettingsUpdateRequest) =>
      req<AcpStatusResponse>("PATCH", "/settings", patch),

    triggerAcpAuth: (methodId: string) =>
      req<AcpAuthResponse>("POST", "/auth", { methodId }),

    logoutAcp: () =>
      req<AcpStatusResponse>("POST", "/logout", {}),

    listAcpSessions: (directory: string, limit?: number, signal?: AbortSignal) =>
      req<AcpListSessionsResponse>(
        "POST",
        "/sessions/list",
        limit === undefined ? { directory } : { directory, limit },
        signal,
      ),

    createAcpSession: (request: AcpCreateSessionRequest) =>
      req<AcpSessionDetail>("POST", "/sessions/create", request),

    openAcpSession: (directory: string, sessionId: string, mode: "load" | "resume" | "draft" = "load") =>
      req<AcpSessionDetail>("POST", "/sessions/open", { directory, sessionId, mode }),

    closeAcpSession: (sessionId: string) =>
      req<{ ok: true }>("POST", "/sessions/close", { sessionId }),

    setAcpConfigOption: (sessionId: string, change: AcpSetConfigRequest) =>
      req<AcpSetConfigResponse>("POST", sessionPath(sessionId, "config"), change),

    // 让后端重算该会话的模型目录（`dsh` / `codex` 的 Coda 模型随登录与供应商变化）；结果经 `acp.session.updated` 推回，不支持时返回 404。
    refreshAcpModels: (sessionId: string) =>
      req<{ ok: true }>("POST", sessionPath(sessionId, "models/refresh"), {}),

    // `continueFrom`：接着哪个旧 Coda 会话文件聊，后端据此附上整理过的旧对话。
    sendAcpPrompt: (sessionId: string, text: string, attachments: AcpPromptAttachment[], promptId: string, continueFrom?: string) =>
      req<AcpPromptResponse>("POST", sessionPath(sessionId, "prompt"), { text, attachments, promptId, continueFrom }),

    cancelAcpTurn: (sessionId: string) =>
      req<{ ok: true }>("POST", sessionPath(sessionId, "cancel"), {}),

    replyAcpPermission: (sessionId: string, requestId: string, optionId?: string, cancelled?: boolean) =>
      req<{ ok: true }>("POST", sessionPath(sessionId, "permission"), { requestId, optionId, cancelled }),

    replyAcpElicit: (sessionId: string, requestId: string, action: "accept" | "decline" | "cancel", content?: unknown) =>
      req<{ ok: true }>("POST", sessionPath(sessionId, "elicit"), { requestId, action, content }),

    kernelAction: (sessionId: string, body: KernelAction, signal?: AbortSignal) =>
      req<KernelActionResult>("POST", sessionPath(sessionId, "action"), body, signal),

    forkAcpSession: (sessionId: string) =>
      req<AcpSessionDetail>("POST", sessionPath(sessionId, "fork"), {}),

    streamAcpEvents: (onEvent: (event: unknown) => void, signal: AbortSignal) =>
      useHost().acp.stream(withVendor("/events"), onEvent, signal),
  };
}

export type AcpApi = ReturnType<typeof createAcpApi>;
