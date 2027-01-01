import { splitModelId } from "./customModel";
import { isGenericAcpVendor } from "./harnessAcp";
import type { AcpConfigChoice, AcpConfigOption, AcpRouterRoute, AcpRouterStatus, AcpVendor, LocalAcpVendor } from "./harnessAcp";
import { createModelNamer, isLinkedModel, offlineModelHint, type CatalogEntry, type ModelName } from "./modelCatalog";

// 外部内核模型列表的纯逻辑，Harness 与 Science 共用：把后端展平的模型选项按来源和分组分区、判断 Coda 分区能不能用，
// 取真实模型 ID 给图标，以及选中后怎么写。分组与命名的规则在 `modelCatalog.ts`。

/** `dsh` 的模型选项值是 JSON 编码的 `["路由","模型"]`：显示与取图标时才拆开，发回后端一律用原值。 */
export function parseModelValue(value: string): { route: string; model: string } | null {
  if (!value.startsWith("[")) return null;
  try {
    const parsed: unknown = JSON.parse(value);
    if (Array.isArray(parsed) && parsed.length === 2 && typeof parsed[0] === "string" && typeof parsed[1] === "string") {
      return { route: parsed[0], model: parsed[1] };
    }
  } catch {
    // 不是 JSON 就按普通值处理。
  }
  return null;
}

/** 给 `modelIcon` 用的真实模型 ID：去掉路由、自定义供应商前缀和分组后缀。 */
export function modelIconName(value: string): string {
  return splitModelId(parseModelValue(value)?.model ?? value).modelId;
}

export const isModelOption = (option: AcpConfigOption) => option.id === "model" || option.category === "model";
export const isEffortOption = (option: AcpConfigOption) => option.id === "thought_level" || option.id === "reasoning_effort" || option.category === "thought_level";
export const findModelOption = (options: readonly AcpConfigOption[]) => options.find(isModelOption);
export const findEffortOption = (options: readonly AcpConfigOption[]) => options.find(isEffortOption);

const codaRouteTitles = { coda: "Coda 账号模型", "coda-custom": "Coda 自定义模型" } as const;
const ownTitles: Record<AcpVendor, string> = {
  agy: "Antigravity 自带",
  dsh: "DeepSeek Harness 自带",
  codex: "Codex 自带",
  grok: "Grok Build 自带",
  claude: "Claude Code 自带",
};
export const codaMergedTitle = "Coda 模型";

export type ModelBlock = {
  reason: string;
  /** 能由用户自己解决时给入口：登录 Coda 账号、去设置添加供应商、登录 Codex。 */
  action?: "login" | "providers" | "loginCodex";
};
export type ModelRow = {
  choice: AcpConfigChoice;
  /** 当前所选模型已不在 Coda 目录里（`dsh` 保留选择并把它排在分组最前）。 */
  stale: boolean;
  /** 只因「当前所选」被兜底塞进列表、实际未必可用（见 `unverifiedOwnGroup`）：照常显示，但不算「有可用模型」。 */
  unverified?: boolean;
};
export type ModelSection = {
  key: string;
  /** 来源：Coda 账号模型、Coda 自定义模型、内核自带。同一来源的几个分区共用一个标题。 */
  title: string;
  /** 来源下面的分组：站点分组、自定义供应商或内核自己的分组。没有分组信息时为空。 */
  caption?: string;
  /** Coda 分区不可用时的原因；分区置灰。 */
  block?: ModelBlock;
  rows: ModelRow[];
};

const pluginReasons: Record<Exclude<AcpRouterStatus["state"], "connected">, string> = {
  pending: "模型路由插件正在连接，稍后会出现 Coda 模型",
  notLoaded: "模型路由插件没有连上 Coda，Coda 模型暂不可用",
  disabled: "当前环境没有 Coda 模型桥，Coda 模型暂不可用",
};

/** 插件没连上时整体不可用的原因；已连上返回空串。 */
export function pluginBlockReason(router: AcpRouterStatus | undefined): string {
  return router && router.state !== "connected" ? pluginReasons[router.state] : "";
}

/** 单条 Coda 路由的可用性：可用返回 null。 */
export function routeBlock(route: AcpRouterRoute | undefined): ModelBlock | null {
  if (!route) return { reason: "路由没有注册，Coda 模型暂不可用" };
  if (route.collision) return { reason: "你的配置里已有同名路由，Coda 模型让位给它了" };
  if (!route.registered) return { reason: "路由没有注册成功，Coda 模型暂不可用" };
  if (route.models > 0) return null;
  if (route.reason === "notLoggedIn") return { reason: "未登录 Coda 账号", action: "login" };
  if (route.reason === "noProviders") return { reason: "还没有自定义供应商", action: "providers" };
  return { reason: "暂时取不到模型目录，稍后再试" };
}

// 未登录 DeepSeek 时，`dsh` 官方分组本是空的，却会因「当前所选」被塞进一项（切到别的模型后消失）：
// 这个分组只有这一项、正是当前所选，而且名字就是模型 ID（目录里的条目有显示名）时，它实际不能用。
// 新会话据此换默认模型，规则在宿主的 `mapper.rs`（`usableModel`），两处保持一致。
const unverifiedOwnGroup = "deepseek-official";

const isCodaRoute = (group: string | undefined): group is keyof typeof codaRouteTitles => group === "coda" || group === "coda-custom";
/** 网关没给分组信息时后端填的占位名，不当分组显示。 */
const unnamedGroup = "站点模型";
/** 选项所在的分组。Coda 的两条路由把站点分组或供应商名放在 `description`，内核自带的用自己的分组名。 */
export function choiceGroup({ group, groupName, description }: AcpConfigChoice): string {
  if (!isCodaRoute(group)) return groupName || group || "";
  return description === unnamedGroup ? "" : description ?? "";
}

/**
 * 按来源分区，来源里再按分组分：注册成功的 `coda` / `coda-custom` 路由归「Coda 账号模型」「Coda 自定义模型」（不可用时置灰并写原因），
 * 其余（含撞名后用户自己的同名路由）归「DeepSeek Harness 自带」。
 * 没有路由插件状态（`router` 为空）时只有自带分区。
 */
export function groupModelChoices(
  option: AcpConfigOption,
  router: AcpRouterStatus | undefined,
  vendor: LocalAcpVendor = "dsh",
  codexLoginNeeded = false,
): ModelSection[] {
  const ownTitle = isGenericAcpVendor(vendor) ? "内核自带" : ownTitles[vendor];
  const sections: ModelSection[] = [];
  const claimed = new Set<AcpConfigChoice>();
  if (router && router.state !== "connected") {
    sections.push({ key: "coda", title: codaMergedTitle, block: { reason: pluginBlockReason(router) }, rows: [] });
  } else if (router) {
    for (const id of ["coda", "coda-custom"] as const) {
      const route = router.routes.find(item => item.id === id);
      const block = routeBlock(route);
      const usable = Boolean(route?.registered && !route.collision);
      const choices = usable ? option.options.filter(choice => choice.group === id) : [];
      // 目录里没有、但保留的所选模型：选项数比路由上报的模型数多，多出来的就是它。
      const hasExtra = usable && route ? choices.length > route.models : false;
      const title = codaRouteTitles[id];
      const parts = new Map<string, ModelSection>();
      for (const choice of choices) {
        claimed.add(choice);
        const caption = choiceGroup(choice);
        const part = parts.get(caption) ?? { key: `${id}:${caption}`, title, caption: caption || undefined, block: block ?? undefined, rows: [] };
        part.rows.push({ choice, stale: hasExtra && choice.value === option.currentValue });
        parts.set(caption, part);
      }
      if (parts.size) sections.push(...parts.values());
      else if (block) sections.push({ key: id, title, block, rows: [] });
    }
  }
  const own = new Map<string, ModelSection>();
  for (const choice of option.options) {
    if (claimed.has(choice)) continue;
    const group = choice.group ?? "";
    let section = own.get(group);
    if (!section) {
      const caption = choiceGroup(choice);
      // 分组名就是内核名时，来源标题已经写了。
      section = { key: `own:${group}`, title: ownTitle, caption: ownTitle === `${caption} 自带` ? undefined : caption || undefined, rows: [] };
      own.set(group, section);
    }
    section.rows.push({ choice, stale: false });
  }
  if (vendor === "dsh") {
    for (const section of own.values()) {
      const [only] = section.rows;
      if (section.rows.length === 1 && only && section.key === `own:${unverifiedOwnGroup}`
        && only.choice.value === option.currentValue && only.choice.name === parseModelValue(only.choice.value)?.model) {
        only.unverified = true;
      }
    }
  }
  if (vendor === "codex" && codexLoginNeeded) {
    const codexBlock: ModelBlock = { reason: "未登录 Codex 账号", action: "loginCodex" };
    const existingOwn = own.get("codex");
    if (existingOwn) {
      existingOwn.block = codexBlock;
      for (const row of existingOwn.rows) row.stale = true;
    } else {
      own.set("codex", { key: "own:codex", title: ownTitle, block: codexBlock, rows: [] });
    }
  }
  sections.push(...own.values());
  return sections;
}

/** 所选模型为什么不能用：`gone` 是已不在目录里，否则是它的来源暂时用不了（没登录、取不到目录）。能用时为空。 */
export function chosenModelIssue({ currentValue }: Pick<AcpConfigOption, "currentValue">, sections: readonly ModelSection[]) {
  const section = sections.find(({ rows }) => rows.some(({ choice, stale }) => stale && choice.value === currentValue));
  return section && { gone: !section.block, reason: section.block?.reason ?? offlineModelHint };
}

/** 选中后怎么写模型名：列表里有同名的才补分组。`value` 不在列表里时按编号推出名称。 */
export function createChoiceNamer({ options }: Pick<AcpConfigOption, "options">): (value: string) => ModelName {
  const codaGroups = new Set(options.filter(({ group }) => isCodaRoute(group)).map(choiceGroup));
  const entries = options.map((choice): CatalogEntry => {
    const own = !isCodaRoute(choice.group);
    const group = choiceGroup(choice);
    return {
      id: choice.value,
      label: choice.name,
      upstreamModelId: modelIconName(choice.value),
      // 内核自带的分组可能和站点分组重名（如都叫 Codex），注明是自带的。
      category: own && codaGroups.has(group) ? `${group}（自带）` : group || (isCodaRoute(choice.group) ? codaRouteTitles[choice.group] : undefined),
      customProviderId: choice.group === "coda-custom" ? group || choice.group : undefined,
    };
  });
  const known = new Set(options.map(({ value }) => value));
  const nameOf = createModelNamer(entries);
  return value => nameOf(known.has(value) ? value : parseModelValue(value)?.model ?? value);
}
export const choiceName = (option: Pick<AcpConfigOption, "options">, value: string) => createChoiceNamer(option)(value);

/** 记住的选项值对回列表里现在的那一项：用户在站点换了默认分组后，同一条模型的编号会变，按模型和分组找。 */
export function findModelChoice({ options }: Pick<AcpConfigOption, "options">, value: string): AcpConfigChoice | undefined {
  const exact = options.find(choice => choice.value === value);
  const saved = parseModelValue(value);
  if (exact || saved?.route !== "coda") return exact;
  const { modelId, group } = splitModelId(saved.model);
  if (modelId === saved.model) return undefined;
  const primary = options.find(choice => choice.group === "coda" && parseModelValue(choice.value)?.model === modelId);
  return primary && (!group || choiceGroup(primary) === group) ? primary : undefined;
}

/** 记住的是关联账号的模型，列表里却没有它。这时改用别的，费用就换成另一个账号付，要先问过主人。 */
export function lostLinkedChoice(option: AcpConfigOption | undefined, saved: string | undefined): boolean {
  return Boolean(option && saved && isLinkedModel(parseModelValue(saved)?.model ?? "") && !findModelChoice(option, saved));
}
/** 问主人的话：改用现在选中的模型可以吗。 */
export const lostLinkedQuestion = (option: AcpConfigOption) =>
  `上次选的关联账号模型现在用不了。改用「${choiceName(option, option.currentValue).text}」发送吗？费用由它所在的账号支付。`;

/** 有没有能选的模型：自带分区的模型，或可用 Coda 分区里不算「已不在目录」的模型（只因当前所选被塞进来的不算）。 */
export function hasUsableModel(sections: readonly ModelSection[]): boolean {
  return sections.some(section => !section.block && section.rows.some(row => !row.stale && !row.unverified));
}

/** 「没有可用模型」引导卡该给哪些入口。 */
export function noModelHints(router: AcpRouterStatus | undefined) {
  const pluginReason = pluginBlockReason(router);
  const actionOf = (id: "coda" | "coda-custom") => (pluginReason ? undefined : routeBlock(router?.routes.find(item => item.id === id))?.action);
  return { pluginReason, login: actionOf("coda") === "login", providers: actionOf("coda-custom") === "providers" };
}
