// 仓库导航。功能描述只在 featureMap.md 维护，技术目录按需从已有清单读取。
import { readFileSync, readdirSync, existsSync, realpathSync, statSync } from "@coda/file";
import { isAbsolute, join, relative, resolve, sep } from "node:path";

const root = resolve(import.meta.dir, "..");
const read = (file: string) => readFileSync(resolve(root, file), "utf8");
const args = Bun.argv.slice(2);
const mode = args[0]?.startsWith("--") ? args.shift() : undefined;
const sectionFile = mode === "--section" ? args.shift() : undefined;
const terms = args.join(" ").trim().toLowerCase().split(/\s+/).filter(Boolean);
const matches = (value: string) => terms.every(term => value.toLowerCase().includes(term));
/** 命中超过这个数时只列标题，免得宽泛的词输出半张表。 */
const detailLimit = 10;

function location(file: string, label: string) {
  if (!existsSync(resolve(root, file))) return file + "（文件已移动）";
  if (!/^\w+$/.test(label) || statSync(resolve(root, file)).isDirectory()) return file;
  const declaration = new RegExp("\\b(?:fn|struct|trait|enum|static|const|function|class)\\s+" + label + "\\b");
  const line = read(file).split(/\r?\n/).findIndex(text => declaration.test(text));
  return line < 0 ? file : file + ":" + (line + 1);
}

function features() {
  const hits: { title: string; detail: string }[] = [];
  let section = "";
  for (const row of read("docs/featureMap.md").split(/\r?\n/)) {
    if (row.startsWith("## ")) section = row.slice(3);
    if (!row.startsWith("| ") || !row.includes("](../")) continue;
    const [, name, entries, note, reference] = row.split("|").map(cell => cell.trim());
    if (!matches(section + " " + row)) continue;
    const title = section + " / " + name;
    const steps = Array.from(entries.matchAll(/\[([^\]]+)\]\(\.\.\/([^)]+)\)/g), ([, text, file]) => {
      const label = text.replaceAll("`", "");
      return "  " + label + " → " + location(file, label);
    });
    const doc = reference.match(/\((\.{1,2}\/[^)]+)\)/)?.[1] ?? "./docMap.md";
    hits.push({ title, detail: [title, ...steps, "  " + note, "  " + join("docs", doc)].join("\n") });
  }
  if (!terms.length) return hits.map(hit => hit.title);
  // 标题命中的排在前面，只在路径或说明里命中的靠后。
  hits.sort((a, b) => Number(matches(b.title)) - Number(matches(a.title)));
  if (hits.length <= detailLimit) return hits.map(hit => hit.detail);
  return ["命中 " + hits.length + " 项，只列标题。加一个词，或用某行标题再查一次可看入口。", ...hits.map(hit => hit.title)];
}

function routes() {
  const inventory: { routes: { method: string; path: string; source: string }[] } =
    JSON.parse(read("packages/contracts/frontendApi.json"));
  return inventory.routes.map(route => route.method + " " + route.path + " → " + route.source);
}

function tools() {
  const dir = "crates/codaRuntime/src/builtinTools/";
  const source = read(dir + "mod.rs");
  const entries = source.match(/const registeredBuiltinTools[^=]*=\s*&\[([\s\S]*?)\];/)?.[1];
  if (!entries) throw Error("未找到 registeredBuiltinTools，请查看 " + dir + "mod.rs");
  return Array.from(entries.matchAll(/(?:#\[cfg\(feature = "(\w+)"\)\]\s*)?&(\w+)::(\w+),/g),
    ([, feature, name, plugin]) => {
      const file = dir + name + ".rs";
      return name + (feature ? " [" + feature + "]" : "") + " → " + location(file, plugin);
    });
}

type Dependencies = Record<string, string | { path?: string; package?: string }>;
type Manifest = { dependencies?: Dependencies; "build-dependencies"?: Dependencies; "dev-dependencies"?: Dependencies };

function crates() {
  const { workspace } = Bun.TOML.parse(read("Cargo.toml")) as { workspace: { members: string[] } };
  return workspace.members.map(dir => {
    const file = dir + "/Cargo.toml";
    const manifest = Bun.TOML.parse(read(file)) as Manifest & {
      package: { name: string };
      target?: Record<string, Manifest>;
    };
    const local = new Set<string>();
    for (const group of [manifest, ...Object.values(manifest.target ?? {})]) {
      for (const deps of [group.dependencies, group["build-dependencies"], group["dev-dependencies"]]) {
        for (const [name, dep] of Object.entries(deps ?? {})) {
          if (typeof dep !== "string" && dep.path) local.add(dep.package ?? name);
        }
      }
    }
    return manifest.package.name + " (" + file + ") → " + ([...local].sort().join(", ") || "无本地依赖");
  });
}

function packages() {
  const patterns = ["{apps,services,modules,packages,plugins}/*/package.json", "{apps,plugins}/*/*/package.json"];
  return patterns.flatMap(pattern => [...new Bun.Glob(pattern).scanSync({ cwd: root })]).sort()
    .filter(path => !path.includes("node_modules"))
    .map(path => {
      const pkg = JSON.parse(read(path));
      const entry = typeof pkg.exports === "string" ? pkg.exports : pkg.exports?.["."] ?? pkg.main;
      return pkg.name + " → " + path.replaceAll("\\", "/") + (typeof entry === "string" ? " · " + entry : "");
    });
}

/** 抹掉注释、字符串和字符字面量，保留换行，行号不变。 */
function maskRust(source: string) {
  const literal = /\/\/[^\n]*|\/\*[\s\S]*?\*\/|\bb?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[^\n]+?|[^'\\\n])'/g;
  return source.replace(literal, text => text.replace(/[^\n]/g, " "));
}

/** 列出 `crate::name` 与 `crate::{a::b, c}` 指向的顶层模块和所在位置。 */
function crateRefs(source: string) {
  const refs: { name: string; index: number }[] = [];
  for (const match of source.matchAll(/\bcrate::(?:(\w+)|\{)/g)) {
    if (match[1]) {
      refs.push({ name: match[1], index: match.index });
      continue;
    }
    let depth = 1;
    for (const part of source.slice(match.index + match[0].length).matchAll(/[{},]|\w+(?=[^\w]|$)/g)) {
      if (part[0] === "{") depth++;
      else if (part[0] === "}" && --depth === 0) break;
      else if (depth === 1 && /\w/.test(part[0])) {
        const before = source.slice(0, match.index + match[0].length + part.index).trimEnd().at(-1);
        if (before === "{" || before === ",") refs.push({ name: part[0], index: match.index + match[0].length + part.index });
      }
    }
  }
  return refs;
}

// 从源码现算 codaRuntime 顶层模块的引用。只认 crate:: 路径，不展开宏、相对路径和别名，各平台与特性合并统计。
function runtimeDeps() {
  const dir = "crates/codaRuntime/src/";
  const files = (readdirSync(resolve(root, dir), { recursive: true }) as string[])
    .map(file => file.replaceAll("\\", "/")).filter(file => file.endsWith(".rs") && file !== "lib.rs").sort();
  const moduleOf = (file: string) => file.split("/")[0].replace(/\.rs$/, "");
  const modules = [...new Set(files.map(moduleOf))].sort();
  const uses = new Map(modules.map(name => [name, new Map<string, { count: number; at: string }>()]));
  for (const file of files) {
    const from = moduleOf(file);
    const source = maskRust(read(dir + file));
    const seen = new Set([from]);
    for (const { name, index } of crateRefs(source)) {
      if (seen.has(name) || !uses.has(name)) continue;
      seen.add(name);
      const known = uses.get(from)!.get(name);
      if (known) known.count++;
      else uses.get(from)!.set(name, { count: 1, at: dir + file + ":" + source.slice(0, index).split("\n").length });
    }
  }
  const usedBy = (name: string) => modules.filter(other => uses.get(other)!.has(name));
  if (terms.length) {
    const exact = modules.filter(name => name.toLowerCase() === terms.join(" "));
    return (exact.length ? exact : modules.filter(matches)).map(name => {
      const upstream = usedBy(name);
      return [name + " · " + files.filter(file => moduleOf(file) === name).length + " 个文件",
        "  引用它的（" + upstream.length + "）：" + (upstream.join("、") || "无"),
        "  它引用的（" + uses.get(name)!.size + "）：" + (uses.get(name)!.size ? "" : "无"),
        ...[...uses.get(name)!].sort(([a], [b]) => a < b ? -1 : 1)
          .map(([other, { count, at }]) => "    " + other + " · " + count + " 个文件 · " + at)].join("\n");
    });
  }
  const reach = new Map(modules.map(name => {
    const found = new Set<string>();
    const queue = [name];
    for (const next of queue) for (const other of uses.get(next)!.keys()) if (!found.has(other)) { found.add(other); queue.push(other); }
    return [name, found];
  }));
  const cycles = modules.map(name => modules.filter(other => reach.get(name)!.has(other) && reach.get(other)!.has(name)))
    .filter((group, index) => group.length > 1 && group[0] === modules[index]);
  const pairs = modules.flatMap(a => [...uses.get(a)!.keys()].filter(b => a < b && uses.get(b)!.has(a)).map(b => a + " ↔ " + b));
  const total = [...uses.values()].reduce((sum, map) => sum + map.size, 0);
  return [modules.length + " 个顶层模块，" + files.length + " 个文件，" + total + " 条跨模块引用",
    "两两互引（" + pairs.length + "）：" + (pairs.join("、") || "无"),
    ...cycles.map(group => "沿引用能相互到达（" + group.length + "）：" + group.join("、")),
    "模块 · 文件 / 引用它的 / 它引用的",
    ...modules.map(name => [name, files.filter(file => moduleOf(file) === name).length, usedBy(name).length, uses.get(name)!.size])
      .sort((a, b) => Number(b[2]) - Number(a[2])).map(([name, ...counts]) => "  " + name + " · " + counts.join(" / "))];
}

// 只展示唯一命中的章节。目录保留行号，便于在未编号或重名的小节中继续定位。
function section(file: string) {
  if (!file.endsWith(".md") || !existsSync(resolve(root, file))) {
    throw Error("请指定仓库中的 Markdown 文件，如 bun run map --section docs/developerWhitepaper.md 2.4");
  }
  const path = realpathSync(resolve(root, file));
  const local = relative(realpathSync(root), path);
  if (isAbsolute(local) || local.startsWith(".." + sep) || !local.endsWith(".md")) {
    throw Error("只支持仓库内的 Markdown 文件");
  }
  const lines = read(path).split(/\r?\n/);
  const headings: { index: number; level: number; title: string }[] = [];
  let fence = "";
  for (const [index, line] of lines.entries()) {
    const code = line.match(/^ {0,3}(`{3,}|~{3,})/);
    if (code && !fence) fence = code[1];
    else if (fence && code?.[1].startsWith(fence) && line.trim() === code[1]) fence = "";
    if (fence) continue;
    const heading = line.match(/^ {0,3}(#{1,6})\s+(.+)/);
    if (heading) headings.push({ index, level: heading[1].length, title: heading[2].trim() });
  }
  const number = terms.length === 1 && /^\d+(\.\d+)*$/.test(terms[0]);
  const exact = headings.filter(h => h.title.toLowerCase() === terms.join(" "));
  const hits = exact.length ? exact : headings.filter(({ title, level }) => {
    if (!terms.length) return level <= 2;
    return number ? title.split(/\s+/)[0].replace(/\.$/, "") === terms[0] : matches(title);
  });
  const listing = hits.map(h => file + ":" + (h.index + 1) + " " + h.title);
  if (hits.length !== 1 || !terms.length || hits[0].level === 1) return listing;
  const hit = hits[0];
  const next = headings.find(h => h.index > hit.index && h.level <= hit.level);
  return [...listing, lines.slice(hit.index + 1, next?.index).join("\n").trim()];
}

function search() {
  switch (mode) {
    case "--section": return section(sectionFile ?? "");
    case "--routes": return routes().filter(matches);
    case "--crates": return crates().filter(matches);
    case "--tools": return tools().filter(matches);
    case "--deps": return runtimeDeps();
    case "--packages": return packages().filter(matches);
    case undefined: {
      const hits = features();
      if (terms.some(term => term.startsWith("/api/")) || !hits.length) hits.push(...routes().filter(matches));
      return hits;
    }
    default: throw Error("用法：bun run map [--routes | --crates | --tools | --packages | --deps | --section 文档路径] [关键词…]");
  }
}

const results = search();
console.log(results.join("\n") || "没有匹配项，请尝试更短的关键词或查看 docs/featureMap.md。");
