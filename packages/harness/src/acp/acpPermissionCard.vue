<template>
  <div class="acpPermissionCard" data-quote-skip="1" role="region" :aria-label="`${acpVendorLabels[vendor]} 权限确认`">
    <slot name="source" />
    <div class="acpPermHead">
      <icon-shield-check class="acpPermIcon" :size="16" aria-hidden="true" />
      <span>{{ perm.agent ? `子代理「${perm.agent}」需要你确认：` : "需要你确认：" }}<strong>{{ label }}</strong></span>
    </div>
    <p v-if="perm.reason" class="acpCardDesc">{{ perm.reason }}</p>
    <div v-if="shown.title" class="acpPermTitle">{{ shown.title }}</div>
    <p v-if="perm.tainted" class="acpCardDesc acpTaintNote">
      <icon-alert-triangle :size="14" aria-hidden="true" />
      <span>本会话读过外部网页或远端主机的不可信内容，其中可能夹带指令；请核对参数后只批准这一次。</span>
    </p>
    <pre v-if="shown.command" class="acpToolPre">{{ shown.command }}</pre>
    <p v-if="shown.cwd" class="acpCardDesc">在 <code>{{ shown.cwd }}</code> 里运行</p>
    <pre v-if="shown.args" class="acpToolPre">{{ shown.args }}</pre>
    <div v-for="(diff, dIdx) in diffs" :key="dIdx" class="acpDiffItem">
      <div class="acpDiffPath">
        <span class="acpDiffPathText" :title="diff.path">{{ shortPath(diff.path, directory) }}</span>
        <span class="acpDiffCounts">
          <span v-if="diff.added || !diff.removed" class="added">+{{ diff.added }}</span>
          <span v-if="diff.removed" class="removed">-{{ diff.removed }}</span>
        </span>
      </div>
      <div class="acpDiffBody">
        <template v-for="(row, rowIndex) in diff.rows" :key="rowIndex">
          <div v-if="row.kind === 'gap'" class="acpDiffGap">··· {{ row.hidden }} 行未改动</div>
          <div v-else :class="['acpDiffLine', row.kind]">{{ row.kind === 'add' ? '+' : row.kind === 'del' ? '-' : ' ' }} {{ row.text }}</div>
        </template>
      </div>
    </div>
    <div class="acpPermActions">
      <actionButton
        v-for="opt in perm.options"
        :key="opt.optionId"
        class="acpPermOption"
        :variant="opt === primary ? 'ink' : 'secondary'"
        size="small"
        :title="opt.name"
        @click="emit('answer', opt.optionId)">
        <span>{{ opt.name }}</span>
      </actionButton>
      <actionButton v-if="vendor === 'agy' || !perm.options.some(opt => opt.kind.startsWith('reject'))" size="small" @click="emit('answer')">
        取消
      </actionButton>
    </div>
  </div>
</template>

<script setup lang="ts">
// 本机内核的授权卡：会话自己的授权，与主会话里工作流各步的授权共用。防连点由列出卡片的一方管，答完一张，下一张会移到同一位置。
import { computed } from "vue";
import { IconAlertTriangle, IconShieldCheck } from "@tabler/icons-vue";
import type { AcpPermissionRequest, AcpToolCall, AcpVendor } from "@coda/contracts/harnessAcp";
import { useHost } from "../host";
import { diffView, formatJson, hasArgs, parseToolArgsObject, shortPath, toolLabel } from "../rows/toolMeta";
import { acpVendorLabels } from "./acpSession";

const props = defineProps<{
  perm: AcpPermissionRequest;
  vendor: AcpVendor;
  /** 工程目录：改动的文件按它显示相对路径。 */
  directory: string;
  /** 会话自己的目录：命令在这里跑时不用写明。 */
  sessionDirectory: string;
}>();
/** 不给选项就是取消。 */
const emit = defineEmits<{ answer: [optionId?: string] }>();

const { components: { actionButton } } = useHost();

const label = computed(() => toolLabel({ name: props.perm.toolName, title: props.perm.title, kind: props.perm.kind } as AcpToolCall));

/** 要核对的内容：命令原样显示，不在会话目录里跑时写明目录；其余参数照列，改动另有差异视图。卡上别处已经写出来的不再列一遍。 */
const shown = computed(() => {
  const { perm } = props;
  const { reason = "", diffs: changes = [] } = perm;
  const { description, ...known } = parseToolArgsObject(perm.args) ?? {};
  const word = (value: unknown) => (typeof value === "string" ? value : "");
  const command = word(known.command).trim() && word(known.command);
  const cwd = command && (word(known.cwd) || word(known.workdir));
  const told = [perm.toolName, reason, command, ...changes.map(diff => diff.path)].includes(perm.title);
  const body = changes.flatMap(({ path, oldText, newText }) => [path, oldText ?? "", newText]);
  const listed = (value: unknown) => value === null
    || (typeof value === "string" && (value === command || value === cwd || reason.includes(value) || body.some(text => text.includes(value))))
    // 改动预览里已经有正文，只补列「全部替换」这类简单参数和改名。
    || (changes.length > 0 && typeof value === "object" && !(Array.isArray(value) && value.every(item => typeof item === "string")));
  const args = command || changes.length ? Object.fromEntries(Object.entries(known).filter(([, value]) => !listed(value))) : perm.args;
  return {
    // 没给理由的命令，用它自带的说明。
    title: told ? (command && !reason && word(description)) : perm.title,
    command,
    cwd: cwd === props.sessionDirectory ? "" : cwd,
    args: hasArgs(args) ? formatJson(args) : "",
  };
});

const diffs = computed(() => (props.perm.diffs ?? []).map(diffView));
// 每张卡最多一个主按钮：第一个「允许」类选项。
const primary = computed(() => props.perm.options.find(opt => opt.kind.startsWith("allow")));
</script>

<style lang="scss" scoped>
// 与内置内核的 permissionCard 同形：fillSubtle 底板、md 圆角、无描边，一张卡最多一个主按钮。
.acpPermissionCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace12);
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);

  .acpPermHead {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    overflow-wrap: anywhere;

    .acpPermIcon {
      flex-shrink: 0;
      margin-top: 2px;
      color: var(--uiTextSecondary);
    }

    strong { font-weight: 600; }
  }

  .acpCardDesc {
    margin: 0;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    color: var(--uiTextSecondary);
    overflow-wrap: anywhere;

    code {
      font-family: var(--uiFontMono);
      font-size: 12px;
    }
  }

  .acpPermTitle {
    color: var(--uiTextSecondary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .acpTaintNote {
    display: flex;
    align-items: flex-start;
    gap: 6px;
    margin: 0;

    svg {
      flex-shrink: 0;
      margin-top: 2px;
    }
  }

  .acpPermActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  // 选项里可能带着整条命令：放不下时截断，悬停看全。
  .acpPermOption {
    max-width: 100%;

    > span {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }
}

.acpToolPre {
  margin: 0;
  max-height: 220px;
  padding: var(--uiSpace10) var(--uiSpace12);
  overflow: auto;
  overscroll-behavior: contain;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

// 改动预览：与工具步骤的 Diff 块同一套色（§11.11）。
.acpDiffItem {
  min-width: 0;
  overflow: hidden;
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
}

.acpDiffPath {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  padding: var(--uiSpace6) var(--uiSpace12);
  background: var(--uiFillSubtle);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  color: var(--uiTextPrimary);

  // 要核对的是文件名，放不下就换行，不截断。
  .acpDiffPathText {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .acpDiffCounts {
    display: inline-flex;
    flex-shrink: 0;
    gap: var(--uiSpace4);
    font-size: var(--uiFontCaption);
    font-weight: 600;
    font-variant-numeric: tabular-nums;

    .added { color: var(--uiDiffAddText); }
    .removed { color: var(--uiDiffDelText); }
  }
}

.acpDiffBody {
  max-height: 240px;
  padding: var(--uiSpace6) 0;
  overflow: auto;
  overscroll-behavior: contain;
  font-family: var(--uiFontMono);
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);
  font-variant-numeric: tabular-nums slashed-zero;
}

.acpDiffLine {
  min-width: max-content;
  padding: 1px var(--uiSpace12);
  color: var(--uiTextSecondary);
  white-space: pre;

  &.add { background: var(--uiDiffAddTint); color: var(--uiDiffAddText); }
  &.del { background: var(--uiDiffDelTint); color: var(--uiDiffDelText); }
}

.acpDiffGap {
  padding: var(--uiSpace2) var(--uiSpace12);
  color: var(--uiTextTertiary);
  font-family: var(--uiFontSans);
  font-size: var(--uiFontCaption);
}
</style>
