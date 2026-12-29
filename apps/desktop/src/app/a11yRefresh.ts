// Android's WebView (Chromium 133 seen) does not send the accessibility tree of a subtree whose
// `inert` is removed: after a sheet or dialog closes, the tree TalkBack and the other accessibility
// clients read holds the screen's root with nothing under it until something else changes it (a
// touch). Changing the element's role for two frames makes Chromium build that subtree again; unlike
// `aria-hidden` it hides nothing, so focus restored inside it (a sheet's opener) is neither blocked
// nor lost. A change in the first half-second after the close does not take (seen at 0 and 300 ms on
// the emulator; 1 s worked every time), so the refresh runs 1 s and again 2.5 s after.

import { device } from "./device";

const MARK = "data-dw-a11y-refresh";

/** Rebuilds `el`'s accessibility subtree: another role for two frames, then its own again. */
export function refreshSubtree(el: Element, frame: (run: () => void) => void = requestAnimationFrame) {
  if (el.hasAttribute(MARK)) return;
  const role = el.getAttribute("role");
  el.setAttribute(MARK, "");
  el.setAttribute("role", role === null ? "none" : "generic");
  frame(() =>
    frame(() => {
      el.removeAttribute(MARK);
      if (role === null) el.removeAttribute("role");
      else el.setAttribute("role", role);
    }),
  );
}

/** The elements whose `inert` came off in `records` (and stays off). */
export function inertLifted(records: readonly Pick<MutationRecord, "oldValue" | "target">[]): Element[] {
  return records.flatMap((r) => {
    const el = r.target as Element;
    return r.oldValue !== null && el.nodeType === 1 && !el.hasAttribute("inert") ? [el] : [];
  });
}

/** Refreshes each element whose `inert` comes off, under `root`. Returns the stop. */
export function watchInertRemoval(root: Node, refresh: (el: Element) => void = (el) => refreshSubtree(el)): () => void {
  const watch = new MutationObserver((records) => inertLifted(records).forEach(refresh));
  watch.observe(root, { attributes: true, attributeFilter: ["inert"], attributeOldValue: true, subtree: true });
  return () => watch.disconnect();
}

const REFRESH_AFTER_MS = [1_000, 2_500];

/** Android only: the other web views send the tree. */
export function installA11yRefresh(doc: Document = document) {
  if (device.info.os !== "android") return;
  watchInertRemoval(doc.documentElement, (el) => {
    for (const ms of REFRESH_AFTER_MS) setTimeout(() => refreshSubtree(el), ms);
  });
}
