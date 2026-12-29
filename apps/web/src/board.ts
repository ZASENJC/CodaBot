import { toRaw } from "vue";
import type { Edge, Node, ViewportTransform } from "@vue-flow/core";
import type { Account, Kind, Parameters, Task } from "./types";

export type NodeKind = Kind | "text" | "image" | "audio" | "clip";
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

export function owner(account: Account | null) {
  return account ? JSON.stringify([account.issuer, account.tenant, account.id]) : "guest";
}

const database = new Promise<IDBDatabase>((resolve, reject) => {
  const open = indexedDB.open("codaWebCanvas", 2);
  open.onupgradeneeded = event => {
    if (open.result.objectStoreNames.contains("revisions")) return;
    const revisions = open.result.createObjectStore("revisions");
    if (!event.oldVersion) {
      open.result.createObjectStore("boards");
      return;
    }
    const cursor = open.transaction!.objectStore("boards").openCursor();
    cursor.onsuccess = () => {
      const item = cursor.result;
      if (!item) return;
      revisions.put(item.value.revision, item.key);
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

export async function loadBoard(key: string): Promise<Board> {
  const db = await database;
  return new Promise((resolve, reject) => {
    const request = db.transaction("boards").objectStore("boards").get(key);
    request.onsuccess = () => resolve(request.result ?? {
      revision: 0, nextSerial: 1, nodes: [], edges: [], viewport: { x: 0, y: 0, zoom: 1 },
    });
    request.onerror = () => reject(request.error);
  });
}

// 只保存画布结构、参数和本机 Blob。Vue Flow 的布局缓存和预览地址留在页面。
export async function saveBoard(key: string, board: Board) {
  const db = await database;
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
  return new Promise<void>((resolve, reject) => {
    const tx = db.transaction(["boards", "revisions"], "readwrite");
    const store = tx.objectStore("boards");
    const versions = tx.objectStore("revisions");
    const read = versions.get(key);
    read.onsuccess = () => {
      if ((read.result ?? 0) !== board.revision) {
        reject(new Error("另一标签页已修改画布，请保留当前内容后重新载入"));
        tx.abort();
        return;
      }
      try {
        store.put(snapshot, key);
        versions.put(snapshot.revision, key);
      } catch (cause) {
        tx.abort();
        reject(cause);
      }
    };
    tx.oncomplete = () => resolve();
    tx.onabort = () => reject(tx.error ?? new Error("画布保存中断"));
  });
}

export function sourceBlob(card: Card) {
  return card.file ?? card.image ?? card.outputs[card.outputIndex ?? card.outputs.length - 1];
}
