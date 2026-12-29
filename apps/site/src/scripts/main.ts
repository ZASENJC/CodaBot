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

  const sections = document.querySelectorAll<HTMLElement>("main > section[id]");
  const links = nav.querySelectorAll<HTMLAnchorElement>('a[href^="#"]');
  let active = "";
  const update = () => {
    nav.classList.toggle("scrolled", window.scrollY > 0);
    let current = "";
    for (const section of sections) {
      if (section.getBoundingClientRect().top > window.innerHeight * 0.35) break;
      current = "#" + section.id;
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
  for (const section of document.querySelectorAll("main > section[id]")) {
    onceVisible(section, () => section.classList.add("entered"), 0);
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
