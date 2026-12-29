import axios from "axios";
import { shallowRef, type InjectionKey, type Ref } from "vue";
import { clientApi } from "@coda/contracts/clientApi";
import type { ClientPermissionRule, ClientPermissions, ClientToolPermission } from "@coda/contracts/clientPolicy";

export const conversationAccess: InjectionKey<{
  file: Readonly<Ref<string>>;
  kernel: Readonly<Ref<"codex" | "codexCoda" | "agy" | undefined>>;
  choice: Ref<ClientToolPermission>;
  locked: Readonly<Ref<boolean>>;
}> = Symbol("conversationAccess");

export const permissions = shallowRef<ClientPermissions>({ rules: [], history: [] });
let queue = Promise.resolve();

export function permissionRule(kind: string, key: string) {
  return permissions.value.rules.find(row => row.kind === kind && row.key === key)?.value ?? "inherit";
}

// 每次只提交变更的一项，等待宿主返回有效规则后再更新同一窗口中的盾牌与设置。
export function syncPermissions(change?: ClientPermissionRule) {
  const run = queue.then(async () => {
    const endpoint = change ? clientApi.permissionsSave : clientApi.permissionsGet;
    const { data } = await axios.request<{ code: number; data: ClientPermissions; message?: string }>({
      method: endpoint.method,
      url: endpoint.path,
      data: change,
      headers: { "x-coda-workspace": "1", "x-coda-desktop": "1" },
    });
    if (data.code !== 200) throw new Error(data.message || "读取权限失败");
    permissions.value = data.data;
    if (change) window.dispatchEvent(new Event("coda:settings-saved"));
  });
  queue = run.catch(() => {});
  return run;
}
