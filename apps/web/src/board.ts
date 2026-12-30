import { toRaw } from "vue";
import type { Edge, Node, ViewportTransform } from "@vue-flow/core";
import type { Account, Kind, Parameters, Task } from "./types";

export type NodeKind = Kind | "text" | "image" | "audio" | "clip";
// 各种生成节点接受哪些素材，文本都可以连。
export const accepts: Record<Kind, string[]> = { picture: ["image"], music: ["audio"], video: ["image", "audio", "video"] };
export const isGenerator = (kind: NodeKind): kind is Kind => Object.hasOwn(accepts, kind);
export type Card = {
  serial: number;
  kind: NodeKind;
  params: Parameters;
  image?: File;
  file?: File;
  outputIndex?: number;
  task?: Task;
  pending?: { requestId: string; params: Parameters; files: Blob[] };
  outputs: Blob[];
};
export type Graph = { nodes: Node<Card>[]; edges: Edge[] };
export type Board = Graph & { revision: number; nextSerial: number; viewport: ViewportTransform };

// 列表信息与画布内容分开存放，首页列出画布时不读正文。
export type BoardEntry = { id: string; name: string; openedAt: number; revision: number };
// 同一浏览器里按身份分区，分区内按编号区分画布。
export type BoardKey = [space: string, id: string];

export function owner(account: Account | null) {
  return account ? JSON.stringify([account.issuer, account.tenant, account.id]) : "guest";
}

const database = new Promise<IDBDatabase>((resolve, reject) => {
  const open = indexedDB.open("codaWebCanvas", 3);
  open.onupgradeneeded = () => {
    const { result: db, transaction } = open;
    const entries = db.createObjectStore("entries");
    if (db.objectStoreNames.contains("revisions")) db.deleteObjectStore("revisions");
    if (!db.objectStoreNames.contains("boards")) {
      db.createObjectStore("boards");
      return;
    }
    // 旧版每个身份只有一张画布，直接以身份作键，这里移到新键下。没有节点的不用保留。
    const boards = transaction!.objectStore("boards");
    const cursor = boards.openCursor();
    cursor.onsuccess = () => {
      const item = cursor.result;
      if (!item) return;
      if (typeof item.key === "string") {
        if (item.value.nodes.length) {
          const id = crypto.randomUUID();
          boards.put(item.value, [item.key, id]);
          entries.put({ id, name: nextName([]), openedAt: Date.now(), revision: item.value.revision }, [item.key, id]);
        }
        item.delete();
      }
      item.continue();
    };
  };
  open.onblocked = () => reject(new Error("请关闭其他旧版画布页面后重新载入"));
  open.onsuccess = () => {
    open.result.onversionchange = () => open.result.close();
    resolve(open.result);
  };
  open.onerror = () => reject(open.error);
});

function result<T>(request: IDBRequest<T>) {
  return new Promise<T>((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

// 在一次事务里读写列表与内容，回调抛错时整体撤销。
async function change<T>(action: (entries: IDBObjectStore, boards: IDBObjectStore) => Promise<T>) {
  const db = await database;
  const tx = db.transaction(["entries", "boards"], "readwrite");
  const done = new Promise<void>((resolve, reject) => {
    tx.oncomplete = () => resolve();
    tx.onabort = () => reject(tx.error ?? new Error("画布保存中断"));
  });
  try {
    const value = await action(tx.objectStore("entries"), tx.objectStore("boards"));
    await done;
    return value;
  } catch (cause) {
    done.catch(() => {});
    try { tx.abort(); } catch { /* 事务已经结束。 */ }
    throw cause;
  }
}

function blankBoard(): Board {
  return { revision: 0, nextSerial: 1, nodes: [], edges: [], viewport: { x: 0, y: 0, zoom: 1 } };
}

export function nextName(entries: readonly BoardEntry[]) {
  const names = new Set(entries.map(item => item.name));
  let number = 1;
  while (names.has(`画布 ${number}`)) number++;
  return `画布 ${number}`;
}

// 最近打开的在前，与桌面 Work 首页一致。
export async function listBoards(space: string): Promise<BoardEntry[]> {
  const db = await database;
  const entries: BoardEntry[] = await result(db.transaction("entries").objectStore("entries").getAll(IDBKeyRange.bound([space], [space, []])));
  return entries.sort((left, right) => right.openedAt - left.openedAt);
}

export async function loadBoard(key: BoardKey): Promise<Board | undefined> {
  const db = await database;
  return result(db.transaction("boards").objectStore("boards").get(key));
}

export async function createBoard(space: string, name: string, board = blankBoard()) {
  const entry: BoardEntry = { id: crypto.randomUUID(), name, openedAt: Date.now(), revision: 0 };
  await change(async (entries, boards) => {
    entries.put(entry, [space, entry.id]);
    boards.put({ ...board, revision: 0 }, [space, entry.id]);
  });
  return entry;
}

export function openBoard(key: BoardKey) {
  return change(async (entries, boards) => {
    const entry: BoardEntry | undefined = await result(entries.get(key));
    const board: Board | undefined = await result(boards.get(key));
    if (!entry || !board) return;
    entries.put({ ...entry, openedAt: Date.now() }, key);
    return board;
  });
}

export function renameBoard(key: BoardKey, name: string) {
  return change(async entries => {
    const entry: BoardEntry | undefined = await result(entries.get(key));
    if (!entry) throw new Error("画布已在另一标签页删除");
    entries.put({ ...entry, name }, key);
  });
}

export function removeBoard(key: BoardKey) {
  return change(async (entries, boards) => {
    entries.delete(key);
    boards.delete(key);
  });
}

// 只保存画布结构、参数和本机 Blob。Vue Flow 的布局缓存和预览地址留在页面。
export function saveBoard(key: BoardKey, board: Board) {
  const snapshot: Board = {
    ...board,
    nodes: board.nodes.map(node => ({
      ...node,
      data: { ...toRaw(node.data!), params: { ...node.data!.params },
        task: node.data!.task && { ...node.data!.task },
        pending: node.data!.pending && toRaw(node.data!.pending),
        outputs: [...node.data!.outputs] },
    })),
    revision: board.revision + 1,
  };
  return change(async (entries, boards) => {
    const entry: BoardEntry | undefined = await result(entries.get(key));
    if (!entry) throw new Error("画布已在另一标签页删除，请保留当前内容后重新载入");
    if (entry.revision !== board.revision) throw new Error("另一标签页已修改画布，请保留当前内容后重新载入");
    boards.put(snapshot, key);
    entries.put({ ...entry, revision: snapshot.revision }, key);
  });
}

export function sourceBlob(card: Card) {
  return card.file ?? card.image ?? card.outputs[card.outputIndex ?? card.outputs.length - 1];
}
