import axios from "axios";
import { ref, shallowRef, watch } from "vue";
import { appMode } from "@/lib/appMode";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { clientApi } from "@coda/contracts/clientApi";
import type { LifeCategory, LifeCommand, LifeEntry, LifeReceiptTarget, LifeResult, LifeWallet } from "@coda/contracts/clientPolicy";
import { isDesktop, isModuleWindow, isRemoteConnection } from "@/lib/platform";
import { isStandaloneApp } from "@/lib/appProduct";
import { dispatchSystemNotification, systemNotificationPermission } from "@/lib/notifications";

export const lifeAvailable = isDesktop && !isRemoteConnection && !isModuleWindow && !isStandaloneApp;
export const lifeOpen = ref(false);
export const lifeStamp = ref<string>();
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
export const isBill = (kind: string) => ["expense", "income", "refund", "transfer"].includes(kind);

// 与主窗口同寿命。通知只保存定位、撤销凭据和允许展示的摘要，不持有截图或编辑草稿。
export type ReceiptNotice = Readonly<LifeReceiptTarget & {
  pending?: boolean; label: string; amount?: string;
}>;
export const receiptNotices = shallowRef<ReceiptNotice[]>([]);
export const requestedReceipt = shallowRef<ReceiptNotice>();
let receiptNumber = 0;

function rememberReceipt(item: LifeEntry, undoId: string | undefined, showAmount: boolean): ReceiptNotice {
  if (!item.id || !item.revision) throw new Error("请刷新账本核对本次记账结果");
  const notice = {
    id: item.id, revision: item.revision, undoId, pending: !!item.pending,
    label: "通知 " + ++receiptNumber + " · " + (item.pending ? "账单待确认" : "已记入主钱包"),
    amount: showAmount && item.cents ? kinds[item.kind] + " · " + money(item.cents) : undefined,
  };
  receiptNotices.value = [notice, ...receiptNotices.value].slice(0, 100);
  return notice;
}

export function notifyReceipt(item: LifeEntry, undoId: string | undefined, showAmount: boolean) {
  const notice = rememberReceipt(item, undoId, showAmount);
  const open = () => {
    if (!lifeAvailable) return;
    requestedReceipt.value = notice;
    lifeOpen.value = true;
  };
  const message = [notice.label, notice.amount].filter(Boolean).join(" · ");
  const title = "生活 · 智能记账";
  toast.info({ title, message, onClick: open, showClose: true });
  void systemNotificationPermission().then(permission => {
    if (permission === "granted" && receiptNotices.value.includes(notice)) {
      const { id, revision, undoId } = notice;
      dispatchSystemNotification(title, message, false, open, { id, revision, undoId });
    }
  });
  return notice;
}

export function updateReceipts(command: LifeCommand, result: LifeResult) {
  if (command.action === "undo") {
    receiptNotices.value = receiptNotices.value.filter(row => row.undoId !== command.text);
    return;
  }
  if (command.action === "delete") {
    receiptNotices.value = receiptNotices.value.filter(row => !command.items?.some(item => item.id === row.id));
    return;
  }
  if (command.action !== "save" || command.items?.length !== 1 || result.items.length !== 1) return;
  const previous = command.items[0];
  const saved = result.items[0];
  if (saved.transferPeer || saved.id !== previous.id || !saved.revision) return;
  const original = receiptNotices.value.find(row => row.id === previous.id && row.revision === previous.revision);
  // 待确认账单保存后是另一批操作，单列应用内回执，原通知不能改绑。
  if (original?.pending) rememberReceipt(saved, result.undoId, !!original.amount);
}

export function categoryLabel(categories: LifeCategory[], id?: string) {
  const category = categories.find(row => row.id === id);
  if (!category) return "";
  const parent = categories.find(row => row.id === category.parentId);
  return parent ? parent.name + " / " + category.name : category.name;
}

export function billCategoryLabel(item: LifeEntry, categories: LifeCategory[]) {
  return categoryLabel(categories, item.categoryId) || [item.category, item.subcategory].filter(Boolean).join(" / ");
}

export function billLabel(item: LifeEntry, categories: LifeCategory[], rows?: LifeEntry[]) {
  // 退款保存的分类可能早于原支出的修订。原支出不在本页时，打开详情再读取。
  const source = item.refundOf
    ? rows?.find(row => row.id === item.refundOf && row.kind === "expense" && !row.pending && !row.conflict)
    : item;
  const category = source && billCategoryLabel(source, categories);
  return [item.pending && "待确认", kinds[item.kind], item.refundOf && "分类跟随原支出",
    category, item.counterparty, item.purpose].filter(Boolean).join(" · ");
}

export function lifeError(error: unknown) {
  toast.error(error instanceof Error ? error.message : "生活操作失败");
}

export async function confirmLife(message: string, action: string) {
  try {
    await confirmDialog.confirm(message, "生活", { confirmButtonText: action, cancelButtonText: "取消" });
    return true;
  } catch { return false; }
}

export async function lifeRequest(command: LifeCommand): Promise<LifeResult> {
  try {
    const { data } = await axios.post<{ code: number; data: LifeResult; message: string }>(
      clientApi.life.path, command, { headers: { "x-coda-workspace": "1", "x-coda-desktop": "1" } },
    );
    if (data.code !== 200) throw new Error(data.message);
    return data.data;
  } catch (error) {
    if (axios.isAxiosError(error) && error.response?.data?.message) throw new Error(error.response.data.message);
    throw error;
  }
}

// 按表单保留未收到成功回执的请求，原样重试时复用标识。
export function createLifeWriter() {
  let previous: { key: string; id: string } | undefined;
  return async (command: LifeCommand) => {
    const key = JSON.stringify(command);
    if (previous?.key !== key) previous = { key, id: crypto.randomUUID() };
    const result = await lifeRequest({ ...command, requestId: previous.id });
    previous = undefined;
    return result;
  };
}

export type SavedWallet = LifeWallet & { id: string; revision: string };

export async function listWallets() {
  const wallets: SavedWallet[] = [];
  const limit = 1000;
  for (;;) {
    const data = await lifeRequest({ action: "walletList", offset: wallets.length, limit });
    for (const wallet of data.wallets ?? []) {
      if (!wallet.id || !wallet.revision) throw new Error("子钱包版本不完整，请刷新");
      wallets.push({ ...wallet, id: wallet.id, revision: wallet.revision });
    }
    if (wallets.length >= data.total) return wallets;
    if (!data.wallets?.length) throw new Error("子钱包列表已变化，请刷新");
  }
}

export function localDateTime(time?: number) {
  if (time == null || !Number.isFinite(time)) return "";
  const date = new Date(time);
  return new Date(time - date.getTimezoneOffset() * 60000).toISOString().slice(0, -1);
}

export function observeReminders() {
  const open = (event: Event) => {
    if (!lifeAvailable) return;
    const target = (event as CustomEvent<{ receipt?: LifeReceiptTarget }>).detail?.receipt;
    if (target?.id && target.revision) {
      const notice = receiptNotices.value.find(row => row.id === target.id
        && row.revision === target.revision && row.undoId === target.undoId);
      requestedReceipt.value = notice ?? { ...target, label: "记账通知 " + ++receiptNumber };
      if (!notice) receiptNotices.value = [requestedReceipt.value, ...receiptNotices.value].slice(0, 100);
    }
    lifeOpen.value = true;
  };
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
  let checked = Date.now();
  let checking = false;
  const tick = async () => {
    const end = Date.now();
    if (checking || checked >= end) return;
    checking = true;
    try {
      const result = await lifeRequest({ action: "alerts", start: Math.max(checked, end - 86400000), end });
      if (lifeStamp.value !== result.stamp) {
        lifeStamp.value = result.stamp;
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
