import type { ProductId } from "@coda/contracts/productModules";
import { appVersion } from "../../../../appVersion";
import officialKeys from "../updateKeys.json";

export type DesktopAppProduct = Exclude<ProductId, "news">;
export type ModulePackMode = "installed" | "bundled" | "disabled";

export type DesktopProductProfile = {
  product: DesktopAppProduct;
  name: string;
  identifier: string;
  slug: string;
  cargoFeature: `product-${DesktopAppProduct}`;
  dmgName: string;
  topDirMac: string;
  topDirOther: string;
  workbenchMode: ModulePackMode;
  harnessMode: ModulePackMode;
  scienceMode: ModulePackMode;
  copyWorkAssets: boolean;
  copySkills: boolean;
};

// 构建机、签名机可能不同。跨端收件必须从目标清单确定平台，不能取当前进程平台。
export function desktopIdentifier(product: DesktopAppProduct, platform: string = process.platform) {
  const os = platform === "win32" || platform === "win" ? "windows"
    : platform === "darwin" || platform === "macos" ? "macos"
    : platform === "linux" ? "linux" : undefined;
  if (!os) throw new Error(`不支持的桌面平台：${platform}`);
  const base = `app.codabot.${os}`;
  return product === "bot" ? base : `${base}.${product}`;
}

export function previousIdentifier(product: DesktopAppProduct) {
  return product === "bot" ? "local.coda.desktop" : `local.coda.${product}`;
}

export const desktopProductProfiles: Record<DesktopAppProduct, DesktopProductProfile> = {
  bot: {
    product: "bot",
    name: "Coda Bot",
    identifier: desktopIdentifier("bot"),
    slug: "coda",
    cargoFeature: "product-bot",
    dmgName: "macos-arm64-CodaBot.dmg",
    topDirMac: "Coda Bot.app",
    topDirOther: "CodaBot",
    workbenchMode: "installed",
    harnessMode: "installed",
    scienceMode: "installed",
    copyWorkAssets: true,
    copySkills: true,
  },
  work: {
    product: "work",
    name: "Coda for Work",
    identifier: desktopIdentifier("work"),
    slug: "coda-work",
    cargoFeature: "product-work",
    dmgName: "macos-arm64-CodaForWork.dmg",
    topDirMac: "Coda for Work.app",
    topDirOther: "CodaForWork",
    workbenchMode: "bundled",
    harnessMode: "disabled",
    scienceMode: "disabled",
    copyWorkAssets: true,
    copySkills: true,
  },
  harness: {
    product: "harness",
    name: "Coda Harness",
    identifier: desktopIdentifier("harness"),
    slug: "coda-harness",
    cargoFeature: "product-harness",
    dmgName: "macos-arm64-CodaHarness.dmg",
    topDirMac: "Coda Harness.app",
    topDirOther: "CodaHarness",
    workbenchMode: "disabled",
    harnessMode: "bundled",
    scienceMode: "disabled",
    copyWorkAssets: false,
    copySkills: true,
  },
  science: {
    product: "science",
    name: "Coda for Science",
    identifier: desktopIdentifier("science"),
    slug: "coda-science",
    cargoFeature: "product-science",
    dmgName: "macos-arm64-CodaForScience.dmg",
    topDirMac: "Coda for Science.app",
    topDirOther: "CodaForScience",
    workbenchMode: "disabled",
    harnessMode: "disabled",
    scienceMode: "bundled",
    copyWorkAssets: false,
    copySkills: false,
  },
};

export function resolveDesktopProduct(raw = process.env.CODA_APP_PRODUCT): DesktopAppProduct {
  const trimmed = raw?.trim();
  if (!trimmed) return "bot";
  if (trimmed === "bot" || trimmed === "work" || trimmed === "harness" || trimmed === "science") {
    return trimmed;
  }
  throw new Error(`不支持的 CODA_APP_PRODUCT：${trimmed}（仅允许 bot、work、harness、science）`);
}

export function productProfile(product: DesktopAppProduct = resolveDesktopProduct()): DesktopProductProfile {
  return desktopProductProfiles[product];
}

export function productTopDir(product: DesktopAppProduct, os: "macos" | "win" | "linux" | NodeJS.Platform = process.platform): string {
  const profile = desktopProductProfiles[product];
  return os === "macos" || os === "darwin" ? profile.topDirMac : profile.topDirOther;
}

export function productUpdatePrefix(product: DesktopAppProduct, channel: string, platform: string, arch: string): string {
  return product === "bot"
    ? `${channel}-${platform}-${arch}-tauri-`
    : `${channel}-${product}-${platform}-${arch}-tauri-`;
}

export function productEnv(profile: DesktopProductProfile = productProfile(), platform: string = process.platform): Record<string, string> {
  return {
    CODA_APP_PRODUCT: profile.product,
    CODA_APP_IDENTIFIER: desktopIdentifier(profile.product, platform),
    CODA_APP_NAME: profile.name,
  };
}

const currentProfile = productProfile();
const officialUrl = "https://dl.codabot.app/desktop";
const baseUrl = process.env.CODA_DESKTOP_UPDATE_URL ?? officialUrl;
export const updatePublicKeys = process.env.CODA_DESKTOP_UPDATE_PUBLIC_KEYS ?? (baseUrl === officialUrl ? officialKeys : "");

export default {
  app: {
    ...currentProfile,
    version: appVersion,
  },
  release: { baseUrl },
};
