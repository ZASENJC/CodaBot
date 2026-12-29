<template>
  <section class="kernelSetup" role="region" :aria-label="title" data-quote-skip="1">
    <kernelMark :kernel="vendor" :size="28" />
    <h3>{{ title }}</h3>
    <p v-if="reason" class="setupReason">{{ reason }}</p>

    <button v-if="userCode" type="button" class="setupCode" title="复制设备码" @click="copyCode">{{ userCode }}</button>

    <div v-if="methods.length || codaModels.login || codaModels.providers" class="setupActions">
      <actionButton
        v-for="(method, index) in methods"
        :key="method.id"
        :variant="index ? 'secondary' : 'ink'"
        size="medium"
        compactTouch
        :loading="signingIn === method.id"
        :disabled="Boolean(signingIn) && signingIn !== method.id"
        @click="login(method.id)">{{ method.label }}</actionButton>
      <actionButton v-if="codaModels.login" :variant="methods.length ? 'secondary' : 'ink'" size="medium" compactTouch @click="emit('openSettings', 'account')">登录 Coda 账号</actionButton>
      <actionButton v-if="codaModels.providers" variant="secondary" size="medium" compactTouch @click="emit('openSettings', 'providers')">添加供应商</actionButton>
    </div>

    <details v-if="vendor === 'dsh' && problem === 'noModels'">
      <summary>使用 DeepSeek 账号</summary>
      <p>在终端运行 <code>dsh web</code> 登录，再回来重新检测。</p>
    </details>

    <div class="setupFoot">
      <button v-if="signInUrl" type="button" @click="openExternalUrl(signInUrl)">打开登录页</button>
      <button type="button" :disabled="checking" @click="recheck">{{ checking ? "正在检测…" : "重新检测" }}</button>
      <button type="button" @click="emit('choose')">换个内核</button>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from "vue";
import { noModelHints } from "@coda/contracts/acpModels";
import type { AcpAuthMethod, AcpAuthResponse, AcpRouterStatus, AcpStatusResponse, AcpVendor } from "@coda/contracts/harnessAcp";
import actionButton from "@/components/ui/actionButton.vue";
import { toast } from "@/components/ui/toast";
import { writeClipboardText } from "@/lib/clipboard";
import { openExternalUrl } from "@/lib/externalLinks";
import { kernelRequest } from "@/lib/kernelAcp";
import { kernelFamilies } from "@/lib/kernelPrefs";
import kernelMark from "./kernelMark.vue";

// 选定的内核还不能用时占据对话区：登录它自己的账号、换用 Coda 模型，或写明启动失败的原因。
// 登录由内核程序自己完成，Coda 不接触凭据。
const props = defineProps<{
  vendor: AcpVendor;
  problem: "login" | "noModels" | "failed";
  /** 启动失败时内核给出的原因。 */
  message?: string;
  router?: AcpRouterStatus;
}>();
const emit = defineEmits<{
  /** 可能已经能用了，页面重新打开会话。 */
  retry: [];
  choose: [];
  openSettings: [panel: "account" | "providers"];
}>();

const fallbackMethods: Record<AcpVendor, AcpAuthMethod[]> = {
  agy: [{ id: "oauth-personal", name: "" }, { id: "oauth-business", name: "" }],
  codex: [{ id: "chatgpt", name: "" }, { id: "chatgptDeviceCode", name: "" }],
  dsh: [],
  grok: [],
  claude: [],
};
const methodLabels: Record<string, string> = {
  "oauth-personal": "使用 Google 登录",
  "oauth-business": "Gemini Enterprise",
  "terminal-login": "终端贴码登录",
  "gemini-api-key": "GEMINI_API_KEY",
  chatgpt: "使用 ChatGPT 登录",
  chatgptDeviceCode: "设备码登录",
};

const lifetime = new AbortController();
const status = ref<AcpStatusResponse>();
const checking = ref(false);
const signingIn = ref("");
const signInUrl = ref("");
const userCode = ref("");
const failure = ref("");
let timer: ReturnType<typeof setTimeout> | undefined;

const name = computed(() => kernelFamilies.find(item => item.id === props.vendor)?.label ?? props.vendor);
const title = computed(() => {
  if (props.problem === "failed") return `${name.value} 没有启动成功`;
  return props.problem === "login" ? `登录 ${name.value}` : "暂无可用模型";
});
const hints = computed(() => noModelHints(props.router));
const reason = computed(() => failure.value
  || (props.problem === "failed" ? props.message : props.problem === "noModels" ? hints.value.pluginReason : ""));
const methods = computed(() => {
  if (props.problem === "failed") return [];
  const listed = status.value?.authMethods.length ? status.value.authMethods : fallbackMethods[props.vendor];
  return listed.map(method => ({ id: method.id, label: methodLabels[method.id] ?? method.name }));
});
// Codex 不登录自己的账号也能用 Coda 的模型。
const codaModels = computed(() => {
  if (props.vendor === "codex") return { login: props.problem !== "failed", providers: props.problem !== "failed" };
  return props.problem === "noModels" ? hints.value : { login: false, providers: false };
});

const request = <T,>(method: "GET" | "POST", path: string, body?: unknown) =>
  kernelRequest<T>(method, `${path}${path.includes("?") ? "&" : "?"}vendor=${props.vendor}`, body, lifetime.signal);

function finish() {
  clearTimeout(timer);
  signingIn.value = signInUrl.value = userCode.value = "";
  emit("retry");
}

// 浏览器里的登录完成后由内核告诉 Coda，这里定时看结果。
function poll(vendor: AcpVendor) {
  clearTimeout(timer);
  timer = setTimeout(async () => {
    const next = await request<AcpStatusResponse>("GET", "/status?connect=0").catch(() => undefined);
    if (lifetime.signal.aborted || vendor !== props.vendor || !signingIn.value) return;
    if (next?.capabilities?.logout) finish();
    else poll(vendor);
  }, 2500);
}

async function login(methodId: string) {
  const vendor = props.vendor;
  signingIn.value = methodId;
  failure.value = signInUrl.value = userCode.value = "";
  try {
    const result = await request<AcpAuthResponse>("POST", "/auth", { methodId });
    if (vendor !== props.vendor) return;
    signInUrl.value = result.authUrl || result.verificationUrl || "";
    userCode.value = result.userCode || "";
    if (signInUrl.value) {
      openExternalUrl(signInUrl.value);
      poll(vendor);
      return;
    }
    if (result.ok) return finish();
    failure.value = "登录还没有完成，请按浏览器或终端里的提示继续";
  } catch (error) {
    if (lifetime.signal.aborted || vendor !== props.vendor) return;
    failure.value = (error as Error).message;
  }
  signingIn.value = "";
}

// 在终端里登录过的，要让内核重新读一次登录状态。
async function recheck() {
  checking.value = true;
  await request("GET", "/status?connect=1").catch(() => undefined);
  checking.value = false;
  if (!lifetime.signal.aborted) finish();
}

async function copyCode() {
  await writeClipboardText(userCode.value);
  toast.success("已复制设备码");
}

watch(() => [props.vendor, props.problem] as const, async ([vendor]) => {
  clearTimeout(timer);
  status.value = undefined;
  signingIn.value = signInUrl.value = userCode.value = failure.value = "";
  if (props.problem !== "login") return;
  const next = await request<AcpStatusResponse>("GET", "/status?connect=0").catch(() => undefined);
  if (vendor === props.vendor) status.value = next;
}, { immediate: true });

onUnmounted(() => {
  clearTimeout(timer);
  lifetime.abort();
});
</script>

<style scoped lang="scss">
.kernelSetup {
  display: flex;
  flex: 0 0 auto;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace12);
  box-sizing: border-box;
  width: min(100%, 460px);
  margin: auto;
  padding: var(--uiSpace24) 0;
  color: var(--uiTextPrimary);
  text-align: center;

  h3 {
    margin: 0;
    font-family: var(--uiFontDisplayFamily);
    font-size: var(--uiFontTitle);
    font-weight: 600;
    line-height: var(--uiLineTitle);
    letter-spacing: -0.012em;
  }

  details {
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);

    summary { cursor: pointer; }
    p { margin: var(--uiSpace6) 0 0; }
    code { font-family: var(--uiFontMono); }
  }
}

.setupReason {
  margin: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;
}

.setupCode {
  padding: var(--uiSpace8) var(--uiSpace16);
  border: 0;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillDefault);
  color: var(--uiTextPrimary);
  font-family: var(--uiFontMono);
  font-size: var(--uiFontTitle);
  letter-spacing: 0.08em;
  cursor: copy;

  &:hover { background: var(--uiFillStrong); }
  &:focus-visible { outline: none; background: var(--uiFocusPlate); }
}

.setupActions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: var(--uiSpace8);
}

.setupFoot {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: var(--uiSpace4) var(--uiSpace16);

  button {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--uiTextSecondary);
    font: inherit;
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    cursor: pointer;

    &:hover:not(:disabled) { color: var(--uiTextPrimary); }
    &:focus-visible { outline: none; border-radius: var(--uiRadiusSm); background: var(--uiFocusPlate); }
    &:disabled { cursor: default; opacity: 0.6; }
  }
}
</style>
