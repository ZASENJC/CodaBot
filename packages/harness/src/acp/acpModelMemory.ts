import type { LocalAcpVendor } from "@coda/contracts/harnessAcp";

// 按供应商与工程目录记住所选模型与强度，新会话建好后先切到记住的值。
export type RememberedChoice = { model?: string; effort?: string };
const memoryKey = (directory: string, vendor: LocalAcpVendor = "dsh") => `coda.harness.${vendor}.model:${directory}`;

/** 按供应商与工程目录记住的模型（值原样保存）与强度；读不到或存储不可用返回空。 */
export function readRememberedChoice(directory: string, vendor: LocalAcpVendor = "dsh"): RememberedChoice | null {
  if (!directory) return null;
  try {
    const parsed: unknown = JSON.parse(globalThis.localStorage?.getItem(memoryKey(directory, vendor)) ?? "null");
    if (!parsed || typeof parsed !== "object") return null;
    const { model, effort } = parsed as RememberedChoice;
    return {
      model: typeof model === "string" && model ? model : undefined,
      effort: typeof effort === "string" && effort ? effort : undefined,
    };
  } catch {
    return null;
  }
}

export function writeRememberedChoice(directory: string, choice: RememberedChoice, vendor: LocalAcpVendor = "dsh") {
  if (!directory) return;
  try {
    globalThis.localStorage?.setItem(memoryKey(directory, vendor), JSON.stringify({ model: choice.model, effort: choice.effort }));
  } catch {
    // 存储不可用时只在本次生效。
  }
}
