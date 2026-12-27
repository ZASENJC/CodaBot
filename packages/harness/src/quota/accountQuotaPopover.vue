<template>
  <div class="accountQuotaWrap">
    <popoverPanel
      v-model:visible="popoverOpen"
      trigger="click"
      placement="bottom-end"
      :offset="6"
      :width="320"
      :popperStyle="{ padding: 'var(--uiSpace16)' }"
      panelLabel="账号额度详情">
      <template #reference>
        <button
          type="button"
          class="quotaTriggerBtn"
          :class="{ open: popoverOpen, warn: triggerWarnDot }"
          :data-tone="pillSummary?.tone ?? 'idle'"
          :title="triggerTooltip"
          :aria-label="triggerAriaLabel">
          <component :is="spinnerIcon" v-if="isLoading" :size="12" class="quotaSpin" />
          <icon-gauge v-else :size="13" class="quotaGlyph" aria-hidden="true" />
          <span v-if="pillSummary" class="quotaPct tabularNums">{{ formatPercent(pillSummary.percent) }}</span>
          <span v-else class="quotaText">额度</span>
          <span v-if="triggerWarnDot && !isLoading" class="quotaDot" aria-hidden="true" />
        </button>
      </template>

      <div class="quotaPopoverBody" :aria-busy="isLoading">
        <header class="quotaHead">
          <img :src="provider.logo" :class="{ monochrome: kernel === 'acp:codex' }" width="26" height="26" alt="" />
          <div class="quotaIdentity">
            <strong>{{ provider.name }}</strong>
            <span :title="location">{{ location }}</span>
          </div>
          <span v-if="displayTier" class="quotaTier" :title="displayTier">{{ displayTier }}</span>
          <button
            v-if="canFetch"
            type="button"
            class="quotaRefreshBtn"
            :disabled="isLoading"
            title="刷新额度"
            aria-label="刷新额度"
            @click="refresh(true)">
            <icon-refresh :size="16" :class="{ quotaSpin: isLoading }" aria-hidden="true" />
          </button>
        </header>

        <section v-for="(section, sectionIndex) in sections" :key="sectionIndex" class="quotaGroup">
          <strong v-if="section.title" class="groupName" :title="section.description">{{ section.title }}</strong>
          <div v-for="(row, index) in section.rows" :key="index" class="quotaBucket" :data-tone="row.tone">
            <div class="bucketRow">
              <span :title="row.label">{{ row.label }}</span>
              <strong class="bucketValue">{{ row.value }}</strong>
            </div>
            <div
              class="quotaTrack"
              :role="row.percent === null ? undefined : 'progressbar'"
              :aria-label="row.percent === null ? undefined : `${section.title} ${row.label}剩余`.trim()"
              :aria-valuenow="row.percent ?? undefined"
              :aria-valuetext="row.percent === null ? undefined : row.value">
              <div class="quotaFill" :style="{ transform: `scaleX(${(row.percent ?? 0) / 100})` }" />
            </div>
            <div class="bucketDetail" :title="row.detail">{{ row.detail }}</div>
          </div>
        </section>

        <footer v-if="isLoading || currentQuota?.groups.length" class="quotaFoot">
          <span v-if="isLoading" role="status">正在查询…</span>
          <template v-else-if="currentQuota">
            <span v-if="currentError || currentQuota.cached">缓存数据</span>
            <span>{{ formatFetchedAt(currentQuota.fetchedAt, nowTick) }}</span>
          </template>
        </footer>
        <div v-if="message" class="quotaNotice" :class="{ error: currentError }" :role="currentError ? 'alert' : 'status'">
          <component :is="currentError ? IconAlertTriangle : IconInfoCircle" :size="16" aria-hidden="true" />
          <span>{{ message }}</span>
        </div>
      </div>
    </popoverPanel>
  </div>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";
import { IconAlertTriangle, IconGauge, IconInfoCircle, IconRefresh } from "@tabler/icons-vue";
import type { HarnessAccountQuota } from "@coda/contracts/harnessAcp";
import antigravityLogo from "../acp/antigravityLogo.svg";
import codexLogo from "../acp/codexLogo.svg";
import claudeCodeLogo from "../cc/claudeCodeLogo.svg";
import { createAcpApi } from "../acp/acpApi";
import type { CcStore } from "../cc/ccSession";
import { useHost } from "../host";
import { errorMessage, fetchHostUsage } from "../remote/remoteApi";
import {
  formatFetchedAt,
  formatPercent,
  primaryPillSummary,
  quotaSections,
  withResetTimes,
  type QuotaKernel,
} from "./quotaFormat";

// 本机外部内核额度：agy 与 codex 均走各自 `/api/harness/acp/usage?vendor=`。
const agyApi = createAcpApi("agy");
const codexApi = createAcpApi("codex");

const props = defineProps<{
  kernel: QuotaKernel;
  acpAvailable: boolean;
  acpAuthRequired: boolean;
  acpTier?: string;
  hostId?: string;
  hostAlias?: string;
  hostConnected: boolean;
  terminalId?: string;
  activeModel?: string;
  ccStore: CcStore;
}>();

const {
  components: { popoverPanel, spinnerIcon },
} = useHost();

const popoverOpen = ref(false);
const nowTick = ref(Date.now());
const staleThresholdMs = 60_000;

interface QuotaSlot {
  quota: HarnessAccountQuota | null;
  loading: boolean;
  error: string;
}

const slots = reactive<Record<string, QuotaSlot>>({});

function ensureSlot(key: string): QuotaSlot {
  if (!slots[key]) {
    slots[key] = { quota: null, loading: false, error: "" };
  }
  return slots[key]!;
}

const sources = {
  "acp:agy": { name: "Antigravity", logo: antigravityLogo },
  "acp:codex": { name: "Codex", logo: codexLogo },
  "tui:agy": { name: "Antigravity", logo: antigravityLogo },
  "tui:claudeCode": { name: "Claude Code", logo: claudeCodeLogo },
};
const local = computed(() => props.kernel.startsWith("acp:"));
const provider = computed(() => sources[props.kernel]);
const location = computed(() => local.value ? "本机" : props.hostAlias || "远程主机");
const targetKey = computed(() => local.value ? props.kernel : `${props.kernel}:${props.hostId || ""}`);
const canFetch = computed(() => local.value
  ? props.acpAvailable && !props.acpAuthRequired
  : Boolean(props.hostId) && props.hostConnected,
);
const currentSlot = computed(() => canFetch.value ? slots[targetKey.value] : undefined);
const currentQuota = computed(() => currentSlot.value?.quota ?? null);
const isLoading = computed(() => Boolean(currentSlot.value?.loading));
const currentError = computed(() => currentSlot.value?.error ?? "");
const displayTier = computed(() => currentQuota.value?.tier || (local.value && canFetch.value ? props.acpTier : ""));
const unavailableReason = computed(() => {
  if (!local.value) return props.hostId ? "连接主机后可查看额度" : "请先选择远程主机";
  if (!props.acpAvailable) return `本机未检测到 ${provider.value.name}`;
  return props.kernel === "acp:codex" ? "登录 ChatGPT 后可查看 Codex 额度" : "登录 Antigravity 后可查看额度";
});

const sections = computed(() => quotaSections(props.kernel, currentQuota.value, nowTick.value));
// 版式固定，没读到数字的原因统一写在最下面，不挤动上面的行。
const message = computed(() => {
  if (!canFetch.value) return unavailableReason.value;
  if (currentError.value || !currentQuota.value) return currentError.value;
  if (currentQuota.value.notice || currentQuota.value.groups.length) return currentQuota.value.notice;
  return props.kernel === "tui:claudeCode" ? "没有读到额度，请在终端里用 /usage 查看" : "没有读到额度";
});

const pillSummary = computed(() => primaryPillSummary(currentQuota.value, props.activeModel ?? ""));
const triggerWarnDot = computed(() => Boolean(
  (local.value && props.acpAuthRequired) || currentError.value || currentQuota.value?.notice,
));

const triggerAriaLabel = computed(() => {
  const base = `${location.value} · ${provider.value.name} 账号额度`;
  if (!canFetch.value) return `${base} · ${unavailableReason.value}`;
  if (isLoading.value) return `${base} · 正在查询`;
  const summary = pillSummary.value;
  if (!summary) return base;
  return `${base} · ${summary.groupName} · ${summary.bucketName}剩余 ${formatPercent(summary.percent)}`;
});
const triggerTooltip = computed(() =>
  currentError.value ? `${triggerAriaLabel.value} · ${currentError.value}` : triggerAriaLabel.value,
);

async function refresh(force: boolean) {
  if (!canFetch.value || isLoading.value) return;
  const key = targetKey.value;
  const kernel = props.kernel;
  const hostId = props.hostId ?? "";
  const terminalId = props.terminalId;
  const slot = ensureSlot(key);
  slot.loading = true;
  slot.error = "";

  const trackCc = kernel === "tui:claudeCode" && Boolean(hostId);
  if (trackCc) props.ccStore.markCheckingUsage(hostId, true);

  try {
    const quota =
      kernel === "acp:agy"
        ? await agyApi.fetchAcpUsage(force)
        : kernel === "acp:codex"
          ? await codexApi.fetchAcpUsage(force)
          : await fetchHostUsage(hostId, kernel === "tui:agy" ? "agy" : "claudeCode", {
              terminalId: kernel === "tui:claudeCode" ? terminalId : undefined,
              force,
            });
    slot.quota = withResetTimes(quota);
    slot.error = "";
    nowTick.value = Date.now();
  } catch (error) {
    slot.error = errorMessage(error, "读取账号额度失败");
  } finally {
    if (trackCc) props.ccStore.markCheckingUsage(hostId, false);
    slot.loading = false;
  }
}

function onPopoverOpened() {
  nowTick.value = Date.now();
  if (!canFetch.value || isLoading.value) return;
  const existing = currentQuota.value;
  const stale = !existing || currentError.value || !existing.groups.length
    || nowTick.value - existing.fetchedAt >= staleThresholdMs
    || existing.groups.some(group => group.buckets.some(bucket => bucket.resetTime && Date.parse(bucket.resetTime) <= nowTick.value));
  if (stale) {
    void refresh(Boolean(existing));
  }
}

// 仅在打开期间更新本地时间文案，不轮询供应商或远程终端。
watch(popoverOpen, (visible, _, onCleanup) => {
  if (!visible) return;
  onPopoverOpened();
  const clock = setInterval(() => { nowTick.value = Date.now(); }, 10_000);
  onCleanup(() => clearInterval(clock));
});

watch([targetKey, canFetch], ([key, ready], [previous]) => {
  // 删除整个槽位，断线前发出的请求即使晚到也只能写回旧对象。
  if (!ready) delete slots[key];
  if (previous !== key && !previous.endsWith(":")) {
    popoverOpen.value = false;
  } else if (ready && popoverOpen.value) {
    onPopoverOpened();
  }
});
</script>

<style scoped lang="scss">
.accountQuotaWrap {
  display: inline-flex;
  align-items: center;
  flex-shrink: 0;

  .quotaTriggerBtn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    font-weight: 500;
    line-height: 1;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover,
    &.open {
      background: var(--uiFillDefault);
      color: var(--uiTextPrimary);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    .quotaGlyph,
    .quotaSpin {
      flex-shrink: 0;
    }

    .quotaPct {
      font-weight: 600;
      color: var(--uiTextPrimary);
    }

    &[data-tone="warning"] {
      .quotaGlyph,
      .quotaPct {
        color: var(--uiWarningIcon);
      }
    }

    &[data-tone="danger"] {
      .quotaGlyph,
      .quotaPct {
        color: var(--uiDangerText);
      }
    }

    .quotaDot {
      width: 6px;
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningIcon);
      flex-shrink: 0;
    }

    // 顶栏很窄时只留百分比，还没查到时只留图标
    @container (max-width: 480px) {
      .quotaText,
      .quotaGlyph:has(+ .quotaPct) { display: none; }
    }
  }
}

.quotaPopoverBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
  min-width: 0;
  max-height: min(540px, 68vh);
  overflow-y: auto;
  overscroll-behavior: contain;
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  font-variant-numeric: tabular-nums;

  .quotaHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace10);

    img {
      object-fit: contain;
      flex-shrink: 0;

      &.monochrome {
        .dark & { filter: invert(1); }
      }
    }

    .quotaIdentity {
      display: flex;
      flex-direction: column;
      flex: 1;
      min-width: 0;
      span {
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);
      }
    }

    .quotaIdentity span,
    .quotaTier {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .quotaTier {
      max-width: 38%;
      padding: var(--uiSpace2) var(--uiSpace8);
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontLabel);
    }

    .quotaRefreshBtn {
      display: grid;
      place-items: center;
      flex-shrink: 0;
      width: var(--uiControlDense);
      height: var(--uiControlDense);
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;

      &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:focus-visible { background: var(--uiFocusPlate); outline: none; }
      &:disabled { cursor: progress; }
    }
  }

  .quotaNotice {
    display: flex;
    align-items: flex-start;
    gap: var(--uiSpace8);
    padding: var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    color: var(--uiTextSecondary);
    background: var(--uiFillSubtle);
    overflow-wrap: anywhere;

    svg { flex-shrink: 0; margin-top: var(--uiSpace2); }
    &.error { color: var(--uiDangerText); background: var(--uiDangerTint); }
  }

  .quotaGroup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    overflow-wrap: anywhere;

    .groupName {
      font-size: var(--uiFontLabel);
      color: var(--uiTextSecondary);
    }
  }

  .quotaBucket {
    --quotaColor: var(--uiBrand);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace6);

    &[data-tone="warning"] { --quotaColor: var(--uiWarningIcon); }
    &[data-tone="danger"] { --quotaColor: var(--uiDangerIcon); }
    &[data-tone="warning"] .bucketValue { color: var(--uiWarningText); }
    &[data-tone="danger"] .bucketValue { color: var(--uiDangerText); }
    &[data-tone="muted"] .bucketValue { color: var(--uiTextSecondary); font-weight: 400; }

    .bucketRow {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: var(--uiSpace8);

      span {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }

    .bucketValue { flex-shrink: 0; }
    .quotaTrack {
      height: 6px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      overflow: hidden;

      .quotaFill {
        height: 100%;
        border-radius: inherit;
        background: var(--quotaColor);
        transform-origin: left;
        transition: transform var(--uiDurationBase) var(--uiEaseOutExpo);
      }
    }
  }

  .bucketDetail,
  .quotaFoot {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
  }

  // 没有内容时也占一行，每次查询高度都一样
  .bucketDetail {
    min-height: var(--uiLineLabel);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .quotaFoot {
    display: flex;
    justify-content: flex-end;
    gap: var(--uiSpace8);
    font-size: var(--uiFontCaption);
  }
}

.quotaSpin {
  animation: quotaRotate 0.9s linear infinite;
}

@keyframes quotaRotate {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .quotaPopoverBody .quotaBucket .quotaTrack .quotaFill { transition: none; }
  .quotaSpin {
    animation: none;
  }
}
</style>
