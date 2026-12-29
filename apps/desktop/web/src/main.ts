// 必须是入口的前两个导入：线上 Web 会话层与桌面回环常驻流多路复用须在模块求值时接管 fetch / EventSource。
import "@/lib/webSession";
import "@/lib/streamMux";
import { clientApi } from "@coda/contracts/clientApi";
import { refreshRelayCapabilities } from "@/lib/appMode";
import "@/lib/viewport";
import "@/lib/imeEnter";
import { createApp, h, nextTick, ref, watch } from "vue";
import { IconAlertTriangle } from "@tabler/icons-vue";
import { createPinia } from "pinia";
import { createPersistedState } from "pinia-plugin-persistedstate";
import App from "./App.vue";
import "@coda/tokens/tokens.css";
import "@/assets/main.scss";

import router from "@/router";
import { registerDesktopProtocol } from "@/lib/desktopProtocol";
import { registerExternalLinks } from "@/lib/externalLinks";
import { registerDownloads } from "@/lib/saveFile";
import { isDesktop, isRemoteConnection, isCloudRelay, isLinux, isMacWindow, isMacSplashHolding, isWindowsWindow, hasInsetTitlebar, isModuleWindow } from "@/lib/platform";
import "@/lib/mobile";
import { registerAnonymousData } from "@/lib/anonymousData";
import { armLaunchMosaic, cancelLaunchMosaic, waitInitialBotReady } from "@/components/bot/modeMotion";
import { registerFeedback } from "@/lib/feedback";
import { loadSettings, refreshAiModels, settingsStorage } from "@/stores/settings";
import { startDesktopUpdateAutoCheck } from "@/stores/desktopUpdate";
import { registerLanguage } from "@/lib/i18n";
import { registerElementPlusApp } from "@/lib/elementPlus";
import { locale, translate } from "@coda/i18n/vue";
import { appProductName } from "@/lib/appProduct";
import { isWeb } from "@/lib/host";
import { refreshHarnessState } from "@/lib/harnessState";
import { refreshNewsState } from "@/lib/newsState";
import { refreshScienceState } from "@/lib/scienceState";
import { refreshWorkbenchState } from "@/lib/workbenchState";
import { bootSession, saveFailureNotice, sessionUser, setIdentityMismatchHandler, setSignedOutHandler } from "@/lib/webSession";
import windowControls from "@/components/windowControls.vue";
import actionButton from "@/components/ui/actionButton.vue";

document.title = appProductName;
if (isLinux) document.documentElement.dataset.linux = "1";

// 桌面融合标题栏独立于业务 App 挂载：启动等待、设置加载失败与 WebView2 升级提示页均保留窗口拖动与右上角控制按钮。
if (hasInsetTitlebar) {
  document.documentElement.classList.toggle("macWindowInset", isMacWindow);
  document.documentElement.classList.toggle("winWindowInset", isWindowsWindow);
  const chromeHost = document.createElement("div");
  chromeHost.id = "windowChrome";
  document.body.appendChild(chromeHost);
  createApp({
    render: () => [
      h("div", { class: "windowDragRegion electrobun-webkit-app-region-drag", "aria-hidden": "true" }),
      isWindowsWindow ? h(windowControls) : null,
    ],
  }).mount(chromeHost);
}

// 不显示浏览器自带的右键菜单（返回、重新载入、检查元素等）；各处的业务右键菜单自行处理。
// 输入框与可编辑区域保留系统菜单，便于剪切、复制、粘贴。
document.addEventListener("contextmenu", event => {
  if (event.defaultPrevented) return;
  const target = event.target instanceof Element ? event.target : null;
  if (target?.closest("input, textarea, [contenteditable=''], [contenteditable='true'], .cm-editor, .monaco-editor")) return;
  event.preventDefault();
});

const app = createApp(App);
registerElementPlusApp(app);
app.onUnmount(registerFeedback(app));
app.onUnmount(registerLanguage());
app.onUnmount(registerExternalLinks());
const requiresWebView2Update = isDesktop && /Windows/i.test(navigator.userAgent)
  && [Map.groupBy, URL.canParse, Promise.withResolvers].some(method => typeof method !== "function");
const requiresLinuxWebKitUpdate = isLinux && isDesktop
  && [typeof AbortSignal === "function" ? AbortSignal.any : undefined, Promise.withResolvers, URL.canParse].some(method => typeof method !== "function");
let isMounted = false;

// 僅屬於目前頂層文件。原生宿主讀取這個頁面的結果，不向頁面提供交易或安裝能力。模块独立窗口不参与（外壳只读主窗口）。
let stopLeaveWatch: (() => void) | undefined;
const desktopPage = isDesktop && !isModuleWindow && window.top === window ? {
  id: crypto.randomUUID(), ready: "loading", leave: "", approved: false as boolean | null,
  async requestLeave(id: string) {
    stopLeaveWatch?.();
    this.leave = id;
    this.approved = null;
    const { cancelWindowsUpdate, prepareWindowsForUpdate } = await import("@/lib/moduleWindows");
    try {
      const { canAutoUpdateLeave } = await import("@/lib/modeRoute");
      const allowed = await prepareWindowsForUpdate();
      if (this.leave !== id) return;
      this.approved = allowed && canAutoUpdateLeave.value;
      if (!this.approved) cancelWindowsUpdate();
      if (this.approved) {
        stopLeaveWatch = watch(canAutoUpdateLeave, safeToLeave => {
          if (!safeToLeave) {
            this.approved = false;
            stopLeaveWatch?.();
            cancelWindowsUpdate();
          }
        }, { flush: "sync" });
      }
    } catch {
      cancelWindowsUpdate();
      if (this.leave === id) this.approved = false;
    }
  },
} : undefined;
if (desktopPage) Object.defineProperty(window, "__codaDesktopPage", { value: desktopPage });

async function notifyDesktopReady(failed = false) {
  if (!isDesktop || isModuleWindow) return;
  if (desktopPage) desktopPage.ready = failed ? "failed" : "ready";
  const response = await fetch("/api/desktop/ready", {
    method: "POST",
    headers: { "x-coda-desktop": "1", "Content-Type": "application/json", "Accept-Language": locale.value },
    body: JSON.stringify({ failed }),
  });
  if (!response.ok) throw new Error((await response.json()).message || `通知桌面就绪失败（${response.status}）`);
}

// Web 与浏览器接力先固定页面身份，再启动业务请求；接力会话失效时回到线上 Web 重新进入。
// 线上 Web 未登录也照常进入，发起请求时再弹登录框；未登录时后台请求的 401 不处理。
async function bootWeb() {
  if (!isWeb && !isCloudRelay) return;
  const leaveSession = () => isCloudRelay ? location.assign("/api/cloud/relay/exit") : location.reload();
  setSignedOutHandler(() => {
    if (isWeb && !sessionUser()) return;
    saveFailureNotice("登录已失效，请重新登录");
    leaveSession();
  });
  setIdentityMismatchHandler(() => { saveFailureNotice("页面登录身份已变化，请重新登录"); leaveSession(); });
  if (await bootSession() || isWeb) return;
  leaveSession();
  // ACT: 接力退出通过整页跳转离开，主应用不再继续启动。
  await new Promise(() => {});
}

async function bootSettings() {
  await bootWeb();
  await loadSettings();
}

async function disconnectRemote() {
  const response = await fetch(clientApi.connectionDisconnect.path, { method: "POST", headers: { "x-coda-workspace": "1" } });
  const body = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(body.message || "切回本机失败，请重试");
  if (body.restart === "reload") window.location.replace("/?desktop=1");
}

// ACT: 已安装客户端的自动更新不经过 NSIS；启动时阻止缺少所需 API 的旧 WebView2 或旧 WebKitGTK 进入业务页面。
(requiresWebView2Update
  ? Promise.reject(new Error(`当前 Microsoft Edge WebView2 Runtime 版本过旧。请以管理员身份运行微软最新版安装器；若仍提示已安装，请修复 WebView2 或联系管理员检查更新服务。更新完成后，请完全退出 ${appProductName} 再重新打开。`))
  : requiresLinuxWebKitUpdate
  ? Promise.reject(new Error(`当前系统 WebKitGTK（webkit2gtk-4.1）版本过旧，缺少 ${appProductName} 所需能力。请通过系统包管理器将 webkit2gtk-4.1 升级至 2.44 及以上版本；更新完成后，请完全退出 ${appProductName} 再重新打开。`))
  : bootSettings()).then(async () => {
  // 路由首次导航前读取本机工作台、Harness、Science 与 News 状态；读取失败按未下载处理。
  await Promise.all([
    refreshRelayCapabilities().catch(error => console.error("读取接力模块状态失败", error)),
    refreshWorkbenchState().catch(error => console.error("读取工作台状态失败", error)),
    refreshHarnessState().catch(error => console.error("读取 Harness 状态失败", error)),
    refreshScienceState().catch(error => console.error("读取 Science 状态失败", error)),
    refreshNewsState().catch(error => console.error("读取 News 状态失败", error)),
  ]);
  app.use(createPinia().use(createPersistedState({ storage: settingsStorage })));
  if (!isWeb) void refreshAiModels().catch(() => {});
  app.use(router);
  // 模块独立窗口的主控与窗口侧逻辑（docs/moduleSplitDesign.md MS2）：须在首次导航完成前注册转交与恢复。
  if (isDesktop) await import("@/lib/moduleWindows");
  await router.isReady();
  app.onUnmount(registerAnonymousData());
  app.mount("#app");
  isMounted = true;
  app.onUnmount(registerDownloads());
  if (!isDesktop) return;
  if (!isRemoteConnection && !isModuleWindow) app.onUnmount(registerDesktopProtocol());
  await waitInitialBotReady();
  await nextTick();
  // ACT: 隐藏的 WebView 不依赖 requestAnimationFrame；等待首页挂载和页面资源就绪。
  if (document.readyState !== "complete") {
    await new Promise<void>((resolve) => window.addEventListener("load", () => resolve(), { once: true }));
  }
  // Tauri macOS 冷启动字标尚在停留时预铺马赛克模糊初帧，待宿主亮出主窗（coda:window-reveal）瞬间播放渐清晰动画。
  if (isMacSplashHolding()) armLaunchMosaic();
  await notifyDesktopReady();
  // ACT: 桌面启动后静默检查并开启运行期定时与聚焦复查；失败留待后续自动或手动重试，不阻塞启动或自动下载。
  if (!isRemoteConnection && !isModuleWindow) app.onUnmount(startDesktopUpdateAutoCheck());
}).catch(async (error) => {
  cancelLaunchMosaic();
  console.error("页面初始化失败：", error);
  if (isMounted) app.unmount();
  const disconnecting = ref(false);
  const recoveryError = ref("");
  async function leaveRemote() {
    if (disconnecting.value) return;
    disconnecting.value = true;
    recoveryError.value = "";
    try {
      await disconnectRemote();
    } catch (cause) {
      recoveryError.value = cause instanceof Error ? cause.message : "切回本机失败，请重试";
      disconnecting.value = false;
    }
  }
  const fallbackDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? false;
  document.documentElement.classList.toggle("dark", fallbackDark);
  document.documentElement.style.colorScheme = fallbackDark ? "dark" : "light";
  createApp({
    render: () => h("main", {
      class: "startupErrorFallback",
      style: {
        display: "flex",
        flexDirection: "column",
        padding: "calc(var(--windowInsetTop, 0px) + var(--uiSpace24)) var(--uiSpace24) var(--uiSpace24)",
        background: "var(--uiBgApp)",
        color: "var(--uiTextPrimary)",
        fontFamily: "var(--uiFontSans)",
      },
    }, [
      h("section", {
        "aria-labelledby": "startupErrorTitle",
        style: {
          display: "flex",
          flexDirection: "column",
          alignItems: "center",
          width: "100%",
          maxWidth: "460px",
          margin: "auto",
          textAlign: "center",
        },
      }, [
        h("span", {
          "aria-hidden": "true",
          style: {
            display: "grid",
            placeItems: "center",
            width: "56px",
            height: "56px",
            marginBottom: "var(--uiSpace16)",
            borderRadius: "var(--uiRadiusFull)",
            background: "var(--uiDangerTint)",
            color: "var(--uiDangerIcon)",
          },
        }, [h(IconAlertTriangle, { size: 28 })]),
        h("h1", {
          id: "startupErrorTitle",
          style: {
            margin: "0 0 var(--uiSpace8)",
            fontSize: "var(--uiFontHeading)",
            lineHeight: "var(--uiLineHeading)",
            fontWeight: "600",
          },
        }, requiresWebView2Update
          ? translate("需要更新 WebView2")
          : requiresLinuxWebKitUpdate
            ? "需要更新 WebKitGTK"
            : translate("启动失败")),
        h("p", {
          role: "alert",
          style: {
            margin: "0 0 var(--uiSpace24)",
            color: "var(--uiTextSecondary)",
            fontSize: "var(--uiFontBody)",
            lineHeight: "var(--uiLineBody)",
            overflowWrap: "anywhere",
          },
        }, error instanceof Error ? error.message : translate("无法加载应用，请重试。")),
        h("div", {
          style: {
            display: "inline-flex",
            alignItems: "center",
            justifyContent: "center",
            flexWrap: "wrap",
            gap: "var(--uiSpace12)",
          },
        }, [
          h(actionButton, {
            primary: true,
            size: "medium",
            disabled: disconnecting.value,
            onClick: () => requiresWebView2Update
              ? window.open("https://developer.microsoft.com/microsoft-edge/webview2/#download", "_blank")
              : window.location.reload(),
          }, () => requiresWebView2Update ? translate("前往微软官网更新") : translate("重试")),
          isRemoteConnection ? h(actionButton, { variant: "secondary", size: "medium", loading: disconnecting.value, onClick: leaveRemote }, () => "断开并独立运行") : null,
        ]),
        recoveryError.value ? h("p", {
          role: "alert",
          style: {
            margin: "var(--uiSpace12) 0 0",
            color: "var(--uiDangerText)",
            fontSize: "var(--uiFontBodySm)",
            lineHeight: "var(--uiLineBodySm)",
            overflowWrap: "anywhere",
          },
        }, recoveryError.value) : null,
      ]),
    ]),
  }).mount("#app");
  await nextTick();
  // ACT: 错误页也要结束启动动画，但不能消费尚未注册监听的安装请求。
  await notifyDesktopReady(true).catch((error) => console.error("显示启动错误页失败：", error));
});
