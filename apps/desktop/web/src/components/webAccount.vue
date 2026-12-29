<template>
  <section class="webAccount" aria-label="当前账号" :aria-busy="signingOut || switching">
    <dl class="accountInfo">
      <dt>账号</dt>
      <dd>{{ user?.displayName || user?.username || "未登录" }}</dd>
      <dt>用户名</dt>
      <dd>{{ user?.username || "—" }}</dd>
      <dt>账号类型</dt>
      <dd>{{ tenantLabels[tenant] }}</dd>
    </dl>
    <inlineAlert v-if="error" type="error" :title="error" />
    <div class="accountActions">
      <actionButton variant="secondary" size="medium" compactTouch :loading="switching" :disabled="sessionBusy || signingOut" @click="switchAccount">
        <icon-arrows-exchange v-if="!switching" :size="16" aria-hidden="true" />
        <span>{{ switching ? "正在跳转…" : "切换账号" }}</span>
      </actionButton>
      <actionButton variant="danger" size="medium" compactTouch :loading="signingOut" :disabled="sessionBusy || switching" @click="signOut">
        <icon-logout v-if="!signingOut" :size="16" aria-hidden="true" />
        <span>{{ signingOut ? "正在退出…" : "退出登录" }}</span>
      </actionButton>
    </div>
  </section>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { IconArrowsExchange, IconLogout } from "@tabler/icons-vue";
import { tenantLabels } from "@coda/identity/types";
import actionButton from "@/components/ui/actionButton.vue";
import inlineAlert from "@/components/ui/inlineAlert.vue";
import { isRecovering, isRemoteTransitioning, logout, message, onSessionNotice, sessionUser, startLogin } from "@/lib/webSession";

const user = sessionUser();
const tenant = user?.tenant ?? "coda";
const signingOut = ref(false);
const switching = ref(false);
const error = ref("");
const sessionBusy = ref(isRemoteTransitioning());
const stopSessionNotice = onSessionNotice(() => { sessionBusy.value = isRemoteTransitioning(); });
onBeforeUnmount(stopSessionNotice);

function switchAccount() {
  if (switching.value || signingOut.value || sessionBusy.value) return;
  error.value = "";
  try {
    startLogin(tenant, { prompt: "select_account" });
    switching.value = true;
  } catch (cause) {
    error.value = message(cause);
  }
}

async function signOut() {
  if (signingOut.value || switching.value) return;
  signingOut.value = true;
  error.value = "";
  try { await logout(); }
  catch (cause) {
    if (!isRecovering(cause)) error.value = message(cause);
    signingOut.value = false;
  }
}
</script>

<style lang="scss" scoped>
.webAccount {
  display: grid;
  gap: var(--uiSpace16);
  width: 100%;

  .accountInfo {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: var(--uiSpace8) var(--uiSpace16);
    margin: 0;
    font-size: var(--uiFontBody);
    line-height: var(--uiLineBody);

    dt { color: var(--uiTextSecondary); }
    dd {
      margin: 0;
      font-variant-numeric: tabular-nums;
      overflow-wrap: anywhere;
    }
  }

  .accountActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);

    > .actionButton {
      flex: 1 1 auto;
    }
  }
}
</style>
