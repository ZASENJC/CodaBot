import { initCanvas } from "./canvas";
import { initChat } from "./chat";
import { initDownloads } from "./downloads";
import { currentLocale, initLangSwitch } from "./locale";
import { onceVisible, reducedMotion, token } from "./motion";

const copiedMs = 1600;

const copyFeedback = {
  zh: { ok: "已复制", fail: "请手动复制" },
  en: { ok: "Copied", fail: "Copy manually" },
} as const;

function initNavigation(): void {
  const nav = document.querySelector<HTMLElement>(".siteNav");
  const toggle = nav?.querySelector<HTMLButtonElement>(".navToggle");
  if (!nav || !toggle) return;

  toggle.addEventListener("click", () => {
    toggle.ariaExpanded = String(toggle.ariaExpanded !== "true");
  });
  document.addEventListener("click", event => {
    if (!toggle.contains(event.target as Node)) toggle.ariaExpanded = "false";
  });
  nav.addEventListener("focusout", event => {
    if (event.relatedTarget instanceof Node && !nav.contains(event.relatedTarget)) toggle.ariaExpanded = "false";
  });
  nav.addEventListener("keydown", event => {
    if (event.key === "Escape" && toggle.ariaExpanded === "true") {
      toggle.ariaExpanded = "false";
      toggle.focus();
    }
  });

  const sections = [...document.querySelectorAll<HTMLElement>(".sitePage")];
  const links = nav.querySelectorAll<HTMLAnchorElement>('a[href^="#"]');
  let active = "";
  const update = () => {
    nav.classList.toggle("scrolled", window.scrollY > 0);
    let current = "";
    const midpoint = (window.innerHeight + nav.offsetHeight) / 2;
    for (const section of sections) {
      if (section.getBoundingClientRect().top > midpoint) break;
      current = section.id ? "#" + section.id : "";
    }
    if (window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 1) current = "#community";
    if (active === current) return;
    active = current;
    for (const link of links) {
      if (link.hash === current) link.setAttribute("aria-current", "location");
      else link.removeAttribute("aria-current");
    }
  };
  update();
  window.addEventListener("scroll", update, { passive: true });
  window.addEventListener("resize", update);
  initPaging(nav, sections);
}

// 仅在整屏边界累计滚轮行程。长内容、对话、弹窗和触摸滚动交给浏览器。
function initPaging(nav: HTMLElement, sections: HTMLElement[]): void {
  // 输入间隔与动画时长独立：慢滚可累计，持续滚动在缓冲期结束后重新计程。
  const collectMs = 600;
  const turnIntervalMs = 720;
  const inertiaGapMs = 110;
  let lastWheel = -Infinity;
  let lastTurn = -Infinity;
  let turnDirection = 0;
  let innerDirection = 0;
  let travel = 0;

  window.addEventListener("wheel", event => {
    if (event.defaultPrevented || !event.cancelable || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (!(event.target instanceof Element) || event.target.closest("dialog")) return;
    const { deltaMode, deltaX, deltaY, timeStamp } = event;
    if (Math.abs(deltaX) >= Math.abs(deltaY)) return;

    const direction = Math.sign(deltaY);
    const down = direction > 0;
    const gap = timeStamp - lastWheel;
    lastWheel = timeStamp;
    if (gap > collectMs || travel * deltaY < 0) travel = 0;
    if (gap > inertiaGapMs || direction !== innerDirection) innerDirection = 0;

    const inner = event.target.closest(".chatViewport, .navLinks");
    if (inner && (down ? inner.scrollTop + inner.clientHeight < inner.scrollHeight - 1 : inner.scrollTop > 1)) {
      innerDirection = direction;
      travel = 0;
      return;
    }
    // 内层滚动到边界后，挡住同一串连续输入的惯性。翻页缓冲只限制同向滚动。
    if (innerDirection || (direction === turnDirection && timeStamp - lastTurn < turnIntervalMs)) {
      event.preventDefault();
      return;
    }

    const top = nav.offsetHeight;
    const next = sections.find(section => {
      const bounds = section.getBoundingClientRect();
      return Math.abs(down ? bounds.top - window.innerHeight : bounds.bottom - top) <= 1;
    });
    if (!next) return;

    event.preventDefault();
    const height = window.innerHeight - top;
    const threshold = Math.max(120, Math.min(180, height * 0.2));
    let delta = deltaY;
    if (deltaMode === WheelEvent.DOM_DELTA_LINE) delta *= 16;
    if (deltaMode === WheelEvent.DOM_DELTA_PAGE) delta *= height;
    travel += delta;
    if (Math.abs(travel) < threshold) return;

    // 每次只走到相邻分区，向上进入长页时先看页尾。
    lastTurn = timeStamp;
    turnDirection = direction;
    travel = 0;
    next.scrollIntoView({ block: down ? "start" : "end" });
  }, { passive: false });
}

// 按品牌线稿的黑色覆盖率排字，指针移动只更新原图遮罩的中心。
function initHero(): void {
  const art = document.querySelector<HTMLElement>(".heroArt");
  const figure = art?.querySelector<HTMLImageElement>(".heroFigure");
  if (!art || !figure) return;

  const canvas = document.createElement("canvas");
  canvas.setAttribute("aria-hidden", "true");
  const context = canvas.getContext("2d");
  if (!context) {
    art.classList.add("staticHero");
    return;
  }

  const render = () => {
    if (!figure.naturalWidth) return;
    // 先把原图缩到字符网格，再将每格放大为一个等宽字。固定网格使两层在缩放时始终对齐。
    const columns = 132;
    const cellWidth = 12;
    const cellHeight = 16;
    const rows = Math.round(columns * cellWidth / cellHeight * figure.naturalHeight / figure.naturalWidth);
    canvas.width = columns;
    canvas.height = rows;
    let pixels: Uint8ClampedArray;
    try {
      context.drawImage(figure, 0, 0, columns, rows);
      pixels = context.getImageData(0, 0, columns, rows).data;
    } catch {
      // 浏览器限制画布像素读取时直接展示原图。
      canvas.remove();
      art.classList.add("staticHero");
      return;
    }

    canvas.width = columns * cellWidth;
    canvas.height = rows * cellHeight;
    context.font = `600 19px ${token("--uiFontMono")}`;
    context.textBaseline = "middle";
    context.fillStyle = token("--uiTextPrimary");
    const letters = "CodaBot01";
    for (let row = 0; row < rows; row++) {
      for (let col = 0; col < columns; col++) {
        const offset = (row * columns + col) * 4;
        const ink = (1 - pixels[offset] / 255) * pixels[offset + 3] / 255;
        if (ink < 0.06) continue;
        const glyph = letters[(col + row * 5) % letters.length];
        context.globalAlpha = Math.min(1, ink * 1.6);
        context.fillText(glyph, col * cellWidth, (row + 0.5) * cellHeight);
      }
    }
    art.classList.remove("staticHero");
    if (!canvas.isConnected) art.prepend(canvas);
  };

  // 滚动或调整窗口时，指针即使静止，线稿在视口内的位置也会变化。
  let pointer: { x: number; y: number } | undefined;
  const updateReveal = () => {
    if (!pointer) return;
    const bounds = figure.getBoundingClientRect();
    figure.style.setProperty("--revealAt", `${pointer.x - bounds.left}px ${pointer.y - bounds.top}px`);
  };
  const hideReveal = () => {
    pointer = undefined;
    art.classList.remove("revealing");
  };
  const moveReveal = (event: PointerEvent) => {
    if (event.pointerType === "touch") return hideReveal();
    if (!pointer) art.classList.add("revealing");
    pointer = { x: event.clientX, y: event.clientY };
    updateReveal();
  };
  art.addEventListener("pointerenter", moveReveal);
  art.addEventListener("pointermove", moveReveal);
  art.addEventListener("pointerleave", hideReveal);
  art.addEventListener("pointercancel", hideReveal);
  art.addEventListener("animationend", updateReveal);
  window.addEventListener("scroll", updateReveal, { passive: true });
  window.addEventListener("resize", updateReveal);

  onceVisible(art, () => {
    if (figure.complete) render();
    else figure.addEventListener("load", render, { once: true });
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", render);
  }, 0);
}

function initGallery(): void {
  const section = document.querySelector<HTMLElement>("#modules");
  const dialog = section?.querySelector<HTMLDialogElement>(".previewDialog");
  const viewport = dialog?.querySelector<HTMLElement>(".previewScroll");
  if (!section || !dialog || !viewport) return;

  for (const input of section.querySelectorAll<HTMLInputElement>('input[name="module"]')) {
    input.addEventListener("click", () => {
      if (section.getBoundingClientRect().top > window.innerHeight * 0.25) section.scrollIntoView();
    });
  }

  if (!dialog.showModal) return;
  for (const button of section.querySelectorAll<HTMLButtonElement>(".zoomShot")) {
    button.hidden = false;
    button.addEventListener("click", () => {
      const source = button.parentElement!;
      const zoomed = document.createElement("div");
      if (source.closest(".devicePair")) zoomed.className = source.className;
      for (const image of source.querySelectorAll("img")) zoomed.append(image.cloneNode());
      viewport.replaceChildren(zoomed);
      dialog.showModal();
      viewport.scrollTo(0, 0);
    });
  }
  dialog.addEventListener("click", event => {
    if (event.target === dialog || (event.target as Element).closest(".closeShot")) dialog.close();
  });
}

function initReveal(): void {
  if (reducedMotion()) return;
  for (const section of document.querySelectorAll(".sitePage[id]")) {
    onceVisible(section, () => section.classList.add("entered"), 0.12);
  }
}

// 复制按钮：成功后按钮文字短暂改成“已复制”，失败时提示手动复制，不吞掉错误。
function initCopy(): void {
  const feedback = copyFeedback[currentLocale];
  for (const button of document.querySelectorAll<HTMLButtonElement>("[data-copy]")) {
    const label = button.querySelector<HTMLElement>("[data-copy-label]");
    if (!label) continue;
    const idle = label.textContent;
    let timer: ReturnType<typeof setTimeout> | undefined;
    button.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(button.dataset.copy ?? "");
        label.textContent = feedback.ok;
      } catch {
        label.textContent = feedback.fail;
      }
      clearTimeout(timer);
      timer = setTimeout(() => { label.textContent = idle; }, copiedMs);
    });
  }
}

initLangSwitch();
initNavigation();
initHero();
initGallery();
initReveal();
initCopy();
initDownloads();
initChat();
initCanvas();
