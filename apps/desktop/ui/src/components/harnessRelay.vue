<template>
  <template v-if="settings">
    <div class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle grantTitle">
          {{ bot ? "Bot 主工作机" : "Harness 与 Science 可信设备" }}
          <statusTag v-if="pendingCount" tone="warning" size="small" round role="status">{{ pendingCount }} 个待批准</statusTag>
          <span v-if="state.devices.length" class="settingTag">已批准 {{ state.devices.length }} 台</span>
        </div>
        <div v-if="bot" class="settingRowDesc">在对话标题菜单中绑定主工作机。批准后可用电脑内核，单聊、群聊、附件和删除操作都会同步。</div>
        <div v-else-if="!moduleAvailable" class="settingRowDesc">先在「模块」中启用 Harness 或 Science，才能授权新设备。</div>
        <div v-else class="settingRowDesc">在移动端打开 Harness 或 Science 的单聊，核对校验码后批准。批准后可用电脑上的内核、接管编程会话、使用远程终端。</div>
        <div v-if="error" class="settingRowDesc grantError" role="alert">{{ error }}</div>
      </div>
      <div class="settingRowControl">
        <actionButton v-if="!bot && !moduleAvailable" size="medium" variant="secondary" @click="revealInOpenSettings('modules')">管理模块</actionButton>
        <actionButton variant="secondary" size="medium" iconOnly compactTouch :aria-label="bot ? '刷新 Bot 授权' : '刷新设备授权'" :disabled="busy" @click="refresh">
          <icon-refresh :size="18" aria-hidden="true" />
        </actionButton>
      </div>
    </div>
    <div v-for="item in state.pending" :key="item.id" class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">{{ item.known ? item.name + " · 重新核对" : item.name }}</div>
        <div class="settingRowDesc">{{ bot ? "Bot 校验码" : "校验码" }} <code class="grantCode" dir="ltr">{{ item.code }}</code></div>
      </div>
      <div class="settingRowControl">
        <actionButton variant="secondary" size="medium" :disabled="busy" @click="reject(item)">{{ item.known ? "不一致" : "拒绝" }}</actionButton>
        <actionButton variant="ink" size="medium" :disabled="busy" @click="approve(item)">{{ item.known ? "核对" : "核对并批准" }}</actionButton>
      </div>
    </div>
    <div v-for="device in state.devices" :key="device.key" class="settingRow">
      <div class="settingRowText">
        <div class="settingRowTitle">{{ device.name }}</div>
        <div class="settingRowDesc">{{ bot ? "Bot 已批准" : "已批准" }}{{ device.verified ? " · 校验码已核对" : "" }} · <code dir="ltr">{{ device.key.slice(0, 10) }}</code></div>
      </div>
      <div class="settingRowControl">
        <actionButton variant="danger" size="medium" :disabled="busy" @click="revoke(device)">
          <icon-trash :size="16" aria-hidden="true" />
          <span>撤销</span>
        </actionButton>
      </div>
    </div>
  </template>
  <aside v-else-if="state.controls.length" class="relayControl" aria-label="接力控制中的会话" aria-live="polite">
    <div v-for="item in state.controls" :key="item.epoch" class="relaySession" :title="controlText(item)">
      <icon-device-mobile :size="16" aria-hidden="true" />
      <span class="relayTitle" :aria-label="controlText(item)">{{ item.title }}</span>
      <actionButton variant="secondary" size="small" :disabled="busy" @click="decide({ action: 'reclaim', epoch: item.epoch })">收回</actionButton>
    </div>
  </aside>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from "vue";
import { IconDeviceMobile, IconRefresh, IconTrash } from "@tabler/icons-vue";
import { clientApi } from "@coda/contracts/clientApi";
import { clientSchemas } from "@coda/contracts/clientPolicy";
import {
  type HarnessDevice,
  type HarnessPairRequest,
  type HarnessRelayDecision,
  type HarnessRelayState,
} from "@coda/contracts/harnessRelay";
import actionButton from "@coda/ui/actionButton";
import statusTag from "@coda/ui/statusTag";
import { confirmDialog } from "@/components/ui/confirmDialog";
import { toast } from "@/components/ui/toast";
import { peekDesktopAccount } from "@/lib/cloudClient";
import { harnessAvailable, scienceAvailable } from "@/lib/appMode";
import { revealInOpenSettings } from "@/lib/settingsReveal";

const props = defineProps<{ settings?: boolean; bot?: boolean }>();
const empty: HarnessRelayState = { controls: [], devices: [], pending: [] };
const state = shallowRef(empty);
const pendingCount = computed(() => state.value.pending.length);
// 手机上的 Science 单聊也由电脑上的内核执行，与 Harness 接力共用这份设备批准（externalKernelDesign §7）
const moduleAvailable = computed(() => harnessAvailable.value || scienceAvailable.value);
defineExpose({ pendingCount });
// 胶囊上只有手机图标与会话名，完整说明在悬停提示与读屏文字里
const controlText = (item: HarnessRelayState["controls"][number]) => `${state.value.devices.find(d => d.key === item.key)?.name || "手机"} 正在控制 ${item.title}`;
const error = ref("");
const busy = ref(false);
let request: AbortController | undefined;
let timer: ReturnType<typeof setTimeout> | undefined;

async function requestState(decision?: HarnessRelayDecision) {
  request?.abort();
  const current = new AbortController();
  request = current;
  try {
    const { path, method } = props.bot
      ? decision ? clientApi.botRelayManageWrite : clientApi.botRelayManageRead
      : decision ? clientApi.harnessRelayManageWrite : clientApi.harnessRelayManageRead;
    const result = await fetch(path, {
      method,
      headers: { "x-coda-desktop": "1", "x-coda-workspace": "1", "Content-Type": "application/json" },
      body: decision ? JSON.stringify(decision) : undefined,
      cache: "no-store",
      signal: current.signal,
    });
    const reply = await result.json() as { data: HarnessRelayState; message?: string };
    if (current.signal.aborted) return;
    if (!result.ok) throw new Error(reply.message || "无法读取设备授权");
    state.value = clientSchemas.harnessRelayState.parse(reply.data);
    error.value = "";
  } catch (cause) {
    if (current.signal.aborted) return;
    error.value = cause instanceof Error ? cause.message : "无法读取设备授权";
    if (decision) toast.error(error.value);
    if (!decision) state.value = empty;
  }
}

async function refresh() {
  clearTimeout(timer);
  if (!busy.value && (props.settings || peekDesktopAccount()?.signedIn || state.value.controls.length)) await requestState();
  if (request?.signal.aborted) return;
  timer = setTimeout(refresh, props.settings || state.value.controls.length ? 2000 : 5000);
}

async function decide(decision: HarnessRelayDecision) {
  if (busy.value) return;
  busy.value = true;
  try {
    await requestState(decision);
  } finally {
    busy.value = false;
  }
}

// 恶意中继能在手机的其他文字里写上同样的数字，只有本机弹出的提示框可信
function comparison(item: HarnessPairRequest) {
  return item.compare
    ? '手机上要弹出带「一致」和「不一致」的提示框，里面的数字也是 ' + item.code + '，逐位相同才能批准。没有弹出，或写着「旧版校验码」，请拒绝。'
    : '请核对手机上的旧版校验码 ' + item.code + '。手机版本较旧，批准后不能同步生活数据。';
}

async function reject(item: HarnessPairRequest) {
  await decide({ action: "reject", id: item.id });
  if (!props.bot) return;
  // 手机可能已经点过一致，这里管不到它记下的内容，只能请本人处理。
  await confirmDialog.alert(
    "如果两边的数字不同，可能有人在中间冒充。手机上已经点了「一致」的，请在手机上解除绑定，再重新绑定。",
    "已拒绝 " + item.name,
    { confirmButtonText: "知道了", type: "warning" },
  ).catch(() => undefined);
}

async function recheck(item: HarnessPairRequest) {
  try {
    await confirmDialog.confirm(
      '手机「生活 → 设备直连」里也要列出 ' + item.code + '，逐位相同才能确认。没有列出，或数字出现在别的地方，请选不一致。两边都确认后，生活数据在两台设备上加密传送，接力只能看到密文。除记录和原件外，还会同步固定偏好、用途别名、自定义分类、账户名称、子钱包及规则，以及单笔加入或排除。',
      '重新核对 ' + item.name + '？',
      { confirmButtonText: "校验码一致", cancelButtonText: "取消", type: "warning" },
    );
  } catch { return; }
  await decide({ action: "approve", id: item.id });
}

async function approve(item: HarnessPairRequest) {
  if (item.known) return recheck(item);
  try {
    await confirmDialog.confirm(
      props.bot
        ? comparison(item) + item.name + ' 将同步这台电脑的全部 Bot 对话和附件，包括切换账号前的历史。删除会传播到另一端。获准后还能在单聊里调用电脑内核和模块工具，继承电脑的完全访问设置。'
        : '确认两端都显示 ' + item.code + '。批准后，' + item.name + ' 可以查看本机编程会话、发起和接管任务、处理单次授权，以远程账号的实际权限使用终端，并在 Science 单聊里使用电脑上的内核。',
      props.bot ? "将这台电脑设为主工作机？" : "批准此设备使用 Harness 与 Science？",
      { confirmButtonText: "校验码一致，批准", cancelButtonText: "取消", type: "warning" },
    );
  } catch { return; }
  await decide({ action: "approve", id: item.id });
}

async function revoke(device: HarnessDevice) {
  try {
    await confirmDialog.confirm(
      props.bot ? '停止 ' + device.name + ' 的 Bot 同步和外部内核接力。已同步的对话保留在设备上。'
        : '撤销后，' + device.name + ' 将失去跟看和控制权限。已运行的任务不会被终止。',
      "撤销设备授权？",
      { confirmButtonText: "撤销", cancelButtonText: "取消", type: "warning", confirmVariant: "danger" },
    );
  } catch { return; }
  await decide({ action: "revoke", key: device.key });
}

onMounted(refresh);
onBeforeUnmount(() => {
  clearTimeout(timer);
  request?.abort();
});
</script>

<style scoped lang="scss">
.settingRow {
  .grantTitle {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--uiSpace8);
  }

  .grantCode {
    color: var(--uiTextPrimary);
    font-family: var(--uiFontMono);
    font-size: var(--uiFontTitleSm);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    user-select: text;
  }

  .grantError {
    color: var(--uiDangerText);
  }
}

.relayControl {
  position: fixed;
  // 让开窗口顶边、栏顶栏与会话横条，不挡按钮；Windows 的内容区整体在标题栏之下，要再低一截
  inset-block-start: calc(var(--windowInsetTop, 0px) + 44px);
  inset-inline-end: var(--uiSpace16);
  // 滚动容器会裁掉阴影，四周留出位置；空白处不拦点击
  padding: var(--uiSpace8);
  pointer-events: none;
  z-index: var(--uiZModeOverlay);
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: var(--uiSpace6);
  max-width: min(296px, 90vw);
  max-height: 38vh;
  overflow: auto;

  html.winWindowInset & { inset-block-start: calc(var(--windowInsetTop, 0px) + 76px); }

  .relaySession {
    pointer-events: auto;
    display: flex;
    flex-shrink: 0;
    box-sizing: border-box;
    max-width: 100%;
    align-items: center;
    gap: var(--uiSpace8);
    padding: var(--uiSpace4) var(--uiSpace4) var(--uiSpace4) var(--uiSpace12);
    background: var(--uiBgElevated);
    border-radius: var(--uiRadiusFull);
    box-shadow: var(--uiShadowFloat);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);

    > :not(.relayTitle) { flex-shrink: 0; }

    .relayTitle {
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }
}
</style>
