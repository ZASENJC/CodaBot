import { isCloudRelay, isDesktop, isRemoteConnection } from "./platform";
import { isStandaloneApp } from "./appProduct";

// 宿主决定工程存放位置与可用功能。web 为线上 Web 端：SSO 登录、工程存浏览器选择的本地目录，由构建时的 VITE_CODA_HOST 决定，
// 运行时不能切换；其余宿主沿用启动参数判断。页面只读这里的开关，服务端仍逐接口校验权限。
export const isWeb = import.meta.env.VITE_CODA_HOST === "web";
export type HostKind = "web" | "desktop" | "browser";
export const hostKind: HostKind = isWeb ? "web" : isDesktop ? "desktop" : "browser";

const local = !isWeb;
// 本机设备包括直接运行在自己电脑上的客户端和独立服务。
const ownDevice = local && !isRemoteConnection && !isCloudRelay;
const localAccount = local && !isCloudRelay;

export const hostCapabilities = {
  // 本机账号（系统浏览器 OIDC 登录）与离线自定义供应商；web 使用页面 SSO 会话。
  desktopAccount: localAccount,
  remoteConnection: isRemoteConnection,
  modules: ownDevice && !isStandaloneApp,
  revealFile: ownDevice,
  pluginManage: local,
  ocr: local,
  pluginInstall: ownDevice,
  developer: local,
  mcp: localAccount,
  deviceLink: localAccount,
  ffmpeg: local,
  // Agent 的读写文件、执行程序等本机工具；web 只保留经网关推理的纯对话。
  agentTools: local,
  // ACT: web 的纯对话 Agent 尚未接入，先隐藏入口；接入后改为 true。
  agent: local,
  deviceConnection: localAccount,
  // 协作空间外部授权收件箱：外部 Agent 的主人授权卡只在本机桌面弹出（workWorkspaceToolkitDesign §4）。
  workspaceApprovals: ownDevice,
  // ACT: Tauri 外壳尚未接入系统混音抓取（native.rs subscribeMusicPulse 返回 None），先隐藏开关并跳过订阅；接入后改回 ownDevice。
  musicPulse: false,
} as const;
