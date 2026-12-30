import { computed, onScopeDispose } from "vue";
import type { Connection, Edge, VueFlowStore } from "@vue-flow/core";
import type { canvasAction } from "./shortcuts";

// 宿主持有原工程和账号上下文，画布只发送编辑意图。
export interface CanvasHost {
  flow: VueFlowStore;
  prepareEdge?: (connection: Connection) => Edge | undefined;
  changed: () => void;
  savePending: () => void;
  flush: () => Promise<void>;
  history: (direction: "undo" | "redo") => void;
  arrange: () => void;
  fit: () => void;
}

export function useCanvasHost(host: CanvasHost) {
  const { flow } = host;
  const zoomPercent = computed(() => Math.round(flow.viewport.value.zoom * 100));
  function setZoom(percent?: number) {
    if (percent !== undefined && Number.isFinite(percent)) void flow.zoomTo(percent / 100);
  }

  function connect(connection: Connection) {
    const edge = host.prepareEdge ? host.prepareEdge(connection) : connection;
    if (!edge) return;
    flow.addEdges(edge);
    host.changed();
  }

  function disconnect(id: string) {
    if (!flow.findEdge(id)) return;
    flow.removeEdges(id);
    host.changed();
  }

  function visibilityChanged() {
    if (document.hidden) host.savePending();
  }
  document.addEventListener("visibilitychange", visibilityChanged);
  window.addEventListener("pagehide", host.savePending);
  onScopeDispose(() => {
    document.removeEventListener("visibilitychange", visibilityChanged);
    window.removeEventListener("pagehide", host.savePending);
  });

  function run(action: NonNullable<ReturnType<typeof canvasAction>>) {
    switch (action) {
      case "undo":
      case "redo":
        host.history(action);
        break;
      case "arrange":
        host.arrange();
        break;
      case "fitView":
        host.fit();
        break;
      case "zoomIn":
      case "zoomOut":
        void flow[action]();
        break;
      default:
        return false;
    }
    return true;
  }

  return { flow, connect, disconnect, run, zoomPercent, setZoom, flush: host.flush };
}

export type CanvasController = ReturnType<typeof useCanvasHost>;
