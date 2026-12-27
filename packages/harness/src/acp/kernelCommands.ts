// 本机 `dsh` / `codex` 自己的功能入口：斜线菜单、手输命令、加号菜单与操作面板共用，只列内核报告支持的。
import type { Component } from "vue";
import {
  IconArchive, IconArrowsMinimize, IconBulb, IconEye, IconHistory, IconListDetails, IconPencil, IconPlug, IconPuzzle, IconTarget, IconUsersGroup, IconWebhook,
} from "@tabler/icons-vue";
import type { AcpGoal, KernelActionName } from "@coda/contracts/harnessAcp";
import { formatSeconds, formatTokens } from "../rows/toolMeta";

type CommandSpec = {
  /** 斜线命令名，也是面板的页名。 */
  name: string;
  title: string;
  icon: Component;
  /** 靠内核的哪项操作实现。 */
  needs: KernelActionName;
  /** 终端里的另一种叫法，手输与筛选时同样认。 */
  aliases?: readonly string[];
  /** 命令后面可以直接带文字，填进面板。 */
  takesText?: boolean;
};

const commands = [
  { name: "review", title: "审查代码", icon: IconEye, needs: "review", takesText: true },
  { name: "goal", title: "会话目标", icon: IconTarget, needs: "goal", takesText: true },
  { name: "compact", title: "压缩上下文", icon: IconArrowsMinimize, needs: "compact" },
  { name: "turns", title: "历史回合", icon: IconListDetails, needs: "turns", aliases: ["rollback"] },
  { name: "rename", title: "重命名", icon: IconPencil, needs: "rename", takesText: true },
  { name: "resume", title: "历史对话", icon: IconHistory, needs: "threads", takesText: true },
  { name: "archive", title: "归档的对话", icon: IconArchive, needs: "archive", takesText: true },
  { name: "jobs", title: "子代理与后台任务", icon: IconUsersGroup, needs: "jobs", aliases: ["agents", "ps"] },
  { name: "skills", title: "技能", icon: IconBulb, needs: "skills" },
  { name: "plugins", title: "插件", icon: IconPuzzle, needs: "plugins" },
  { name: "mcp", title: "MCP 服务", icon: IconPlug, needs: "mcp" },
  { name: "hooks", title: "钩子", icon: IconWebhook, needs: "hooks" },
] as const satisfies readonly CommandSpec[];

export type KernelCommandName = (typeof commands)[number]["name"];
export type KernelCommand = CommandSpec & { name: KernelCommandName };
/** 有面板的命令；压缩选中即执行。 */
export type KernelPage = Exclude<KernelCommandName, "compact">;

export function kernelCommands(actions: readonly KernelActionName[]): KernelCommand[] {
  return commands.filter(item => actions.includes(item.needs));
}

/** 按名字或另一种叫法找；不给 `list` 时在两个内核的全部功能里找。 */
export const findKernelCommand = (name: string, list: readonly KernelCommand[] = commands): KernelCommand | undefined =>
  list.find(item => item.name === name || item.aliases?.includes(name));

export const kernelCommandOf = (page: KernelPage): KernelCommand => commands.find(item => item.name === page)!;

export const goalLabels: Record<AcpGoal["status"], string> = {
  active: "进行中",
  paused: "已暂停",
  blocked: "受阻",
  complete: "已完成",
  usageLimited: "达到用量上限",
  budgetLimited: "达到目标上限",
};

/** 一眼能看的进度：跑到第几轮，或预算用了多少；都没有上限时给用时。 */
export function goalBrief({ rounds, maxRounds, tokensUsed = 0, tokenBudget, timeUsedSeconds }: AcpGoal): string {
  if (rounds !== undefined) return maxRounds ? `${rounds} / ${maxRounds} 轮` : `${rounds} 轮`;
  if (tokenBudget) return `${Math.min(100, Math.round((tokensUsed / tokenBudget) * 100))}%`;
  return timeUsedSeconds ? formatSeconds(timeUsedSeconds * 1000) : "";
}

/** 目标的完整进度：`dsh` 按轮数，`codex` 按 token 与用时。 */
export function goalProgress(goal: AcpGoal): string {
  const { rounds, maxRounds, tokensUsed, tokenBudget, timeUsedSeconds } = goal;
  return [
    rounds !== undefined && `${rounds}${maxRounds ? ` / ${maxRounds}` : ""} 轮`,
    tokensUsed && `${formatTokens(tokensUsed)}${tokenBudget ? ` / ${formatTokens(tokenBudget)}` : ""} tokens`,
    timeUsedSeconds && formatSeconds(timeUsedSeconds * 1000),
  ].filter(Boolean).join(" · ");
}
