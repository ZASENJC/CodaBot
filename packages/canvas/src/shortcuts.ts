import { defaultCanvasShortcuts, getShortcutBindings, shortcutFromEvent, type CanvasShortcuts } from "@coda/contracts/canvasShortcuts";

const actions = [
  "group", "mergeGroup", "ungroup", "addNode", "moveTool", "handTool", "arrange", "search",
  "delete", "copy", "paste", "undo", "redo", "zoomIn", "zoomOut", "fitView",
] as const;

export function canvasAction(event: KeyboardEvent, bindings: CanvasShortcuts = defaultCanvasShortcuts) {
  if (event.type === "keyup" || event.isComposing) return;
  const pressed = shortcutFromEvent(event);
  return actions.find(action => getShortcutBindings(bindings[action]).includes(pressed));
}
