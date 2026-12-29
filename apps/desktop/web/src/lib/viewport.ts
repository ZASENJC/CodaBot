import { readonly, ref } from "vue";

// 宿主能力与布局分开：浏览器接力和缩窄的桌面窗口使用同一断点。
const narrowQuery = window.matchMedia("(max-width: 640px)");
const touchQuery = window.matchMedia("(hover: none) and (pointer: coarse)");
const narrow = ref(narrowQuery.matches);
const touch = ref(touchQuery.matches);
const keyboard = ref(false);
export const narrowScreen = readonly(narrow);
export const touchInput = readonly(touch);
export const keyboardOpen = readonly(keyboard);
const updateNarrow = () => { narrow.value = narrowQuery.matches; };
const updateTouch = () => { touch.value = touchQuery.matches; };
narrowQuery.addEventListener("change", updateNarrow);
touchQuery.addEventListener("change", updateTouch);

const nonTextInputs = new Set(["button", "checkbox", "color", "file", "hidden", "image", "radio", "range", "reset", "submit"]);
function isTextInput(element: Element | null): boolean {
  if (element instanceof HTMLTextAreaElement) return !element.disabled && !element.readOnly;
  if (element instanceof HTMLInputElement) return !element.disabled && !element.readOnly && !nonTextInputs.has(element.type);
  return element instanceof HTMLElement && element.isContentEditable;
}

// 一个视口监听服务所有页面与传送到 body 的弹层；桌面常规缩放由 CSS 100dvh 同步跟手，只在移动端或视口偏离布局视口时写入像素变量，避免逐帧修改 :root 触发整页样式失效。
const viewport = window.visualViewport;
let frame = 0;
let settleTimer: ReturnType<typeof setTimeout> | undefined;
let layoutHeight = window.innerHeight;
let layoutWidth = window.innerWidth;
let lastReportedHeight = -1;
let lastReportedTop = -1;
let lastReportedWidth = -1;
let customHeightActive = false;
let customTopActive = false;
let lastEditAt = 0;
function updateViewport() {
  frame = 0;
  const root = document.documentElement;
  const unscaled = !viewport || Math.abs(viewport.scale - 1) < 0.01;
  const rawHeight = unscaled && viewport ? viewport.height : window.innerHeight;
  const rawTop = unscaled && viewport ? viewport.offsetTop : 0;
  const rawWidth = unscaled && viewport ? viewport.width : window.innerWidth;
  const height = Math.round(rawHeight);
  const top = Math.round(rawTop);
  const width = Math.round(rawWidth);
  const editing = isTextInput(document.activeElement);
  const needsCustomHeight = touch.value || !unscaled || Math.abs(rawHeight - window.innerHeight) > 1;
  const needsCustomTop = top !== 0;
  if (needsCustomHeight) {
    const heightValue = `${height}px`;
    if (!customHeightActive || root.style.getPropertyValue("--appHeight") !== heightValue) {
      root.style.setProperty("--appHeight", heightValue);
    }
    customHeightActive = true;
  } else if (customHeightActive) {
    root.style.removeProperty("--appHeight");
    customHeightActive = false;
  }
  if (needsCustomTop) {
    const topValue = `${top}px`;
    if (!customTopActive || root.style.getPropertyValue("--appTop") !== topValue) {
      root.style.setProperty("--appTop", topValue);
    }
    customTopActive = true;
  } else if (customTopActive) {
    root.style.removeProperty("--appTop");
    customTopActive = false;
  }
  const changed = height !== lastReportedHeight || top !== lastReportedTop || width !== lastReportedWidth;
  lastReportedHeight = height;
  lastReportedTop = top;
  lastReportedWidth = width;
  if (editing) lastEditAt = performance.now();
  // adjustResize / resizes-content 会连布局视口一起缩小，保留输入前高度才能识别键盘；失焦瞬间键盘仍在收起途中，等收起后再接受更矮的分屏高度。
  if (!unscaled || layoutWidth !== window.innerWidth || !touch.value) {
    layoutHeight = Math.max(window.innerHeight, unscaled ? rawHeight : 0);
    layoutWidth = window.innerWidth;
  } else if (window.innerHeight >= layoutHeight || (!editing && performance.now() - lastEditAt > 360)) {
    layoutHeight = window.innerHeight;
  } else if (!editing) {
    clearTimeout(settleTimer);
    settleTimer = setTimeout(scheduleViewport, 380);
  }
  const nextKeyboard = Boolean(touch.value && editing && unscaled && layoutHeight - rawHeight > 120);
  if (keyboard.value !== nextKeyboard) keyboard.value = nextKeyboard;
  root.classList.toggle("keyboardOpen", nextKeyboard);
  if (changed) window.dispatchEvent(new Event("coda:viewport-resize"));
}
function scheduleViewport() {
  if (!frame) frame = requestAnimationFrame(updateViewport);
}
viewport?.addEventListener("resize", scheduleViewport);
viewport?.addEventListener("scroll", scheduleViewport);
window.addEventListener("resize", scheduleViewport);
document.addEventListener("focusin", scheduleViewport);
document.addEventListener("focusout", scheduleViewport);
updateViewport();

if (import.meta.hot) import.meta.hot.dispose(() => {
  cancelAnimationFrame(frame);
  clearTimeout(settleTimer);
  narrowQuery.removeEventListener("change", updateNarrow);
  touchQuery.removeEventListener("change", updateTouch);
  viewport?.removeEventListener("resize", scheduleViewport);
  viewport?.removeEventListener("scroll", scheduleViewport);
  window.removeEventListener("resize", scheduleViewport);
  document.removeEventListener("focusin", scheduleViewport);
  document.removeEventListener("focusout", scheduleViewport);
});
