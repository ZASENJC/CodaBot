import { computed, ref, shallowRef } from "vue";
import { matchAppShortcut } from "@/lib/appShortcuts";
import { recordBrowserFrame, syncBrowserSessionSnapshot } from "./browserState";
import type { BrowserControl, BrowserInput, BrowserPoint, BrowserSessionState, BrowserStreamEvent } from "./browserTypes";

export function isBrowserTool(tool: { name: string }) {
  return tool.name === "browser";
}

export function parseBrowserControl(value: unknown): BrowserControl | undefined {
  return value === "agent" || value === "human" ? value : undefined;
}

export type ParsedBrowserToolSession = Pick<BrowserSessionState, "browserSessionId"> & Partial<Omit<BrowserSessionState, "browserSessionId">>;

const resultFields = ["details", "structuredContent", "structured_content", "result", "content", "text", "output"] as const;

type BrowserUsage = {
  requests: number;
  reported: number;
  input?: number;
  output?: number;
  cacheRead?: number;
  cacheWrite?: number;
};

// 首次打开失败也可能已有模型用量，计量回执不依赖 browserSessionId。
export function parseBrowserUsage(raw: unknown, depth = 0): BrowserUsage | undefined {
  if (depth > 8 || !raw) return;
  if (typeof raw === "string") {
    if (!raw.includes("browserUsage")) return;
    try {
      return parseBrowserUsage(JSON.parse(raw), depth + 1);
    } catch {
      return;
    }
  }
  if (Array.isArray(raw)) {
    for (const part of raw) {
      const hit = parseBrowserUsage(part, depth + 1);
      if (hit) return hit;
    }
    return;
  }
  if (typeof raw !== "object") return;
  const record = raw as Record<string, unknown>;
  if (record.delegated === true && typeof record.taskStatus === "string"
      && record.browserUsage && typeof record.browserUsage === "object") {
    const usage = record.browserUsage as BrowserUsage;
    const valid = (n: unknown) => typeof n === "number" && Number.isSafeInteger(n) && n >= 0;
    if (!valid(usage.requests) || !valid(usage.reported) || usage.reported > usage.requests) return;
    if (!usage.reported) return { requests: usage.requests, reported: 0 };
    if ([usage.input, usage.output, usage.cacheRead, usage.cacheWrite].every(valid)) return usage;
    return;
  }
  for (const key of resultFields) {
    const hit = parseBrowserUsage(record[key], depth + 1);
    if (hit) return hit;
  }
}

function toParsedBrowserSession(record: Record<string, unknown>): ParsedBrowserToolSession | undefined {
  if (typeof record.browserSessionId !== "string" || !record.browserSessionId.trim()) return;
  if (record.status !== "running" && record.status !== "closed") return;
  const parsed: ParsedBrowserToolSession = {
    browserSessionId: record.browserSessionId.trim(),
    status: record.status,
  };
  if (typeof record.tabId === "string") parsed.tabId = record.tabId;
  if (typeof record.title === "string") parsed.title = record.title;
  if (typeof record.url === "string") parsed.url = record.url;
  if (typeof record.canGoBack === "boolean") parsed.canGoBack = record.canGoBack;
  if (typeof record.canGoForward === "boolean") parsed.canGoForward = record.canGoForward;
  if (record.attention === "sensitiveInput") parsed.attention = "sensitiveInput";
  const control = parseBrowserControl(record.control);
  if (control) parsed.control = control;
  return parsed;
}

/** 从工具输出中提取受控浏览器会话状态（兼容首行 JSON、多行 JSON 及 MCP `details`/`structuredContent`/`content[].text` 包裹）。 */
export function parseBrowserToolSession(raw: unknown, depth = 0): ParsedBrowserToolSession | undefined {
  if (depth > 4 || raw === null || raw === undefined) return;
  if (typeof raw === "string") {
    const trimmed = raw.trim();
    if (!trimmed || !trimmed.includes("browserSessionId")) return;
    const firstLine = trimmed.split("\n", 1)[0]!;
    const candidates = firstLine === trimmed ? [trimmed] : [firstLine, trimmed];
    for (const candidate of candidates) {
      try {
        const hit = parseBrowserToolSession(JSON.parse(candidate), depth + 1);
        if (hit) return hit;
      } catch { /* 尝试下一候选 */ }
    }
    const start = trimmed.indexOf("{");
    const end = trimmed.lastIndexOf("}");
    if (start >= 0 && end > start) {
      try {
        const hit = parseBrowserToolSession(JSON.parse(trimmed.slice(start, end + 1)), depth + 1);
        if (hit) return hit;
      } catch { /* 忽略非完整 JSON 片段 */ }
    }
    const idMatch = /"browserSessionId"\s*:\s*"([^"]+)"/.exec(trimmed);
    if (idMatch?.[1]?.trim()) {
      return {
        browserSessionId: idMatch[1].trim(),
        status: /"status"\s*:\s*"closed"/.test(trimmed) ? "closed" : "running",
      };
    }
    return;
  }
  if (Array.isArray(raw)) {
    for (const item of raw) {
      const hit = parseBrowserToolSession(item, depth + 1);
      if (hit) return hit;
    }
    return;
  }
  if (typeof raw === "object") {
    const record = raw as Record<string, unknown>;
    const direct = toParsedBrowserSession(record);
    if (direct) return direct;
    for (const key of resultFields) {
      if (record[key] !== undefined) {
        const hit = parseBrowserToolSession(record[key], depth + 1);
        if (hit) return hit;
      }
    }
  }
  return;
}

export function isValidBrowserSessionState(state: unknown, sessionId: string): state is BrowserSessionState {
  if (!state || typeof state !== "object") return false;
  const record = state as Record<string, unknown>;
  return record.browserSessionId === sessionId
    && typeof record.tabId === "string"
    && typeof record.url === "string"
    && typeof record.title === "string"
    && (record.status === "running" || record.status === "closed")
    && (record.control === undefined || Boolean(parseBrowserControl(record.control)));
}

export type BrowserViewerStatus = "waiting" | "connecting" | "live" | "paused" | "ended" | "error";
export type BrowserViewerScope = { directory: string } | { toolSessionId: string };
export type BrowserInputTarget = { sessionId: string; tabId?: string; directory?: string; toolSessionId?: string };

type WheelInput = Extract<BrowserInput, { type: "wheel" }>;

function wheelDelta(value: number) {
  return Math.max(-10000, Math.min(10000, value));
}

// 只合并同一落点、同一视口、相同修饰键的相邻滚动，不跨过按键、点击和切页。
function mergeWheel(previous: WheelInput, next: WheelInput): boolean {
  if (previous.x !== next.x || previous.y !== next.y
      || previous.frameWidth !== next.frameWidth || previous.frameHeight !== next.frameHeight
      || previous.modifiers?.join() !== next.modifiers?.join()) return false;
  previous.deltaX = wheelDelta(previous.deltaX + next.deltaX);
  previous.deltaY = wheelDelta(previous.deltaY + next.deltaY);
  return true;
}

type TouchSession = {
  id: number;
  moved: boolean;
  lastX: number;
  lastY: number;
  startX: number;
  startY: number;
  originPoint?: BrowserPoint;
};

export function createBrowserViewer(options: {
  getSessionId: () => string | undefined;
  getScope?: () => BrowserViewerScope | undefined;
  getViewport?: () => { width: number; height: number; pixelRatio: number } | undefined;
  isActive: () => boolean;
  isInteractive: () => boolean;
  onClosed?: (sessionId: string) => void;
}) {
  const liveSession = shallowRef<BrowserSessionState>();
  const streamSynced = ref(false);
  const frame = ref("");
  const frameImage = ref<HTMLImageElement>();
  const keyboardInput = ref<HTMLTextAreaElement>();
  const frameViewport = ref({ width: 0, height: 0 });
  const inputError = ref("");
  const navigationPending = ref(false);
  const handbackConfirming = ref(false);
  const handbackPending = ref(false);
  const controlHint = ref("");
  const composing = ref(false);
  const status = ref<BrowserViewerStatus>("waiting");
  const connectionMessage = ref("");

  let streamController: AbortController | undefined;
  let handbackController: AbortController | undefined;
  let sessionIdentity = "";
  let sessionEnded = false;
  let inputTarget: BrowserInputTarget | undefined;
  let inputController = new AbortController();
  let tabController: AbortController | undefined;
  let releasePending = Promise.resolve();
  const inputQueue: { input: BrowserInput; target: BrowserInputTarget; controller: AbortController; tabAction: boolean }[] = [];
  let sendingInput = false;
  const pressedKeys = new Map<string, string>();
  const pressedButtons = new Map<number, 1 | 2>();
  let capturedPointer: { element: HTMLElement; id: number } | undefined;
  let activeTouch: TouchSession | undefined;
  let ignoreSyntheticMouseUntil = 0;
  let moveTimer: ReturnType<typeof setTimeout> | undefined;
  let pendingMove: BrowserInput | undefined;
  let wheelFrame: number | undefined;
  let pendingWheel: WheelInput | undefined;

  const canInteract = computed(() => options.isInteractive() && options.isActive() && status.value === "live");
  const isHumanControl = computed(() => liveSession.value?.control === "human");
  const canHandback = computed(() => isHumanControl.value && !liveSession.value?.manual && canInteract.value && Boolean(liveSession.value?.browserSessionId));
  const canNavigate = computed(() => (
    canInteract.value
    && liveSession.value?.status === "running"
    && Boolean(liveSession.value.tabId)
    && !navigationPending.value
  ));

  function resetInput() {
    tabController?.abort();
    tabController = undefined;
    resetTabInput();
  }

  function resetPointer() {
    clearTimeout(moveTimer);
    moveTimer = undefined;
    pendingMove = undefined;
    if (wheelFrame !== undefined) cancelAnimationFrame(wheelFrame);
    wheelFrame = undefined;
    pendingWheel = undefined;
    pressedButtons.clear();
    activeTouch = undefined;
    const pointer = capturedPointer;
    capturedPointer = undefined;
    if (pointer?.element.hasPointerCapture(pointer.id)) pointer.element.releasePointerCapture(pointer.id);
  }

  // 重排只影响带坐标的输入。保留焦点、输入法、导航以及在途的宿主请求。
  function discardPointerInput() {
    resetPointer();
    for (let index = inputQueue.length - 1; index >= 0; index--) {
      if ("x" in inputQueue[index]!.input) inputQueue.splice(index, 1);
    }
  }

  function resetTabInput() {
    // 新 tabId 可能先于标签操作的 HTTP 响应到达。保留在途请求，避免取消触发宿主关闭会话。
    navigationPending.value = Boolean(tabController);
    const target = inputTarget;
    inputTarget = undefined;
    if (inputController !== tabController) inputController.abort();
    inputController = new AbortController();
    inputQueue.length = 0;
    pressedKeys.clear();
    resetPointer();
    composing.value = false;
    if (keyboardInput.value) keyboardInput.value.value = "";
    keyboardInput.value?.blur();
    // ACT: 释放必须排在已开始的输入之后，不能随观看流一起取消，否则远端会留下按住的键或鼠标。
    if (target) {
      releasePending = releasePending.then(() => fetch("/api/browser/input", {
        method: "POST",
        headers: { "Content-Type": "application/json", "x-coda-workspace": "1" },
        body: JSON.stringify({ ...target, input: { type: "release" } }),
        keepalive: true,
        signal: AbortSignal.timeout(5000),
      })).then(() => {}, () => {});
    }
  }

  function abortHandback() {
    handbackController?.abort();
    handbackController = undefined;
    handbackPending.value = false;
  }

  function stopStream() {
    resetInput();
    streamController?.abort();
    streamController = undefined;
  }

  function endSession(message = "该浏览器会话已结束，无法继续观看") {
    abortHandback();
    resetInput();
    handbackConfirming.value = false;
    controlHint.value = "";
    sessionEnded = true;
    status.value = "ended";
    connectionMessage.value = message;
  }

  function receiveEvent(event: BrowserStreamEvent, sessionId: string): boolean {
    if (event.type === "state") {
      const state = event.session;
      if (!isValidBrowserSessionState(state, sessionId)) throw new Error("浏览器状态无效");
      if (state.tabId !== liveSession.value?.tabId) {
        frame.value = "";
        frameViewport.value = { width: 0, height: 0 };
        resetTabInput();
      }
      liveSession.value = state;
      streamSynced.value = true;
      syncBrowserSessionSnapshot(state);
      if (state.control !== "human") {
        handbackConfirming.value = false;
        controlHint.value = "";
      }
      if (state.status === "closed") {
        endSession();
        options.onClosed?.(sessionId);
        return false;
      }
      status.value = frame.value ? "live" : "waiting";
    }
    if (event.type === "frame") {
      if (event.sessionId !== sessionId || event.tabId !== liveSession.value?.tabId) return true;
      if (event.mimeType !== "image/jpeg" || typeof event.data !== "string" || !event.data) throw new Error("浏览器画面无效");
      const previous = frameViewport.value;
      if (previous.width && (previous.width !== event.width || previous.height !== event.height)) {
        discardPointerInput();
      }
      frameViewport.value = { width: event.width, height: event.height };
      const dataUrl = `data:image/jpeg;base64,${event.data}`;
      frame.value = dataUrl;
      recordBrowserFrame(sessionId, dataUrl);
      connectionMessage.value = "";
      status.value = "live";
    }
    if (event.type === "closed" && event.sessionId === sessionId) {
      syncBrowserSessionSnapshot({
        browserSessionId: sessionId,
        tabId: "",
        url: "",
        title: "",
        canGoBack: false,
        canGoForward: false,
        status: "closed",
      });
      endSession();
      options.onClosed?.(sessionId);
      return false;
    }
    if (event.type === "error") throw new Error(typeof event.message === "string" ? event.message : "浏览器画面连接失败");
    return true;
  }

  async function runStream(sessionId: string, scope: BrowserViewerScope | undefined, controller: AbortController) {
    let reader: ReadableStreamDefaultReader<string> | undefined;
    try {
      const params = new URLSearchParams({ ...(scope ?? {}), sessionId });
      const size = options.getViewport?.();
      if (size) {
        params.set("viewportWidth", String(size.width));
        params.set("viewportHeight", String(size.height));
        params.set("pixelRatio", String(size.pixelRatio));
      }
      const response = await fetch(`/api/browser/stream?${params}`, {
        headers: { "x-coda-workspace": "1" },
        signal: controller.signal,
      });
      controller.signal.throwIfAborted();
      if (streamController !== controller) return;
      if (response.status === 404) {
        syncBrowserSessionSnapshot({
          browserSessionId: sessionId,
          tabId: "",
          url: "",
          title: "",
          canGoBack: false,
          canGoForward: false,
          status: "closed",
        });
        endSession();
        options.onClosed?.(sessionId);
        return;
      }
      if (!response.ok) {
        const result = await response.json().catch(() => null);
        throw new Error(result?.message || `浏览器画面请求失败（${response.status}）`);
      }
      if (!response.body || !response.headers.get("content-type")?.includes("application/x-ndjson")) {
        throw new Error("未收到浏览器画面流");
      }
      reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      let pending = "";
      while (true) {
        const { value, done } = await reader.read();
        controller.signal.throwIfAborted();
        pending += value ?? "";
        const lines = pending.split("\n");
        pending = lines.pop() ?? "";
        if (done) lines.push(pending);
        for (const line of lines) {
          if (!line.trim()) continue;
          const event: unknown = JSON.parse(line);
          if (!event || typeof event !== "object" || !("type" in event)) throw new Error("浏览器画面事件无效");
          if (!receiveEvent(event as BrowserStreamEvent, sessionId)) return;
        }
        if (done) throw new Error("浏览器画面连接已中断");
      }
    } catch (error) {
      if (controller.signal.aborted || streamController !== controller) return;
      resetInput();
      status.value = "error";
      connectionMessage.value = error instanceof Error ? error.message : "浏览器画面连接失败";
    } finally {
      await reader?.cancel().catch(() => {});
      reader?.releaseLock();
      if (streamController === controller) streamController = undefined;
    }
  }

  function syncStream(active: boolean, sessionId: string | undefined, scope: BrowserViewerScope | undefined, closed: boolean, pausedOnly = false) {
    stopStream();
    const identity = sessionId ? JSON.stringify([scope ?? null, sessionId]) : "";
    if (identity !== sessionIdentity) {
      abortHandback();
      handbackConfirming.value = false;
      controlHint.value = "";
      sessionIdentity = identity;
      sessionEnded = false;
      streamSynced.value = false;
      liveSession.value = undefined;
      frame.value = "";
      frameViewport.value = { width: 0, height: 0 };
      connectionMessage.value = "";
      inputError.value = "";
    }
    if (!active) {
      status.value = "paused";
      return;
    }
    if (pausedOnly) {
      status.value = "paused";
      connectionMessage.value = "";
      return;
    }
    if (closed || sessionEnded) {
      endSession();
      return;
    }
    if (!sessionId) {
      status.value = "waiting";
      return;
    }
    status.value = "connecting";
    connectionMessage.value = "";
    const controller = new AbortController();
    streamController = controller;
    void runStream(sessionId, scope, controller);
  }

  // 尺寸变化只替换观看流。不能中断正在进行的导航、切换标签页或人工交还。
  function resizeStream() {
    const sessionId = options.getSessionId();
    if (!options.isActive() || !streamController || !sessionId || sessionEnded) return;
    streamController.abort();
    streamController = new AbortController();
    void runStream(sessionId, options.getScope?.(), streamController);
  }

  function isUserActionInput(input: BrowserInput): boolean {
    if (input.type === "release") return false;
    if (input.type === "mouse") return input.event === "down";
    if (input.type === "key") return input.event !== "up";
    return true;
  }

  function sendInput(input: BrowserInput) {
    const current = liveSession.value;
    const sessionId = current?.browserSessionId ?? options.getSessionId();
    const tabAction = input.type === "selectTab" || input.type === "newTab" || input.type === "closeTab";
    if (!canInteract.value || handbackPending.value || !sessionId || !streamController) return;
    if (!tabAction && !current?.tabId) return;
    if (navigationPending.value && !["navigate", "back", "forward", "reload", "selectTab", "newTab", "closeTab"].includes(input.type)) return;
    const scope = options.getScope?.();
    const target: BrowserInputTarget = {
      ...(scope ?? {}),
      sessionId,
      ...(current?.tabId ? { tabId: current.tabId } : {}),
    };
    inputTarget = target;
    const queued = { input, target, controller: inputController, tabAction };
    // ACT: HTTP 慢于指针移动时只保留尚未发送的最新位置；按下、抬起和键盘事件仍严格排序。
    const hover = inputQueue.at(-1)?.input;
    if (input.type === "wheel" && !pressedButtons.size && hover?.type === "mouse" && hover.event === "move") {
      inputQueue.pop();
    }
    const previous = inputQueue.at(-1);
    if (input.type === "wheel" && previous?.input.type === "wheel"
        && previous.controller === inputController && previous.target.sessionId === target.sessionId
        && previous.target.tabId === target.tabId) {
      if (mergeWheel(previous.input, input)) {
        // 切换控制权本身就是一次输入。即使正反位移抵消，也要送达宿主。
        if (isHumanControl.value && !previous.input.deltaX && !previous.input.deltaY) inputQueue.pop();
        return;
      }
      // ACT: 接力延迟大且指针在移动时，仅保留连续滚动的首个落点和最新落点，
      // 不把不同控件上的位移相加，也不越过任何按键或点击。
      if (inputQueue.at(-2)?.input.type === "wheel") {
        inputQueue[inputQueue.length - 1] = queued;
        return;
      }
    }
    if (input.type === "mouse" && input.event === "move" && previous?.input.type === "mouse" && previous.input.event === "move") {
      inputQueue[inputQueue.length - 1] = queued;
    } else {
      inputQueue.push(queued);
    }
    void drainInput();
  }

  async function drainInput() {
    if (sendingInput) return;
    sendingInput = true;
    const fullStateTypes = new Set<BrowserInput["type"]>(["navigate", "back", "forward", "reload", "selectTab", "newTab", "closeTab"]);
    while (inputQueue.length) {
      const { input, target, controller, tabAction } = inputQueue.shift()!;
      await releasePending;
      if (controller.signal.aborted) continue;
      const wasHuman = liveSession.value?.control === "human";
      if (wasHuman && isUserActionInput(input)) controlHint.value = "";
      if (tabAction) tabController = controller;
      try {
        const response = await fetch("/api/browser/input", {
          method: "POST",
          headers: { "Content-Type": "application/json", "x-coda-workspace": "1" },
          body: JSON.stringify({ ...target, input }),
          signal: controller.signal,
        });
        const result = await response.json().catch(() => null);
        // 切页后由新状态帧接管，迟到的响应（包括 404）不得回写旧状态。
        if (controller !== inputController) continue;
        if (response.status === 404) {
          endSession(result?.message);
          options.onClosed?.(target.sessionId);
          continue;
        }
        // 导航或输入身份变化仍走完整重置，绝不能把旧页排队的文字发到新页。
        if (response.status === 409 && result?.data?.code === "VIEWPORT_CHANGED" && "x" in input) {
          discardPointerInput();
          inputError.value = result?.message || "网页画面已变化，请重新操作";
          continue;
        }
        if (!response.ok || !result || result.code !== 200) throw new Error(result?.message || "网页操作失败");
        const data = result.data && typeof result.data === "object" ? result.data as Partial<BrowserSessionState> : undefined;
        const nextControl = parseBrowserControl(data?.control);
        const currentSession = liveSession.value;
        if (fullStateTypes.has(input.type) && result.data) {
          receiveEvent({ type: "state", session: result.data }, target.sessionId);
        } else if (currentSession && currentSession.browserSessionId === target.sessionId) {
          const updated: BrowserSessionState = {
            ...currentSession,
            ...(nextControl ? { control: nextControl } : {}),
            attention: data?.attention,
            tabs: data?.tabs ?? currentSession.tabs,
          };
          liveSession.value = updated;
          syncBrowserSessionSnapshot(updated);
          if (updated.control !== "human") handbackConfirming.value = false;
        }
        if (!wasHuman && nextControl === "human") controlHint.value = "已切为我控制，请继续操作";
        inputError.value = "";
      } catch (error) {
        if (controller === inputController) {
          inputError.value = error instanceof Error ? error.message : "网页操作失败";
          resetInput();
        }
      } finally {
        if (controller === tabController) {
          tabController = undefined;
          navigationPending.value = false;
        } else if (controller === inputController && fullStateTypes.has(input.type)) {
          navigationPending.value = false;
        }
      }
    }
    sendingInput = false;
  }

  function navigateBrowser(input: Extract<BrowserInput, { type: "navigate" | "back" | "forward" | "reload" }>) {
    if (!canNavigate.value) return;
    resetInput();
    inputError.value = "";
    navigationPending.value = true;
    sendInput(input);
  }

  function selectTab(tabId: string) {
    if (!canInteract.value || navigationPending.value || !tabId) return;
    resetInput();
    inputError.value = "";
    navigationPending.value = true;
    sendInput({ type: "selectTab", tabId });
  }

  function newTab() {
    if (!canInteract.value || navigationPending.value) return;
    resetInput();
    inputError.value = "";
    navigationPending.value = true;
    sendInput({ type: "newTab" });
  }

  function closeTab(tabId: string) {
    if (!canInteract.value || navigationPending.value || !tabId) return;
    resetInput();
    inputError.value = "";
    navigationPending.value = true;
    sendInput({ type: "closeTab", tabId });
  }

  function openHandbackConfirm() {
    if (!canHandback.value || handbackPending.value) return;
    inputError.value = "";
    handbackConfirming.value = true;
  }

  function cancelHandbackConfirm() {
    if (handbackPending.value) return;
    handbackConfirming.value = false;
  }

  async function confirmHandback() {
    const sessionId = liveSession.value?.browserSessionId;
    if (!canHandback.value || handbackPending.value || !sessionId) return;
    const scope = options.getScope?.();
    resetInput();
    handbackPending.value = true;
    inputError.value = "";
    const controller = new AbortController();
    handbackController = controller;
    try {
      await releasePending;
      controller.signal.throwIfAborted();
      const response = await fetch("/api/browser/handback", {
        method: "POST",
        headers: { "Content-Type": "application/json", "x-coda-workspace": "1" },
        body: JSON.stringify({ ...(scope ?? {}), sessionId }),
        signal: controller.signal,
      });
      const result = await response.json().catch(() => null);
      if (controller.signal.aborted || liveSession.value?.browserSessionId !== sessionId) return;
      if (response.status === 404) {
        endSession(result?.message);
        options.onClosed?.(sessionId);
        return;
      }
      if (!response.ok || !result || result.code !== 200) throw new Error(result?.message || "交还控制权失败");
      const currentSession = liveSession.value;
      if (result.data && typeof result.data === "object") {
        receiveEvent({ type: "state", session: result.data }, sessionId);
      } else if (currentSession && currentSession.browserSessionId === sessionId) {
        const updated: BrowserSessionState = { ...currentSession, control: "agent", attention: undefined };
        liveSession.value = updated;
        syncBrowserSessionSnapshot(updated);
      }
      handbackConfirming.value = false;
      controlHint.value = "";
      inputError.value = "";
    } catch (error) {
      if (!controller.signal.aborted) {
        inputError.value = error instanceof Error ? error.message : "交还控制权失败";
      }
    } finally {
      if (handbackController === controller) handbackController = undefined;
      handbackPending.value = false;
    }
  }

  function screenPoint(event: Pick<MouseEvent, "clientX" | "clientY">, outside = false) {
    const image = frameImage.value;
    if (!canInteract.value || !image?.naturalWidth || !image.naturalHeight || !frameViewport.value.width || !frameViewport.value.height) return;
    const rect = image.getBoundingClientRect();
    const scale = Math.min(rect.width / image.naturalWidth, rect.height / image.naturalHeight);
    const width = image.naturalWidth * scale;
    const height = image.naturalHeight * scale;
    const x = event.clientX - rect.left - (rect.width - width) / 2;
    const y = event.clientY - rect.top - (rect.height - height) / 2;
    if (!outside && (x < 0 || y < 0 || x >= width || y >= height)) return;
    const { width: frameWidth, height: frameHeight } = frameViewport.value;
    if (!width || !height) return;
    return { x: x / width * frameWidth, y: y / height * frameHeight, frameWidth, frameHeight };
  }

  function focusInput() {
    if (canInteract.value) keyboardInput.value?.focus({ preventScroll: true });
  }

  function frameError() {
    resetInput();
    status.value = "error";
    connectionMessage.value = "浏览器画面读取失败";
  }

  function inputModifiers(event: MouseEvent | KeyboardEvent) {
    return [
      event.altKey ? "Alt" : "",
      event.ctrlKey ? "Control" : "",
      event.metaKey ? "Meta" : "",
      event.shiftKey ? "Shift" : "",
    ].filter(Boolean) as ("Alt" | "Control" | "Meta" | "Shift")[];
  }

  function mouseButton(button: number) {
    return button === 2 ? "right" : button === 1 ? "middle" : "left";
  }

  function flushMove() {
    clearTimeout(moveTimer);
    moveTimer = undefined;
    if (pendingMove) sendInput(pendingMove);
    pendingMove = undefined;
  }

  function flushWheel() {
    if (wheelFrame !== undefined) cancelAnimationFrame(wheelFrame);
    wheelFrame = undefined;
    const wheel = pendingWheel;
    pendingWheel = undefined;
    if (wheel && (!isHumanControl.value || wheel.deltaX || wheel.deltaY)) sendInput(wheel);
  }

  function queueWheel(input: WheelInput) {
    if (!Number.isFinite(input.deltaX) || !Number.isFinite(input.deltaY)
        || (!input.deltaX && !input.deltaY)) return;
    if (pendingWheel) {
      if (mergeWheel(pendingWheel, input)) return;
      flushWheel();
    }
    pendingWheel = { ...input, deltaX: wheelDelta(input.deltaX), deltaY: wheelDelta(input.deltaY) };
    wheelFrame = requestAnimationFrame(flushWheel);
  }

  function capturePointer(event: PointerEvent) {
    if (!canInteract.value) return;
    if (event.pointerType === "touch") {
      ignoreSyntheticMouseUntil = Date.now() + 800;
      if (activeTouch) return;
      const point = screenPoint(event);
      if (!point) return;
      flushMove();
      flushWheel();
      activeTouch = {
        id: event.pointerId,
        moved: false,
        startX: event.clientX,
        startY: event.clientY,
        lastX: point.x,
        lastY: point.y,
        originPoint: point,
      };
      const element = event.currentTarget as HTMLElement;
      capturedPointer = { element, id: event.pointerId };
      element.setPointerCapture(event.pointerId);
      return;
    }
    if (event.button > 2 || !screenPoint(event)) return;
    const element = event.currentTarget as HTMLElement;
    capturedPointer = { element, id: event.pointerId };
    element.setPointerCapture(event.pointerId);
  }

  function downScreen(event: MouseEvent) {
    if (Date.now() < ignoreSyntheticMouseUntil || event.button > 2) return;
    const point = screenPoint(event);
    if (!point) return;
    focusInput();
    flushMove();
    flushWheel();
    const clickCount = event.detail > 1 ? 2 : 1;
    pressedButtons.set(event.button, clickCount);
    sendInput({ type: "mouse", event: "down", ...point, button: mouseButton(event.button), clickCount, modifiers: inputModifiers(event) });
  }

  function moveScreen(event: PointerEvent) {
    if (!canInteract.value) return;
    if (event.pointerType === "touch") {
      if (!activeTouch || activeTouch.id !== event.pointerId) return;
      // 用同一画面坐标系计算滑动距离，缩放或留边时仍跟手。
      const position = screenPoint(event, true);
      if (!position) return;
      const dx = position.x - activeTouch.lastX;
      const dy = position.y - activeTouch.lastY;
      activeTouch.lastX = position.x;
      activeTouch.lastY = position.y;
      if (!activeTouch.moved && Math.hypot(event.clientX - activeTouch.startX, event.clientY - activeTouch.startY) > 6) {
        activeTouch.moved = true;
      }
      if (activeTouch.moved && activeTouch.originPoint) {
        queueWheel({
          type: "wheel",
          ...activeTouch.originPoint,
          modifiers: [],
          deltaX: -dx,
          deltaY: -dy,
        });
      }
      return;
    }
    const point = screenPoint(event, pressedButtons.size > 0);
    pendingMove = { type: "mouse", event: "move", ...(point || { x: -1, y: -1 }), modifiers: inputModifiers(event) };
    if (!moveTimer) moveTimer = setTimeout(flushMove, 32);
  }

  function upScreen(event: PointerEvent | MouseEvent) {
    if ("pointerType" in event && event.pointerType === "touch") {
      ignoreSyntheticMouseUntil = Date.now() + 800;
      if (!activeTouch || activeTouch.id !== event.pointerId) return;
      const touch = activeTouch;
      activeTouch = undefined;
      if (capturedPointer?.id === event.pointerId) capturedPointer = undefined;
      if (touch.moved) {
        flushWheel();
        return;
      }
      const point = screenPoint(event) ?? touch.originPoint;
      if (!point) return;
      focusInput();
      sendInput({ type: "click", ...point, button: "left", clickCount: 1, modifiers: [] });
      return;
    }
    if (Date.now() < ignoreSyntheticMouseUntil) return;
    const clickCount = pressedButtons.get(event.button);
    if (!clickCount) return;
    flushMove();
    const point = screenPoint(event, true);
    if (point) sendInput({ type: "mouse", event: "up", ...point, button: mouseButton(event.button), clickCount, modifiers: inputModifiers(event) });
    else sendInput({ type: "release" });
    pressedButtons.delete(event.button);
    if (!pressedButtons.size) capturedPointer = undefined;
  }

  function lostPointer(event: PointerEvent) {
    if (capturedPointer?.id === event.pointerId) resetInput();
  }

  function leaveScreen(event: PointerEvent) {
    if (event.pointerType === "touch" || pressedButtons.size) return;
    flushWheel();
    flushMove();
    sendInput({ type: "mouse", event: "move", x: -1, y: -1, modifiers: inputModifiers(event) });
  }

  function wheelScreen(event: WheelEvent) {
    const point = screenPoint(event);
    if (!point) return;
    // WheelEvent 像素量已是 CSS 像素，不能再乘高清采集倍率。
    const unit = (size: number) => event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? size : 1;
    if (!pressedButtons.size) {
      clearTimeout(moveTimer);
      moveTimer = undefined;
      pendingMove = undefined;
    }
    queueWheel({
      type: "wheel",
      ...point,
      modifiers: inputModifiers(event),
      deltaX: event.deltaX * unit(point.frameWidth),
      deltaY: event.deltaY * unit(point.frameHeight),
    });
  }

  function keyScreen(event: KeyboardEvent) {
    if (!canInteract.value) return;
    flushWheel();
    const code = event.code || event.key;
    if (event.type === "keyup") {
      const key = pressedKeys.get(code);
      if (!key) return;
      pressedKeys.delete(code);
      sendInput({ type: "key", event: "up", key, modifiers: inputModifiers(event) });
      return;
    }
    // 全局与模块应用快捷键（如 ⌘N、⌘K、⌘B、⌘\、Ctrl+Tab）留给宿主，不截断也不发往受控浏览器。
    if (matchAppShortcut(event)) return;
    if (event.isComposing || composing.value || event.keyCode === 229 || ["Process", "Dead", "Unidentified", "AltGraph"].includes(event.key) || event.getModifierState("AltGraph")) return;
    if (((event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === "v") || (event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey && event.key === "Insert")) return;
    const clipboard = (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && ["c", "v", "x"].includes(event.key.toLowerCase());
    // 非拉丁键盘及 IME 由原生 textarea 的新增文本输入，避免按 US 键位猜测字符。
    if (event.key.length === 1 && event.key.charCodeAt(0) > 126 && !event.ctrlKey && !event.metaKey && !event.altKey) return;
    if (!clipboard) event.preventDefault();
    const key = pressedKeys.get(code) || (event.key === " " ? "Space" : event.key);
    pressedKeys.set(code, key);
    sendInput({ type: "key", event: "down", key, modifiers: inputModifiers(event) });
  }

  function textScreen(event?: Event) {
    if (!canInteract.value || composing.value || (event instanceof InputEvent && event.isComposing) || !keyboardInput.value || document.activeElement !== keyboardInput.value) return;
    const text = keyboardInput.value.value;
    keyboardInput.value.value = "";
    for (let offset = 0; offset < text.length; offset += 20000) sendInput({ type: "text", text: text.slice(offset, offset + 20000) });
  }

  function commitComposition() {
    if (!composing.value) return;
    composing.value = false;
    textScreen();
  }

  function visibilityChanged() {
    if (document.hidden) resetInput();
  }

  function bindLifecycle() {
    window.addEventListener("blur", resetInput);
    document.addEventListener("visibilitychange", visibilityChanged);
  }

  function disposeLifecycle() {
    abortHandback();
    stopStream();
    window.removeEventListener("blur", resetInput);
    document.removeEventListener("visibilitychange", visibilityChanged);
  }

  return {
    liveSession,
    streamSynced,
    frame,
    frameImage,
    keyboardInput,
    frameViewport,
    inputError,
    navigationPending,
    handbackConfirming,
    handbackPending,
    controlHint,
    composing,
    status,
    connectionMessage,
    canInteract,
    canNavigate,
    isHumanControl,
    canHandback,
    syncStream,
    resizeStream,
    stopStream,
    resetInput,
    endSession,
    sendInput,
    navigateBrowser,
    selectTab,
    newTab,
    closeTab,
    openHandbackConfirm,
    cancelHandbackConfirm,
    confirmHandback,
    focusInput,
    frameError,
    capturePointer,
    downScreen,
    moveScreen,
    upScreen,
    lostPointer,
    leaveScreen,
    wheelScreen,
    keyScreen,
    textScreen,
    commitComposition,
    bindLifecycle,
    disposeLifecycle,
  };
}
