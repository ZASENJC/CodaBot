<template>
  <popoverPanel v-if="flow" v-model:visible="open" placement="top-start" :width="380" panelLabel="工作流">
    <template #reference>
      <button type="button" class="flowPill" :class="{ paused, open }" :aria-label="label" :title="label">
        <icon-player-pause v-if="paused" class="pauseMark" :size="14" aria-hidden="true" />
        <span v-if="!paused || !crowded" class="stepIcons" aria-hidden="true">
          <span v-for="step in shown" :key="step.id" class="stepIcon" :data-status="tones[step.status]"><launchIcon :launch="step.kernel" :size="14" /></span>
          <span v-if="flow.steps.length > shown.length" class="stepsMore">+{{ flow.steps.length - shown.length }}</span>
        </span>
        <span v-if="paused" class="pillName">{{ flow.reason }}</span>
        <span v-else class="pillTally">{{ flow.round }}/{{ flow.limit }} 轮</span>
      </button>
    </template>
    <div class="flowPanel" @click.capture="skipRepeat">
      <div class="flowHead">
        <span class="flowName" :title="flow.title">{{ flow.title }}</span>
        <fullAccessMark v-if="flow.full" label="按完全访问直接开始，没有确认计划" />
        <span class="flowActions">
          <actionButton v-if="!paused" iconOnly aria-label="暂停" title="暂停：在跑的做完为止，不再往下派" :loading="acting === 'pause'" :disabled="Boolean(acting)" @click="act('pause', pauseFlow)">
            <icon-player-pause :size="14" aria-hidden="true" />
          </actionButton>
          <actionButton iconOnly aria-label="停止" title="停止" :loading="acting === 'stop'" :disabled="Boolean(acting)" @click="stop">
            <icon-player-stop-filled :size="14" aria-hidden="true" />
          </actionButton>
        </span>
      </div>
      <div v-if="paused" class="flowPaused">
        <icon-player-pause class="pauseMark" :size="14" aria-hidden="true" />
        <span class="pausedReason">{{ flow.reason }}</span>
        <actionButton variant="primary" :loading="acting === 'resume'" :disabled="Boolean(acting)" @click="act('resume', resumeFlow)">继续</actionButton>
      </div>

      <ol class="stepList">
        <li v-for="line in lines" :key="line.id">
          <component :is="line.peer ? 'button' : 'div'" class="stepItem" :type="line.peer ? 'button' : undefined" :data-status="line.tone" :title="line.hint" @click="line.peer && jump(line.peer)">
            <span class="stepMark" aria-hidden="true">
              <i v-if="line.tone === 'running'" class="stepPulse" />
              <component :is="line.tone === 'idle' ? IconClock : line.tone === 'interrupted' ? IconAlertCircle : IconCheck" v-else :size="13" />
            </span>
            <span class="stepTitle"><launchIcon :launch="line.kernel" :size="14" /><span class="stepName">{{ line.title }}</span></span>
            <span class="stepFacts">
              <span v-if="line.files" class="stepFact" role="img" :aria-label="`改动 ${line.files} 个文件`"><icon-file-diff :size="13" aria-hidden="true" />{{ line.files }}</span>
              <component :is="line.check.icon" v-if="line.check" class="stepCheck" :data-result="line.check.result" :size="14" role="img" :aria-label="line.check.word" />
              <span v-if="line.tokens">{{ line.tokens }}</span>
            </span>
            <span class="stepNote">{{ line.note }}</span>
          </component>
        </li>
      </ol>
    </div>
  </popoverPanel>
</template>

<script setup lang="ts">
// 输入框上方的工作流（harnessSessionToolkitDesign §7）：一排步骤的内核标志与状态，加第几轮；暂停时换警告色并写明原因。
// 点开看每步的结论、改动文件数、用量与检查结果，进入子会话，暂停、继续或停止。
import { computed, inject, ref, watch, type Component } from "vue";
import { IconAlertCircle, IconCheck, IconClipboardCheck, IconClipboardOff, IconClipboardX, IconClock, IconFileDiff, IconPlayerPause, IconPlayerStopFilled } from "@tabler/icons-vue";
import type { SessionPeer, SessionStep, SessionStepStatus } from "@coda/contracts/harnessSessions";
import { useTaskClock } from "../acp/acpTasks";
import { useHost } from "../host";
import launchIcon from "../remote/launchIcon.vue";
import { formatSeconds, formatTokens } from "../rows/toolMeta";
import { checkWords, isStepBusy, stepNote, stepOrigin, stepPeer, stepWords } from "./flowSteps";
import fullAccessMark from "./fullAccessMark.vue";
import { ledFlow, sessionLinksKey } from "./sessionLinks";
import { pauseFlow, resumeFlow, stopFlow } from "./sessionsApi";

type StepTone = "idle" | "running" | "review" | "passed" | "interrupted";

/** `crowded`：同一行还有别的胶囊。暂停时把步骤图标的位置让给原因。 */
defineProps<{ crowded?: boolean }>();
const { toast, confirmDialog, components: { actionButton, popoverPanel } } = useHost();
const slot = inject(sessionLinksKey, null);
const open = ref(false);
/** 正在执行的操作，同一时间只做一个。 */
const acting = ref("");

const flow = computed(() => ledFlow(slot?.links.value));
const paused = computed(() => flow.value?.status === "paused");
const steps = computed(() => flow.value?.steps ?? []);

const tones: Record<SessionStepStatus, StepTone> = { later: "idle", queued: "idle", running: "running", checking: "running", review: "review", passed: "passed", interrupted: "interrupted" };
const checkIcons: Record<NonNullable<SessionStep["checked"]>, Component> = { passed: IconClipboardCheck, failed: IconClipboardX, skipped: IconClipboardOff };

/** 步骤太多时先收起已通过的。 */
const shownMax = 6;
const shown = computed(() => {
  if (steps.value.length <= shownMax) return steps.value;
  const rest = steps.value.filter(({ status }) => status !== "passed");
  return (rest.length ? rest : steps.value).slice(0, shownMax - 1);
});

const now = useTaskClock(() => open.value && steps.value.some(isStepBusy));
const lines = computed(() => steps.value.map(step => {
  const { id, title, kernel, status, files, tokens, check, checked, returned, startedAt } = step;
  const busy = isStepBusy(step);
  const result = checked && !busy ? { result: checked, icon: checkIcons[checked], word: checkWords[checked] } : undefined;
  const elapsed = busy && startedAt ? formatSeconds(Math.max(1, Math.round((now.value - startedAt) / 1000)) * 1000) : "";
  const note = stepNote(step);
  return {
    id,
    title,
    kernel,
    peer: stepPeer(step),
    tone: tones[status],
    files,
    tokens: tokens ? formatTokens(tokens) : "",
    check: result,
    note: busy ? [stepWords[status], elapsed, note].filter(Boolean).join(" · ") : note || stepWords[status],
    hint: [
      `${title} · ${stepWords[status]}`,
      stepOrigin(step),
      returned ? `退回过 ${returned} 次` : "",
      result && `${result.word}：${check ?? ""}`,
      note,
    ].filter(Boolean).join("\n"),
  };
}));

const label = computed(() => {
  if (!flow.value) return "";
  const { title, round, limit, reason } = flow.value;
  return [`工作流「${title}」第 ${round} 轮，最多 ${limit} 轮`, paused.value && reason, ...steps.value.map(step => `${step.title} · ${stepWords[step.status]}`)].filter(Boolean).join("\n");
});

function jump(peer: SessionPeer) {
  open.value = false;
  slot?.open(peer);
}

/** 连点的第二下可能落在换上来的另一个按钮上，不算。 */
function skipRepeat(event: MouseEvent) {
  if (event.detail > 1) event.stopPropagation();
}

async function act(name: string, run: (id: string) => Promise<void>) {
  if (acting.value || !flow.value) return;
  acting.value = name;
  try {
    await run(flow.value.id);
  } catch (error) {
    toast.error(error instanceof Error ? error.message : "操作失败，请重试");
  }
  // 状态更新后才放开按钮。
  await slot?.refresh();
  acting.value = "";
}

async function stop() {
  const sure = await confirmDialog
    .confirm("在跑的步骤会立即停下，停止后不能再继续。", "停止工作流", { type: "warning", confirmButtonText: "停止" })
    .then(() => true, () => false);
  if (sure) await act("stop", stopFlow);
}

watch(open, value => { if (value) void slot?.refresh(); });
</script>

<style scoped lang="scss">
@use "../rows/dockStyle" as *;

.flowPill {
  @include pill;

  .pillName { max-width: 220px; }

  // 要主人点「继续」。
  &.paused {
    background: var(--uiWarningTint);
    color: var(--uiWarningText);

    // 先省略原因，图标留着
    .stepIcons { flex-shrink: 0; }

    .pillTally { color: inherit; }
  }
}

.pauseMark {
  flex-shrink: 0;
  color: var(--uiWarningIcon);
}

// 放不下时后面的整个换到下一行、不露出来，前面的不压扁；内边距留给状态点。
.stepIcons {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--uiSpace4) var(--uiSpace6);
  box-sizing: border-box;
  height: 18px;
  padding: 2px 2px 2px 0;
  overflow: hidden;

  .stepsMore {
    color: var(--uiTextTertiary);
    font-variant-numeric: tabular-nums;
    // 与标志同高，不把这一行撑高
    line-height: 14px;
  }
}

// 状态点压在标志右下角，标志在那里让出一圈。
.stepIcon {
  position: relative;
  display: grid;

  &[data-status="idle"] { opacity: 0.4; }

  &:not([data-status="idle"]) {
    > * { mask-image: radial-gradient(circle at calc(100% - 1px) calc(100% - 1px), transparent 4.5px, #000 5px); }

    &::after {
      content: "";
      position: absolute;
      right: -2px;
      bottom: -2px;
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiTextTertiary);
    }
  }

  &[data-status="running"]::after {
    background: var(--uiBrand);
    animation: dockPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;

    @media (prefers-reduced-motion: reduce) { animation: none; }
  }

  &[data-status="passed"]::after { background: var(--uiSuccessIcon); }
  &[data-status="interrupted"]::after { background: var(--uiWarningIcon); }
}

.flowPanel {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
}

.flowHead {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  padding-left: var(--uiSpace8);

  .flowName {
    min-width: 0;
    overflow: hidden;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .flowActions {
    display: flex;
    flex-shrink: 0;
    gap: var(--uiSpace4);
    margin-left: auto;
  }
}

.flowPaused {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace6) var(--uiSpace6) var(--uiSpace6) var(--uiSpace12);
  border-radius: var(--uiRadiusControl);
  background: var(--uiWarningTint);
  color: var(--uiWarningText);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  .pausedReason {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
}

.stepList { @include list; }

// 与会话里的子代理小块同一种排法：左侧圆形状态，第一行标题与用量，第二行结论或原因。
.stepItem {
  display: grid;
  grid-template-columns: 24px minmax(0, 1fr) auto;
  align-items: center;
  column-gap: var(--uiSpace10);
  width: 100%;
  min-height: 48px;
  padding: var(--uiSpace6) var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: left;

  &:is(button) {
    cursor: pointer;

    &:hover { background: var(--uiFillSubtle); }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
    }
  }

  .stepMark {
    display: grid;
    grid-row: 1 / span 2;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillDefault);
    color: var(--uiTextSecondary);
  }

  &[data-status="running"] .stepMark { background: var(--uiBrandContainer); }
  &[data-status="passed"] .stepMark { color: var(--uiSuccessIcon); }

  &[data-status="interrupted"] .stepMark {
    background: var(--uiWarningTint);
    color: var(--uiWarningIcon);
  }

  .stepPulse {
    width: 7px;
    height: 7px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiBrand);
    animation: dockPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;

    @media (prefers-reduced-motion: reduce) { animation: none; }
  }

  .stepTitle {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    min-width: 0;
    font-weight: 500;
  }

  .stepName,
  .stepNote {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .stepFacts,
  .stepNote {
    color: var(--uiTextTertiary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);
  }

  .stepFacts {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    font-variant-numeric: tabular-nums;
  }

  .stepFact {
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace2);
  }

  .stepCheck {
    &[data-result="passed"] { color: var(--uiSuccessIcon); }
    &[data-result="failed"] { color: var(--uiDangerIcon); }
  }

  .stepNote { grid-column: 2 / -1; }
}
</style>
