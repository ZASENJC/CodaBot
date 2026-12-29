import { existsSync, readdirSync, readFileSync } from "@coda/file";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const projectDir = resolve(dirname(fileURLToPath(import.meta.url)), "../..");

// 根工作区同时登记独立目录和一层通配目录。忽略删除插件后留下的依赖目录。
export function workspacePackages() {
  const { workspaces } = JSON.parse(readFileSync(join(projectDir, "package.json"), "utf8")) as {
    workspaces: string[];
  };
  const packages = new Set<string>();
  for (const pattern of workspaces) {
    if (!pattern.endsWith("/*")) {
      const directory = resolve(projectDir, pattern);
      if (existsSync(join(directory, "package.json"))) packages.add(directory);
      continue;
    }
    const parent = resolve(projectDir, pattern.slice(0, -2));
    if (!existsSync(parent)) continue;
    for (const directory of packageDirectories(parent)) packages.add(directory);
  }
  return [...packages];
}

export function packageDirectories(parent: string) {
  return readdirSync(parent, { withFileTypes: true })
    .filter(entry => entry.isDirectory() && entry.name !== "node_modules")
    .map(entry => join(parent, entry.name))
    .filter(directory => existsSync(join(directory, "package.json")))
    .sort((left, right) => left.localeCompare(right));
}
