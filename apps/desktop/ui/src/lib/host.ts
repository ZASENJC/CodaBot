import { isCloudRelay, isRemoteConnection } from "./platform";
import { isStandaloneApp } from "./appProduct";

// 同一份桌面页面可由本机、设备互联或浏览器接力打开，实际权限仍由执行端逐接口校验。
const ownDevice = !isRemoteConnection && !isCloudRelay;
const localAccount = !isCloudRelay;

export const hostCapabilities = {
  // 本机账号（系统浏览器 OIDC 登录）与离线自定义供应商。
  desktopAccount: localAccount,
  remoteConnection: isRemoteConnection,
  modules: ownDevice && !isStandaloneApp,
  revealFile: ownDevice,
  pluginManage: true,
  ocr: true,
  pluginInstall: ownDevice,
  developer: true,
  mcp: localAccount,
  deviceLink: localAccount,
  ffmpeg: true,
  // Agent 的读写文件、执行程序等本机工具。
  agentTools: true,
  agent: true,
  deviceConnection: localAccount,
  // 协作空间外部授权收件箱：外部 Agent 的主人授权卡只在本机桌面弹出（workWorkspaceToolkitDesign §4）。
  workspaceApprovals: ownDevice,
  // ACT: Tauri 外壳尚未接入系统混音抓取（native.rs subscribeMusicPulse 返回 None），先隐藏开关并跳过订阅；接入后改回 ownDevice。
  musicPulse: false,
} as const;
