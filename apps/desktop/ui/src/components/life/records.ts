import axios from "axios";
import { ref } from "vue";
import { clientApi } from "@coda/contracts/clientApi";
import type { LifeCommand, LifeResult } from "@coda/contracts/clientPolicy";
import { isDesktop, isModuleWindow, isRemoteConnection } from "@/lib/platform";
import { isStandaloneApp } from "@/lib/appProduct";
import { dispatchSystemNotification } from "@/lib/notifications";

export const lifeAvailable = isDesktop && !isRemoteConnection && !isModuleWindow && !isStandaloneApp;
export const lifeOpen = ref(false);
export const kinds: Record<string, string> = {
  expense: "支出", income: "收入", refund: "退款", transfer: "转账", budget: "预算",
  note: "备忘录", reminder: "提醒", event: "日程",
};
export const cycles: Record<string, string> = {
  once: "不重复", daily: "每天", weekly: "每周", monthly: "每月", yearly: "每年",
};
export const money = (cents: number) => (cents / 100).toLocaleString("zh-CN", { style: "currency", currency: "CNY" });
export const momentLabel = (time: number) => new Date(time).toLocaleString("zh-CN", { dateStyle: "medium", timeStyle: "short" });

export async function lifeRequest(command: LifeCommand): Promise<LifeResult> {
  const { data } = await axios.post<{ code: number; data: LifeResult; message: string }>(
    clientApi.life.path, command, { headers: { "x-coda-workspace": "1", "x-coda-desktop": "1" } },
  );
  if (data.code !== 200) throw new Error(data.message);
  return data.data;
}

export function observeReminders() {
  const open = () => { lifeOpen.value = true; };
  window.addEventListener("coda:open-life", open);
  let checked = Date.now();
  let checking = false;
  const tick = async () => {
    const end = Date.now();
    if (checking || checked >= end) return;
    checking = true;
    try {
      const result = await lifeRequest({ action: "alerts", start: Math.max(checked, end - 86400000), end });
      for (const row of result.items) {
        dispatchSystemNotification(Array.from(row.title).slice(0, 200).join(""), momentLabel(row.at), false);
      }
      checked = end;
    } catch {
      // 休眠或宿主暂不可用时保留上次的投递边界。
    } finally {
      checking = false;
    }
  };
  const timer = window.setInterval(tick, 15000);
  window.addEventListener("focus", tick);
  return () => {
    window.removeEventListener("coda:open-life", open);
    window.clearInterval(timer);
    window.removeEventListener("focus", tick);
  };
}
