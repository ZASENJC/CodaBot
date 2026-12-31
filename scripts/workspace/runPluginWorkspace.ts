// 逐包执行插件工作区或全仓工作区脚本（plugins/nodes、plugins/ext、plugins/teams 或 --allWorkspaces），
// 规避 Linux 大小写敏感文件系统下 `bun run --filter` 无法匹配含大写字母小驼峰目录的问题。
import { spawnSync } from "node:child_process";
import { join, relative } from "node:path";
import { parseArgs } from "node:util";
import { existsSync, lstatSync, readFileSync, rmSync } from "@coda/file";
import { packageDirectories, projectDir, workspacePackages } from "./workspaces";

type PluginGroup = "nodes" | "ext" | "teams";
function isPluginGroup(value: string): value is PluginGroup {
  return value === "nodes" || value === "ext" || value === "teams";
}

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    script: { type: "string", default: "build" },
    nodeEnv: { type: "string" },
    clean: { type: "boolean", default: false },
    allWorkspaces: { type: "boolean", default: false },
    scopePrefix: { type: "string" },
  },
});

if (!values.allWorkspaces && !positionals.length) {
  throw new Error("用法：runPluginWorkspace.ts [--script <name>] [--nodeEnv <env>] [--clean] [--allWorkspaces --scopePrefix @coda/] [<nodes|ext|teams>...]");
}

const scriptName = values.script?.trim() || "build";
const childEnv: NodeJS.ProcessEnv = {
  ...process.env,
  ...(values.nodeEnv ? { NODE_ENV: values.nodeEnv } : {}),
};

const groups: PluginGroup[] = [];
if (!values.allWorkspaces) {
  for (const group of positionals) {
    if (!isPluginGroup(group)) {
      throw new Error(`不支持的插件工作区组：${group}（仅允许 nodes、ext、teams）`);
    }
    groups.push(group);
  }
}

function cleanGroup(group: PluginGroup) {
  if (!values.clean) return;
  const output = group === "teams" ? "agents" : group;
  const root = join(projectDir, "build");
  const dir = join(root, output);
  for (const path of [root, dir]) {
    try {
      if (!lstatSync(path).isDirectory()) throw new Error("构建产物路径不是普通目录，已停止清理");
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") return;
      throw error;
    }
  }
  rmSync(dir, { recursive: true, force: true });
}

if (process.platform !== "linux") {
  for (const group of groups) cleanGroup(group);
  const filterArgs = values.allWorkspaces
    ? ["--filter", `${values.scopePrefix ?? ""}*`]
    : groups.flatMap(group => ["--filter", `./plugins/${group}/*`]);
  const result = spawnSync(process.execPath, ["run", ...filterArgs, scriptName], {
    cwd: projectDir,
    env: childEnv,
    stdio: "inherit",
  });
  if (result.error) {
    throw new Error(`执行 ${scriptName} 失败：${result.error.message}`, { cause: result.error });
  }
  if (result.signal) {
    throw new Error(`执行 ${scriptName} 被信号中止：${result.signal}`);
  }
  process.exit(result.status ?? 0);
}

function runPackageScript(packageDir: string, label: string) {
  const packageJsonPath = join(packageDir, "package.json");
  // 只构建含 package.json 的子目录：已删除插件被忽略的残留（如 node_modules）检出后仍在，否则 bun run 会向上落到根脚本。
  if (!existsSync(packageJsonPath)) return;
  const manifest = JSON.parse(readFileSync(packageJsonPath, "utf8")) as {
    name?: unknown;
    scripts?: Record<string, unknown>;
  };
  if (values.scopePrefix && (typeof manifest.name !== "string" || !manifest.name.startsWith(values.scopePrefix))) {
    return;
  }
  if (typeof manifest.scripts?.[scriptName] !== "string") {
    if (!values.allWorkspaces && scriptName === "build") throw new Error(`${label} 缺少 build 脚本`);
    return;
  }

  const result = spawnSync(process.execPath, ["run", "--cwd", packageDir, scriptName], {
    cwd: projectDir,
    env: childEnv,
    stdio: "inherit",
  });
  if (result.error) {
    throw new Error(`执行 ${label} 的 ${scriptName} 失败：${result.error.message}`, { cause: result.error });
  }
  if (result.signal) {
    throw new Error(`执行 ${label} 的 ${scriptName} 被信号中止：${result.signal}`);
  }
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}

if (values.allWorkspaces) {
  for (const directory of workspacePackages()) {
    runPackageScript(directory, relative(projectDir, directory));
  }
} else {
  for (const group of groups) {
    const groupDir = join(projectDir, "plugins", group);
    if (!existsSync(groupDir)) throw new Error(`插件工作区目录不存在：${groupDir}`);
    cleanGroup(group);
    for (const directory of packageDirectories(groupDir)) {
      runPackageScript(directory, relative(projectDir, directory));
    }
  }
}
