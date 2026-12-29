import type { IdentitySession } from "@coda/identity/types";
import type { RelayDatabase } from "./database";

// 浏览器接力入口设置：与桌面设置同一结构，按用户整份保存。只在本机有意义的字段不保存，避免误导页面。
const localOnlyKeys = ["mcp", "desktopUpdateSource", "desktopUpdateCustomUrl", "agentSystemPrompt", "tide"];
export const maxWorkbenchSettingsBytes = 512 * 1024;

export function createWorkbenchSettings({ db }: RelayDatabase) {
  function owner(session: IdentitySession) {
    const { issuer, tenant, subject } = session.profile;
    if (!tenant || !subject || subject !== session.userId) throw Object.assign(new Error("登录身份无效"), { status: 401 });
    return JSON.stringify([issuer, tenant, subject]);
  }

  function get(session: IdentitySession): Record<string, unknown> {
    const row = db.query<{ data: string }, [string]>("SELECT data FROM workbenchSettings WHERE owner=?").get(owner(session));
    const parsed = row ? JSON.parse(row.data) as Record<string, unknown> : {};
    delete parsed.tide;
    return parsed;
  }

  function save(session: IdentitySession, settings: Record<string, unknown>) {
    return db.transaction(() => {
      const value = Object.fromEntries(Object.entries(settings).filter(([key]) => !localOnlyKeys.includes(key)));
      const data = JSON.stringify(value);
      if (Buffer.byteLength(data) > maxWorkbenchSettingsBytes) throw Object.assign(new Error("设置内容过大，请清理后再保存"), { status: 413 });
      const key = owner(session);
      db.query("INSERT INTO workbenchSettings(owner,data,updatedAt) VALUES(?,?,?) ON CONFLICT(owner) DO UPDATE SET data=excluded.data,updatedAt=excluded.updatedAt")
        .run(key, data, Date.now());
      return value;
    })();
  }

  return { get, save };
}
