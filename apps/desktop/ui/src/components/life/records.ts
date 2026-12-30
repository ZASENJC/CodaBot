import axios from "axios";
import { ref, watch } from "vue";
import { appMode } from "@/lib/appMode";
import { toast } from "@/components/ui/toast";
import { clientApi } from "@coda/contracts/clientApi";
import type { LifeCommand, LifeResult } from "@coda/contracts/clientPolicy";
import { isDesktop, isModuleWindow, isRemoteConnection } from "@/lib/platform";
import { isStandaloneApp } from "@/lib/appProduct";
import { dispatchSystemNotification } from "@/lib/notifications";

export const lifeAvailable = isDesktop && !isRemoteConnection && !isModuleWindow && !isStandaloneApp;
export const lifeOpen = ref(false);
export const kinds: Record<string, string> = {
  expense: "支出", income: "收入", refund: "退款", transfer: "转账", budget: "预算",
  note: "备忘录", reminder: "提醒", event: "日程", later: "稍后处理",
  subscription: "订阅", deadline: "到期管理", shopping: "购物清单", parcel: "快递",
  parking: "停车", place: "地点收藏", belonging: "物品", voice: "语音收集箱", scan: "扫描件",
};
export const sections = [
  { label: "账本", types: ["expense", "income", "transfer", "refund", "budget"] },
  { label: "记录与日程", types: ["note", "reminder", "event", "later"] },
  { label: "费用与期限", types: ["subscription", "deadline"] },
  { label: "购物与物品", types: ["shopping", "parcel", "belonging"] },
  { label: "出行", types: ["parking", "place"] },
  { label: "收纳", types: ["voice", "scan"] },
];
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
  const seen = new Set<string>();
  const arrivals = async () => {
    try {
      const { items } = await lifeRequest({ action: "list", kind: "later", limit: 1000 });
      const due = items.filter(item => !item.done && !item.conflict && item.revision && !seen.has(item.revision)
        && (item.target === "desktop" || item.target === appMode.value));
      if (!due.length) return;
      for (const row of due) if (row.revision) seen.add(row.revision);
      const label = "生活 · " + due.length + " 项稍后处理";
      toast.info(label + " · " + due[0].title);
      dispatchSystemNotification(label, due[0].title, false);
    } catch {
      // 启动过程中宿主可能还未就绪，随下一次提醒刷新。
    }
  };
  const stop = watch(appMode, arrivals, { immediate: true });
  let stamp: string | undefined;
  let checked = Date.now();
  let checking = false;
  const tick = async () => {
    const end = Date.now();
    if (checking || checked >= end) return;
    checking = true;
    try {
      const result = await lifeRequest({ action: "alerts", start: Math.max(checked, end - 86400000), end });
      if (stamp !== result.stamp) {
        stamp = result.stamp;
        void arrivals();
      }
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
    stop();
    window.clearInterval(timer);
    window.removeEventListener("focus", tick);
  };
}
