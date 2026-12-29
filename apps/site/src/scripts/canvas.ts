import { onceVisible, reducedMotion, tokenMs, wait } from "./motion";

// 运行顺序：同一批并行，前一批完成才开始下一批。
const runBatches = [[1], [2, 3, 5], [4]];
const minimapScale = 200 / 1288;

type Edge = { from: HTMLElement; to: HTMLElement; path: SVGPathElement };

function nodeColor(node: HTMLElement): string {
  const color = [...node.classList].find(name => name.startsWith("nodeColor"))?.slice("nodeColor".length);
  return `var(--uiNode${color}Mid)`;
}

export function initCanvas(): void {
  const stage = document.querySelector<HTMLElement>("[data-canvas-stage]");
  const scene = stage?.querySelector<HTMLElement>("[data-canvas-scene]");
  const edgeLayer = stage?.querySelector<SVGSVGElement>("[data-canvas-edges]");
  const minimap = stage?.querySelector<HTMLElement>("[data-canvas-minimap]");
  const runButton = stage?.querySelector<HTMLButtonElement>("[data-canvas-run]");
  if (!stage || !scene || !edgeLayer || !minimap || !runButton) return;

  const stacked = matchMedia("(max-width: 960px)");
  const nodes = [...scene.querySelectorAll<HTMLElement>(".node")];
  const nodeBySerial = new Map(nodes.map(node => [Number(node.dataset.serial), node]));
  const offsets = new Map(nodes.map(node => [node, { x: 0, y: 0 }]));
  const minimapRects = new Map(nodes.map(node => {
    const rect = document.createElement("i");
    rect.className = [...node.classList].find(name => name.startsWith("nodeColor")) ?? "";
    minimap.append(rect);
    return [node, rect];
  }));

  const edges: Edge[] = nodes.flatMap(to => (to.dataset.from?.split(",") ?? []).map(serial => {
    const from = nodeBySerial.get(Number(serial))!;
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    // 连线取源节点中间调（D6）。
    path.style.stroke = nodeColor(from);
    edgeLayer.append(path);
    return { from, to, path };
  }));

  function box(node: HTMLElement) {
    const offset = offsets.get(node)!;
    return { x: node.offsetLeft + offset.x, y: node.offsetTop + offset.y, width: node.offsetWidth, height: node.offsetHeight };
  }

  function draw(): void {
    for (const { from, to, path } of edges) {
      const source = box(from);
      const target = box(to);
      if (stacked.matches) {
        const x = source.x + source.width / 2;
        const y = source.y + source.height;
        const endX = target.x + target.width / 2;
        const midY = (y + target.y) / 2;
        if (to.dataset.serial === "5") {
          // 配乐从脚本直接分出，绕开中间两排图像积木。
          const side = (target.x + target.width + scene!.clientWidth) / 2;
          const endY = target.y + target.height / 2;
          path.setAttribute("d", `M ${x} ${y} V ${y + 16} H ${side} V ${endY} H ${target.x + target.width}`);
        } else {
          path.setAttribute("d", `M ${x} ${y} C ${x} ${midY}, ${endX} ${midY}, ${endX} ${target.y}`);
        }
        continue;
      }
      const startX = source.x + source.width;
      const startY = source.y + source.height / 2;
      const endX = target.x;
      const endY = target.y + target.height / 2;
      const bend = Math.max(40, Math.abs(endX - startX) / 2);
      path.setAttribute("d", `M ${startX} ${startY} C ${startX + bend} ${startY}, ${endX - bend} ${endY}, ${endX} ${endY}`);
    }
    for (const [node, rect] of minimapRects) {
      const { x, y, width, height } = box(node);
      rect.style.transform = `translate(${x * minimapScale}px, ${y * minimapScale}px)`;
      rect.style.width = `${width * minimapScale}px`;
      rect.style.height = `${height * minimapScale}px`;
    }
  }

  function select(target: HTMLElement | undefined): void {
    for (const node of nodes) node.classList.toggle("selected", node === target);
  }

  // 拖动只响应鼠标和触控笔：手指在画布上是滑动页面。
  for (const node of nodes) {
    node.addEventListener("pointerdown", event => {
      if (stacked.matches || event.pointerType === "touch" || event.button !== 0) return;
      event.preventDefault();
      select(node);
      node.setPointerCapture(event.pointerId);
      node.classList.add("dragging");
      const start = { pointerX: event.clientX, pointerY: event.clientY, ...offsets.get(node)! };
      const onMove = (move: PointerEvent) => {
        if (stacked.matches) return;
        const next = { x: start.x + move.clientX - start.pointerX, y: start.y + move.clientY - start.pointerY };
        offsets.set(node, next);
        node.style.transform = `translate(${next.x}px, ${next.y}px)`;
        draw();
      };
      const onUp = () => {
        node.classList.remove("dragging");
        node.removeEventListener("pointermove", onMove);
        node.removeEventListener("pointerup", onUp);
        node.removeEventListener("pointercancel", onUp);
      };
      node.addEventListener("pointermove", onMove);
      node.addEventListener("pointerup", onUp);
      node.addEventListener("pointercancel", onUp);
    });
    node.addEventListener("click", () => select(node));
  }

  for (const reference of scene.querySelectorAll<HTMLButtonElement>("[data-node-ref]")) {
    reference.addEventListener("click", () => select(nodeBySerial.get(Number(reference.dataset.nodeRef))));
  }

  // 运行一遍：节点依次出进度条，连线虚线流动（§3.2、§11.5），产物到达时淡入。
  async function run(): Promise<void> {
    if (reducedMotion() || runButton!.disabled) return;
    runButton!.disabled = true;
    const never = new AbortController().signal;
    for (const node of nodes) {
      node.classList.remove("arrived");
      node.classList.add("pending");
    }
    for (const batch of runBatches) {
      const batchNodes = batch.map(serial => nodeBySerial.get(serial)!);
      for (const edge of edges) edge.path.classList.toggle("running", batchNodes.includes(edge.to));
      for (const node of batchNodes) {
        node.classList.add("running");
      }
      await wait(tokenMs("--uiGlowSpread"), never);
      for (const node of batchNodes) {
        node.classList.remove("running", "pending");
        node.classList.add("arrived");
      }
    }
    for (const edge of edges) edge.path.classList.remove("running");
    runButton!.disabled = false;
  }

  runButton.addEventListener("click", () => void run());
  stacked.addEventListener("change", () => {
    for (const node of nodes) {
      node.style.removeProperty("transform");
      offsets.set(node, { x: 0, y: 0 });
    }
    draw();
  });
  draw();
  const observer = new ResizeObserver(draw);
  observer.observe(scene);
  for (const node of nodes) observer.observe(node);
  onceVisible(stage, () => void run(), 0.4);
}
