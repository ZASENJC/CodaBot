import { Database } from "bun:sqlite";
import { createCipheriv, createDecipheriv, randomBytes } from "node:crypto";
import { resolve } from "node:path";
import { chmod, lstat, mkdir } from "@coda/file";
import type { IdentitySession, IdentityStore, StoredIdentityChallenge } from "@coda/identity/types";

const settingsSchema = `
CREATE TABLE workbenchSettings (owner TEXT PRIMARY KEY, data TEXT NOT NULL, updatedAt INTEGER NOT NULL);
PRAGMA user_version = 2;
`;

const initialSchema = `
CREATE TABLE storageKey (id INTEGER PRIMARY KEY CHECK(id=1), sealed TEXT NOT NULL);
CREATE TABLE users (id TEXT PRIMARY KEY);
CREATE TABLE sessions (id TEXT PRIMARY KEY, userId TEXT NOT NULL REFERENCES users(id), sealed TEXT NOT NULL, expiresAt INTEGER NOT NULL);
CREATE INDEX sessionsExpiry ON sessions(expiresAt);
CREATE TABLE loginFlows (id TEXT PRIMARY KEY, sealed TEXT NOT NULL, expiresAt INTEGER NOT NULL);
CREATE TABLE consumedEnters (nonce TEXT PRIMARY KEY, expiresAt INTEGER NOT NULL);
${settingsSchema}
`;

export async function createRelayDatabase(dataDirectory: string, secret: string) {
  if (!/^[a-f0-9]{64}$/i.test(secret)) throw new Error("CODA_CLOUD_SECRET 必须为固定的 32 字节十六进制密钥");
  const key = Buffer.from(secret, "hex");
  const directory = resolve(dataDirectory, "relayBrowser");
  await mkdir(directory, { recursive: true, mode: 0o700 });
  if ((await lstat(directory)).isSymbolicLink()) throw new Error("浏览器接力数据目录不能是符号链接");
  await chmod(directory, 0o700);
  const path = resolve(directory, "state.sqlite");
  const leasePath = resolve(directory, "runtime.sqlite");
  const leaseInfo = await lstat(leasePath).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return null; throw error; });
  if (leaseInfo && (!leaseInfo.isFile() || leaseInfo.isSymbolicLink())) throw new Error("浏览器接力运行锁必须是普通文件");
  const lease = new Database(leasePath, { create: true });
  try { await chmod(leasePath, 0o600); lease.exec("PRAGMA busy_timeout=0; BEGIN EXCLUSIVE;"); }
  catch { lease.close(); throw new Error("同一浏览器接力数据目录只允许一个服务进程"); }
  const info = await lstat(path).catch((error: NodeJS.ErrnoException) => { if (error.code === "ENOENT") return null; throw error; });
  if (info && (!info.isFile() || info.isSymbolicLink())) { lease.close(); throw new Error("浏览器接力数据库必须是普通文件"); }
  let db: Database;
  try { db = new Database(path, { create: true, strict: true }); }
  catch (error) { lease.close(); throw error; }
  try {
    await chmod(path, 0o600);
    db.exec("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA busy_timeout = 5000;");
    const version = db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version;
    if (version === 0) db.transaction(() => db.exec(initialSchema))();
    else if (version !== 1 && version !== 2) throw new Error("浏览器接力数据库版本不兼容，未修改数据");
  } catch (error) { db.close(); lease.close(); throw error; }

  function seal(value: unknown, context: string) {
    const nonce = randomBytes(12);
    const cipher = createCipheriv("aes-256-gcm", key, nonce);
    cipher.setAAD(Buffer.from(context));
    const bytes = Buffer.concat([cipher.update(JSON.stringify(value), "utf8"), cipher.final()]);
    return [nonce, cipher.getAuthTag(), bytes].map(item => item.toString("base64")).join(".");
  }

  function unseal<T>(value: string, context: string): T {
    try {
      const [nonce, tag, bytes] = value.split(".").map(item => Buffer.from(item, "base64"));
      const decipher = createDecipheriv("aes-256-gcm", key, nonce!);
      decipher.setAAD(Buffer.from(context));
      decipher.setAuthTag(tag!);
      return JSON.parse(Buffer.concat([decipher.update(bytes!), decipher.final()]).toString("utf8"));
    } catch { throw Object.assign(new Error("私有记录解密失败，请检查服务端密钥"), { status: 503 }); }
  }

  // 启动即验证密钥，避免运行后才发现无法读取密封记录。
  try {
    const marker = db.query<{ sealed: string }, []>("SELECT sealed FROM storageKey WHERE id=1").get();
    if (marker) unseal(marker.sealed, "storageKey");
    else db.query("INSERT INTO storageKey(id, sealed) VALUES(1, ?)").run(seal({ version: 1 }, "storageKey"));
    if (db.query<{ user_version: number }, []>("PRAGMA user_version").get()!.user_version === 1) {
      // 旧设置只有用户标识，缺少租户信息。原表原样保留，避免把历史设置分给错误的账号。
      db.transaction(() => {
        db.exec("ALTER TABLE workbenchSettings RENAME TO unscopedSettings");
        db.exec(settingsSchema);
      })();
    }
  } catch (error) { db.close(); lease.close(); throw error; }
  db.query("DELETE FROM sessions WHERE expiresAt <= ?").run(Date.now());
  db.query("DELETE FROM loginFlows WHERE expiresAt <= ?").run(Date.now());

  function upsertShadowUser(id: string) {
    db.query("INSERT INTO users(id) VALUES(?) ON CONFLICT(id) DO NOTHING").run(id);
  }

  const identityStore: IdentityStore = {
    async getSession(id) {
      const row = db.query<{ sealed: string }, [string]>("SELECT sealed FROM sessions WHERE id=?").get(id);
      return row ? unseal<IdentitySession>(row.sealed, `sessions:${id}`) : undefined;
    },
    async saveSession(session, create = false) {
      return db.transaction(() => {
        if (create) {
          upsertShadowUser(session.userId);
          db.query("INSERT INTO sessions(id,userId,sealed,expiresAt) VALUES(?,?,?,?)").run(session.id, session.userId, seal(session, `sessions:${session.id}`), session.expiresAt);
          return true;
        }
        return db.query("UPDATE sessions SET sealed=?,expiresAt=? WHERE id=? AND userId=?")
          .run(seal(session, `sessions:${session.id}`), session.expiresAt, session.id, session.userId).changes === 1;
      })();
    },
    async deleteSession(id) { db.query("DELETE FROM sessions WHERE id=?").run(id); },
    async getChallenge(id) {
      const row = db.query<{ sealed: string }, [string]>("SELECT sealed FROM loginFlows WHERE id=?").get(id);
      return row ? unseal<StoredIdentityChallenge>(row.sealed, `loginFlows:${id}`) : undefined;
    },
    async saveChallenge(flow) {
      db.query("INSERT INTO loginFlows(id,sealed,expiresAt) VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET sealed=excluded.sealed, expiresAt=excluded.expiresAt")
        .run(flow.id, seal(flow, `loginFlows:${flow.id}`), flow.challenge.expiresAt);
    },
    async deleteChallenge(id) { db.query("DELETE FROM loginFlows WHERE id=?").run(id); },
  };

  // 单条唯一插入决定首次消费，重启和并发进入都不能复用旧链接。
  function consumeEnter(nonce: string, expiresAt: number) {
    const now = Date.now();
    if (expiresAt <= now) return false;
    db.query("DELETE FROM consumedEnters WHERE expiresAt <= ?").run(now);
    return db.query("INSERT OR IGNORE INTO consumedEnters(nonce,expiresAt) VALUES(?,?)").run(nonce, expiresAt).changes === 1;
  }

  return { db, identityStore, consumeEnter, close: () => { db.close(); lease.close(); } };
}

export type RelayDatabase = Awaited<ReturnType<typeof createRelayDatabase>>;
