<template>
  <section class="kernelChooser" aria-labelledby="kernelChooserTitle" :aria-busy="loading && !elsewhere" data-quote-skip="1">
    <h3 id="kernelChooserTitle">{{ elsewhere ? "请到电脑上使用" : anyReady ? "选择内核" : "先准备一个内核" }}</h3>
    <p v-if="elsewhere" class="chooserElsewhere">内核只能在电脑本机上打开，请到那台电脑的 Coda 里使用。</p>
    <spinnerIcon v-else-if="loading" class="chooserLoading" :size="20" />
    <inlineAlert v-else-if="error" :title="error" type="error" showIcon />
    <ul v-if="!loading" class="chooserList">
      <li v-for="row in rows" :key="row.id" class="chooserRow" :data-kernel="row.id">
        <kernelMark :kernel="row.id" :size="24" class="chooserLogo" :class="{ idle: !row.ready }" />
        <span class="chooserText">
          <span class="chooserName">{{ row.label }}<span v-if="row.version" class="chooserVersion">{{ row.version }}</span></span>
          <span class="chooserDesc" :class="{ failed: row.failed }" aria-live="polite">{{ row.desc }}</span>
          <progressBar
            v-if="row.info && isRunning(row.info)"
            class="chooserProgress"
            :percentage="jobPercent(row.info.job)"
            :indeterminate="!row.info.job?.total"
            :showText="false"
            :strokeWidth="4" />
        </span>
        <actionButton
          v-if="row.info && isRunning(row.info)"
          variant="secondary"
          size="medium"
          compactTouch
          :disabled="!row.info.job?.cancellable"
          @click="post('cancel', { kernel: row.info.kernel })">取消</actionButton>
        <template v-else-if="row.combined">
          <actionButton :variant="row.local ? 'ink' : 'secondary'" size="medium" compactTouch @click="emit('pick', 'claude')">
            {{ row.local ? "本机" : "指定路径" }}
          </actionButton>
          <actionButton v-if="remote?.claudeCode !== undefined" variant="secondary" size="medium" compactTouch @click="emit('pick', 'claudeCode')">
            远程主机
          </actionButton>
          <actionButton v-else variant="secondary" size="medium" compactTouch @click="emit('connect')">连接主机</actionButton>
        </template>
        <template v-else>
          <actionButton
            v-if="row.action"
            :variant="row.ready ? 'secondary' : 'brand'"
            size="medium"
            compactTouch
            @click="installing = row.info">{{ row.action }}</actionButton>
          <actionButton v-if="row.ready" variant="ink" size="medium" compactTouch @click="emit('pick', row.id)">使用</actionButton>
          <actionButton v-else-if="row.id === 'grok' || row.id === 'claude'" variant="secondary" size="medium" compactTouch @click="emit('pick', row.id)">指定路径</actionButton>
          <actionButton v-else-if="row.id === 'claudeCode'" variant="secondary" size="medium" compactTouch @click="emit('connect')">连接主机</actionButton>
        </template>
      </li>
    </ul>
    <kernelInstallDialog :item="installing" @close="installing = undefined" @install="post('install', $event)" />
  </section>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import type { HarnessKernelFamily, KernelInfo } from "@coda/contracts/harnessKernels";
import actionButton from "@coda/ui/actionButton";
import inlineAlert from "@coda/ui/inlineAlert";
import progressBar from "@coda/ui/progressBar";
import spinnerIcon from "@coda/ui/spinnerIcon";
import { kernelFamilies } from "@/lib/kernelPrefs";
import { describeKernel, installAction, isFailed, isRunning, jobPercent, useLocalKernels } from "@/lib/localKernels";
import { isCloudRelay, isRemoteConnection } from "@/lib/platform";
import kernelInstallDialog from "./kernelInstallDialog.vue";
import kernelMark from "./kernelMark.vue";

// Harness 与 Science 共用的内核选择页（docs/externalKernelDesign.md §3）：没有选定内核时占据对话区，
// 每行一个内核，能用的直接用，没有的就地安装。登录由选中后的会话页处理。
const props = defineProps<{
  /** 列出哪些内核，按这个顺序。 */
  families: readonly HarnessKernelFamily[];
  /** 能在远程主机上使用的内核与主机名；只有 Harness 有。 */
  remote?: Partial<Record<HarnessKernelFamily, string>>;
  registered?: readonly {
    id: HarnessKernelFamily;
    label: string;
    available: boolean;
    version?: string;
    error?: string;
  }[];
}>();
const emit = defineEmits<{
  pick: [family: HarnessKernelFamily];
  /** 本机内核装好或更新完，页面据此重新检测。 */
  changed: [];
  connect: [];
}>();

const reach: Partial<Record<HarnessKernelFamily, string>> = {
  agy: "用 Google 账号的模型",
  claudeCode: "在远程主机上使用",
  codex: "可用 Coda 模型或 ChatGPT 账号",
  dsh: "可用 Coda 模型或自己的密钥",
  claude: "使用 Claude 原生模型或 Coda 模型",
  grok: "使用 Grok 原生模型或 Coda 模型",
};

// 云端接力网页，或本机窗口连着另一台设备：内核接口只认电脑本机。
const elsewhere = isCloudRelay || isRemoteConnection;
const { kernels, error, load, post } = useLocalKernels(() => true, () => emit("changed"));
const loading = ref(true);
const installing = ref<KernelInfo>();

const bothClaudeLocations = computed(() => props.families.includes("claude") && props.families.includes("claudeCode"));
const entries = computed(() => bothClaudeLocations.value ? props.families.filter(id => id !== "claude") : props.families);
const rows = computed(() => entries.value.map(entry => {
  const combined = entry === "claudeCode" && bothClaudeLocations.value;
  const id = combined ? "claude" : entry;
  const info = kernels.value.find(item => item.kernel === id);
  const host = props.remote?.[entry];
  const registered = props.registered?.find(item => item.id === id);
  const local = Boolean(info?.available || registered?.available);
  let desc = host && !local ? `在 ${host} 上使用` : registered?.error || reach[id] || "本机 ACP";
  if (combined && local && host) desc = `本机或远程主机 ${host}`;
  // 安装进度、失败原因与版本不支持优先；没装时说明装了能用什么。
  if (info && (isRunning(info) || isFailed(info))) desc = describeKernel(info);
  else if (info && local && info.updateAvailable) desc = describeKernel(info);
  else if ((id === "grok" || id === "claude") && info && !local && !host) desc = describeKernel(info);
  else if (info && !local && !host) desc = info.path ? describeKernel(info) : `未安装，${reach[id]}`;
  return {
    id,
    info,
    local,
    combined,
    desc,
    label: registered?.label ?? kernelFamilies.find(item => item.id === entry)?.label ?? entry,
    version: registered?.version ?? info?.version ?? "",
    ready: local || host !== undefined,
    failed: Boolean(registered?.error || (info && isFailed(info))),
    action: info && !local ? installAction(info) : "",
  };
}));
const anyReady = computed(() => rows.value.some(row => row.ready));

onMounted(async () => {
  if (elsewhere) return;
  await load();
  loading.value = false;
  // 安装前要知道最新版本；查询失败不影响使用已装好的。
  if (!error.value) void load("1");
});
</script>

<style scoped lang="scss">
.kernelChooser {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  gap: var(--uiSpace16);
  box-sizing: border-box;
  width: min(100%, 460px);
  margin: auto;
  padding: var(--uiSpace24) 0;
  color: var(--uiTextPrimary);

  h3 {
    margin: 0;
    font-family: var(--uiFontDisplayFamily);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    letter-spacing: -0.012em;
    text-align: center;
  }
}

.chooserLoading {
  align-self: center;
  color: var(--uiTextTertiary);
}

.chooserElsewhere {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: center;
}

.chooserList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  margin: 0;
  padding: 0;
  list-style: none;
}

.chooserRow {
  display: flex;
  align-items: center;
  gap: var(--uiSpace12);
  min-height: var(--uiControlXl);
  box-sizing: border-box;
  padding: var(--uiSpace8) var(--uiSpace12);
  border-radius: var(--uiRadiusControl);
  transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

  &:hover {
    background: var(--uiFillDefault);
  }
}

.chooserLogo.idle {
  opacity: 0.45;
}

.chooserText {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--uiSpace2);
  min-width: 0;
}

.chooserName {
  font-size: var(--uiFontBodySm);
  font-weight: 500;
  line-height: var(--uiLineBodySm);
}

.chooserVersion {
  margin-left: var(--uiSpace8);
  color: var(--uiTextTertiary);
  font-weight: 400;
  font-variant-numeric: tabular-nums;
}

.chooserDesc {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  overflow-wrap: anywhere;

  &.failed {
    color: var(--uiDangerText);
  }
}

.chooserProgress {
  margin-top: var(--uiSpace4);
}
</style>
