import { isGenericAcpVendor } from "@coda/contracts/harnessAcp";
import { kernelLabels, type KernelInfo, type KernelIssue } from "@coda/contracts/harnessKernels";
import { openFeedback } from "./feedback";
import { sourceLabel } from "./localKernels";
import { knownKernels } from "./kernelUpdates";

const stages = {
  settings: "功能适配", update: "安装或更新", connect: "启动与连接",
  action: "内核操作", prompt: "发送消息", protocol: "协议兼容",
};

function versionOf(value?: string | null) {
  return value?.match(/^v?(\d{1,6}\.\d{1,6}\.\d{1,6}(?:-(?:rc|beta|alpha)[.-]?\d{1,6})?)$/i)?.[1];
}

// 现有反馈服务按错误名和消息聚合。版本留在每份报告里，避免升级后同一问题重新建单。
export function reportKernelIssue(issue: KernelIssue, info?: KernelInfo) {
  const item = info ?? knownKernels.value.find(row => row.kernel === issue.vendor);
  const vendor = isGenericAcpVendor(issue.vendor) ? "generic" : issue.vendor;
  const label = vendor === "generic" ? "通用 ACP" : kernelLabels[vendor];
  const group = vendor === "generic"
    ? (issue.vendor.startsWith("ext-acp-") ? issue.vendor : "local") : vendor;
  const operation = issue.operation && /^[a-zA-Z][a-zA-Z/]{0,40}$/.test(issue.operation) ? issue.operation : "";
  const code = issue.code && /^(?:KERNEL|ACP|AGY|DSH|GROK|CLAUDE|CODEX)_[A-Z_]{1,50}$/.test(issue.code) ? issue.code : "";
  const version = versionOf(issue.version ?? item?.version);
  const previous = versionOf(item?.release.previousVersion);
  const arch = item?.release.architecture;
  const features = issue.capabilities?.filter(key => ["image", "audio", "embeddedContext", "fork", "plan"].includes(key));
  const steps = [
    version && `内核版本 ${version}`,
    previous && previous !== version && `上次使用 ${previous}`,
    arch && ["x86_64", "aarch64", "x86", "arm"].includes(arch) && `架构 ${arch}`,
    item?.source && sourceLabel(item.source),
    vendor === "generic" && (group === "local" ? "本机 ACP 清单" : `ACP 官方目录 ${group.slice(8)}`),
    issue.bridge !== undefined && (issue.bridge ? "Coda 模型通道" : "内核原生通道"),
    vendor === "codex" ? "app-server" : vendor === "claude" ? "stream-json" : "ACP v1",
    features?.length && `已声明能力 ${features.join("、")}`,
  ].filter(Boolean).join("\n");
  openFeedback(issue.stage === "settings" && !code ? undefined : {
    source: "error", name: `Kernel.${group}.${issue.stage}`,
    message: [stages[issue.stage], operation, code].filter(Boolean).join(" · "), stack: "",
  }, { description: `${label} · ${stages[issue.stage]}${operation ? " · " + operation : ""}`, steps });
}
