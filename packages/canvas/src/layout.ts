import { computed, onScopeDispose, ref } from "vue";
import type { VueFlowStore } from "@vue-flow/core";
import type { arrangeCanvas } from "./arrangeCanvas";

type Layout = typeof arrangeCanvas;
type Result = Awaited<ReturnType<Layout>>;

// 桌面可直接调用，浏览器在第一次整理时加载布局算法。
export function useLayout(flow: VueFlowStore, layout: Layout, report: (error: unknown) => void) {
  let controller: AbortController | undefined;
  const arranging = ref(false);
  const canArrange = computed(() => {
    if (arranging.value || !flow.nodes.value.length) return false;
    return flow.nodes.value.every(node => node.parentNode || (node.dimensions.width > 0 && node.dimensions.height > 0));
  });

  function cancel() {
    controller?.abort();
  }
  onScopeDispose(cancel);

  async function arrange(apply: (result: Result) => void, batch?: (action: () => Promise<void>) => Promise<void>) {
    if (!canArrange.value) return;
    controller = new AbortController();
    const { signal } = controller;
    arranging.value = true;
    async function run() {
      signal.throwIfAborted();
      const result = await layout(flow, signal);
      signal.throwIfAborted();
      if (result.arrangedNodeIds.length) apply(result);
    }
    try {
      if (batch) await batch(run);
      else await run();
    } catch (error) {
      if (!signal.aborted) report(error);
    } finally {
      controller = undefined;
      arranging.value = false;
    }
  }

  return { canArrange, arrange, cancel };
}
