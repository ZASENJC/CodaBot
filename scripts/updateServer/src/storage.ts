import { lstatSync, realpathSync } from "@coda/file";
import { join, relative, resolve } from "node:path";

// 源码和单文件构建分别位于 src/、build/。下载目录和版本快照始终使用同一根。
const serverDir = resolve(import.meta.dir, "..");
const repo = resolve(serverDir, "../..");

function hasDirectory(path: string) {
  const entry = lstatSync(path, { throwIfNoEntry: false });
  if (!entry) return false;
  if (!entry.isDirectory()) throw new Error(`更新服务需要普通目录：${path}`);
  return true;
}

function hasStorage(directory: string) {
  const downloads = hasDirectory(join(directory, "public"));
  const snapshots = hasDirectory(join(directory, "releases"));
  return downloads || snapshots;
}

export function storageDirectory() {
  if (relative(serverDir, join(repo, "scripts", "updateServer")) !== "") return serverDir;

  const previous = join(repo, "apps", "desktop", "updateServer");
  if (!hasDirectory(previous)) return serverDir;
  if (relative(join(realpathSync(repo), "apps", "desktop", "updateServer"), realpathSync(previous)) !== "") {
    throw new Error("旧更新服务目录指向其他位置，请先手动迁移");
  }
  if (!hasStorage(previous)) return serverDir;
  if (hasStorage(serverDir)) {
    throw new Error("新旧更新服务目录都存在本地数据，请先备份并将 public 和 releases 归到同一目录");
  }
  return previous;
}
