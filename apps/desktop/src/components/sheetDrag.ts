// A phone's bottom sheet follows a downward drag and is dismissed by it, as the OS's sheets are:
// from its header (the grabber) at any time, from its body when the body is scrolled to the top.
// Past `DISMISS_FRACTION` of its height, or with a downward flick, it slides out and closes;
// otherwise it springs back. Upward it gives a little and springs back. A sheet held open
// (`closable` false) gives both ways and never closes. The backdrop lightens with the drag.

import { useEffect, useRef, type RefObject } from "react";
import { holdPinKeys } from "./sheetArrival";

export const DISMISS_FRACTION = 0.3;
/** A release faster than this (px/ms, downward) closes the sheet once it has moved `FLICK_MIN_PX`. */
export const FLICK_VELOCITY = 0.5;
const FLICK_MIN_PX = 24;
/** A finger still this long before it lifts has no speed left: it lifts at rest. */
const REST_MS = 100;
const SLOP_PX = 6;
const OUT_MS = 200;
const BACK_MS = 260;
const EASE_OUT = "cubic-bezier(0.2, 0.8, 0.2, 1)";

/** Where the sheet sits for a drag of `dy` px: free downward when it may close, resisted otherwise. */
export function sheetOffset(dy: number, closable: boolean): number {
  if (dy >= 0 && closable) return dy;
  const give = Math.pow(Math.abs(dy), 0.7);
  return dy >= 0 ? give : -give;
}

/** Whether a release at `offset` px with `velocity` px/ms (downward positive) closes a sheet of `height` px. */
export function dismissed(offset: number, velocity: number, height: number): boolean {
  return offset > height * DISMISS_FRACTION || (velocity > FLICK_VELOCITY && offset > FLICK_MIN_PX);
}

/** Whether `target` is, or sits in, something that takes a drag itself: a field (its caret and
 * selection) or an element that handles its own touches (`touch-action: none`, a crop frame). */
function ownsDrag(target: Element, sheet: Element): boolean {
  for (let el: Element | null = target; el && el !== sheet; el = el.parentElement) {
    if (el.matches("input, textarea, select, [contenteditable]") || getComputedStyle(el).touchAction === "none") return true;
  }
  return false;
}

/** Whether `target` sits in something scrolled down between it and the sheet: the drag is its scroll. */
function inScrolledContent(target: Element, sheet: Element): boolean {
  for (let el: Element | null = target; el && el !== sheet; el = el.parentElement) if (el.scrollTop > 0) return true;
  return false;
}

export interface SheetDragOptions {
  /** A selector for an ancestor scroll root that sits outside the sheet. */
  scrollRootSelector?: string;
  /** Transform the sheet's direct children so fixed descendants stay viewport-fixed. */
  transformChildren?: boolean;
  /** Skip backdrop styles when the sheet parent is not a backdrop. */
  backdrop?: boolean;
}

export function useSheetDrag(
  panel: RefObject<HTMLElement | null>,
  enabled: boolean,
  closable: boolean,
  onClose: () => void,
  options: SheetDragOptions = {},
) {
  const close = useRef(onClose);
  close.current = onClose;
  const canClose = useRef(closable);
  canClose.current = closable;
  useEffect(() => {
    const sheet = panel.current;
    if (!enabled || !sheet) return;
    const scrim = sheet.parentElement;
    const scrollRoot = options.scrollRootSelector ? sheet.closest(options.scrollRootSelector) : null;
    let start: { x: number; y: number; header: boolean } | null = null;
    let dragging = false;
    let offset = 0;
    let last = { y: 0, t: 0 };
    let velocity = 0;
    let draggingTimer: ReturnType<typeof setTimeout> | null = null;
    let dismissTimer: ReturnType<typeof setTimeout> | null = null;
    let settleFrame1: number | null = null;
    let settleFrame2: number | null = null;
    const clearDraggingTimer = () => {
      if (draggingTimer !== null) {
        clearTimeout(draggingTimer);
        draggingTimer = null;
      }
    };
    const scheduleDraggingClear = () => {
      clearDraggingTimer();
      draggingTimer = setTimeout(() => {
        sheet.removeAttribute("data-sheet-dragging");
        draggingTimer = null;
      }, BACK_MS);
    };
    const clearDismissTimer = () => {
      if (dismissTimer !== null) {
        clearTimeout(dismissTimer);
        dismissTimer = null;
      }
      if (settleFrame1 !== null) {
        cancelAnimationFrame(settleFrame1);
        settleFrame1 = null;
      }
      if (settleFrame2 !== null) {
        cancelAnimationFrame(settleFrame2);
        settleFrame2 = null;
      }
    };

    const place = (y: number, ms = 0, ease = EASE_OUT) => {
      if (matchMedia("(prefers-reduced-motion: reduce)").matches) ms = 0;
      sheet.style.transition = ms ? `transform ${ms}ms ${ease}` : "none";
      if (options.transformChildren) {
        sheet.style.transform = "";
        sheet.style.setProperty("--sheet-drag-offset", `${y}px`);
        sheet.style.setProperty("--sheet-drag-transition", ms ? `transform ${ms}ms ${ease}` : "none");
      } else {
        sheet.style.transform = y ? `translateY(${y}px)` : "";
      }
      if (options.backdrop !== false && scrim) {
        const shown = Math.max(0, Math.min(1, 1 - y / Math.max(1, sheet.offsetHeight)));
        scrim.style.transition = ms ? `background-color ${ms}ms ${ease}` : "none";
        if (y > 0) scrim.style.setProperty("--sheet-shown", String(shown));
        else scrim.style.removeProperty("--sheet-shown");
      }
      if (y === 0 && ms) holdPinKeys(sheet);
    };
    // The sheet's own height controls when a drag is a dismissal. A sheet mounted in a page
    // must travel the viewport height on exit, even when its loading or error content is short.
    const dismissHeight = () => sheet.offsetHeight;
    const exitHeight = () => scrollRoot instanceof HTMLElement ? scrollRoot.clientHeight : sheet.offsetHeight;

    const onStart = (e: TouchEvent) => {
      if (e.touches.length !== 1) {
        // A second finger ends the drag where it is: the sheet goes back.
        if (dragging) {
          place(0, BACK_MS);
          if (options.transformChildren) scheduleDraggingClear();
        }
        dragging = false;
        offset = 0;
        return void (start = null);
      }
      // A sheet that has just taken another's place ignores a touch begun before it is armed (sheetMorph.ts).
      if (sheet.hasAttribute("data-unarmed")) return void (start = null);
      const target = e.target as Element;
      if (ownsDrag(target, sheet)) return void (start = null);
      if (options.transformChildren && target.closest(".action-bar")) return void (start = null);
      const header = target.closest(".sheet-header") !== null && target.closest("button, a") === null;
      if (!header && ((scrollRoot instanceof HTMLElement && scrollRoot.scrollTop > 0) || inScrolledContent(target, sheet))) {
        return void (start = null);
      }
      const touch = e.touches[0];
      start = { x: touch.clientX, y: touch.clientY, header };
      dragging = false;
      last = { y: touch.clientY, t: e.timeStamp };
      velocity = 0;
    };

    const onMove = (e: TouchEvent) => {
      if (!start) return;
      const touch = e.touches[0];
      const dx = touch.clientX - start.x;
      const dy = touch.clientY - start.y;
      if (!dragging) {
        if (Math.abs(dx) < SLOP_PX && Math.abs(dy) < SLOP_PX) return;
        // Sideways is the content's; from the body only a downward pull is the sheet's.
        if (Math.abs(dx) > Math.abs(dy) || (!start.header && dy < 0)) return void (start = null);
        dragging = true;
        clearDraggingTimer();
        sheet.style.animation = "none";
        if (options.transformChildren) sheet.setAttribute("data-sheet-dragging", "true");
      }
      e.preventDefault();
      const dt = Math.max(1, e.timeStamp - last.t);
      velocity = (touch.clientY - last.y) / dt;
      last = { y: touch.clientY, t: e.timeStamp };
      offset = sheetOffset(dy, canClose.current);
      place(offset);
    };

    const onEnd = (e: TouchEvent) => {
      if (!start) return;
      if (e.timeStamp - last.t > REST_MS) velocity = 0;
      const was = dragging;
      start = null;
      dragging = false;
      if (!was) return;
      const height = dismissHeight();
      if (canClose.current && dismissed(offset, velocity, height)) {
        place(exitHeight(), OUT_MS, "ease-in");
        clearDismissTimer();
        dismissTimer = setTimeout(() => {
          dismissTimer = null;
          if (!sheet.isConnected || panel.current !== sheet) return;
          close.current();
          // A sheet may refuse (a busy step, a question first): still there a frame later, it comes back.
          settleFrame1 = requestAnimationFrame(() => {
            settleFrame1 = null;
            settleFrame2 = requestAnimationFrame(() => {
              settleFrame2 = null;
              if (sheet.isConnected) {
                place(0, BACK_MS);
                scheduleDraggingClear();
              } else {
                sheet.removeAttribute("data-sheet-dragging");
              }
            });
          });
        }, OUT_MS);
      } else {
        place(0, BACK_MS);
        if (options.transformChildren) scheduleDraggingClear();
      }
      offset = 0;
    };

    sheet.addEventListener("touchstart", onStart, { passive: true });
    sheet.addEventListener("touchmove", onMove, { passive: false });
    sheet.addEventListener("touchend", onEnd);
    sheet.addEventListener("touchcancel", onEnd);
    return () => {
      sheet.removeEventListener("touchstart", onStart);
      sheet.removeEventListener("touchmove", onMove);
      sheet.removeEventListener("touchend", onEnd);
      sheet.removeEventListener("touchcancel", onEnd);
      clearDraggingTimer();
      // A covered sheet briefly disables this effect. Let a dismissal already in flight finish,
      // while the connected-panel guard above prevents a stale close after unmount.
      const keepDismiss = dismissTimer !== null && sheet.isConnected && panel.current === sheet;
      if (!keepDismiss) {
        sheet.style.removeProperty("--sheet-drag-offset");
        sheet.style.removeProperty("--sheet-drag-transition");
        sheet.style.removeProperty("transform");
        sheet.style.removeProperty("transition");
        sheet.removeAttribute("data-sheet-dragging");
        clearDismissTimer();
      }
    };
  }, [panel, enabled, options.backdrop, options.scrollRootSelector, options.transformChildren]);
}
