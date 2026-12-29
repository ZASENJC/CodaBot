import { floatingBehavior } from "@coda/ui/floating";
import { isLinux } from "./platform";
import { touchInput } from "./viewport";

function isCollabModalTopmost(): boolean {
  if (typeof document === "undefined") return false;
  const collabModals = document.querySelectorAll<HTMLElement>(".collabModalBackdrop");
  const topCollab = collabModals[collabModals.length - 1];
  if (!topCollab) return false;
  const collabZ = Number.parseInt(window.getComputedStyle(topCollab).zIndex, 10) || 0;
  const hostOverlays = document.querySelectorAll<HTMLElement>(
    ".modalDialogOverlay, .dropdownMenuSurface, .popoverSurface, .selectPopper, .popConfirmSurface",
  );
  for (const overlay of hostOverlays) {
    if (window.getComputedStyle(overlay).display === "none") continue;
    const z = Number.parseInt(window.getComputedStyle(overlay).zIndex, 10) || 0;
    if (z > collabZ) return false;
    if (z === collabZ && (topCollab.compareDocumentPosition(overlay) & Node.DOCUMENT_POSITION_FOLLOWING)) return false;
  }
  return true;
}

floatingBehavior.deferEscape = isCollabModalTopmost;
floatingBehavior.ctrlClickOpensMenu = !isLinux;
floatingBehavior.touchInput = () => touchInput.value;
