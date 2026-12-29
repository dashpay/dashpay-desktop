import { useEffect, useLayoutEffect, useRef, type RefObject } from "react";
import { device } from "../app/device";

export const SWIPE_FRACTION = 0.22;
export const FLICK_VELOCITY = 0.35;
export const FLICK_MIN_PX = 24;
export const EDGE_GUARD_PX = 24;
const REST_MS = 100;
const SLOP_PX = 6;
const BACK_MS = 260;
const ENTER_MS = 220;
const SUPPRESS_CLICK_MS = 300;
const EASE_OUT = "cubic-bezier(0.2, 0.8, 0.2, 1)";

export function swipeTarget<T>(kinds: readonly T[], current: T, dx: number, rtl: boolean): T | null {
  if (dx === 0) return null;
  const i = kinds.indexOf(current);
  if (i < 0) return null;
  const step = (dx < 0 ? 1 : -1) * (rtl ? -1 : 1);
  const next = i + step;
  return next >= 0 && next < kinds.length ? kinds[next] : null;
}

export function swipeOffset(dx: number, hasTarget: boolean): number {
  if (dx === 0 || hasTarget) return dx;
  const give = Math.pow(Math.abs(dx), 0.7);
  return dx > 0 ? give : -give;
}

export function swiped(offset: number, velocity: number, width: number): boolean {
  const dist = Math.abs(offset);
  if (dist === 0) return false;
  const speed = velocity * Math.sign(offset);
  if (speed < -FLICK_VELOCITY) return false;
  return dist > width * SWIPE_FRACTION || (speed > FLICK_VELOCITY && dist > FLICK_MIN_PX);
}

export function swipeOpacity(offset: number, width: number, hasTarget: boolean): number {
  if (!hasTarget || offset === 0) return 1;
  return Math.max(0.65, 1 - (Math.abs(offset) / Math.max(1, width)) * 0.45);
}

function reducedMotion(): boolean {
  return typeof window !== "undefined" && typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

function ownsHorizontalDrag(target: Element, root: Element): boolean {
  if (target.closest("[role=dialog], .sheet-scrim, .receive-selector")) return true;
  for (let el: Element | null = target; el && el !== root; el = el.parentElement) {
    if (el.matches("input, textarea, select, [contenteditable]")) return true;
    const style = getComputedStyle(el);
    if (style.touchAction === "none") return true;
    if ((style.overflowX === "auto" || style.overflowX === "scroll") && el.scrollWidth > el.clientWidth + 1) return true;
  }
  return false;
}

function clearCardStyles(card: HTMLElement) {
  card.style.transition = "";
  card.style.transform = "";
  card.style.opacity = "";
  card.style.animation = "";
}

export function useReceiveSwipe<T extends string>(
  cardRef: RefObject<HTMLElement | null>,
  {
    enabled,
    kinds,
    current,
    onSelect,
  }: {
    enabled: boolean;
    kinds: readonly T[];
    current: T;
    onSelect: (next: T) => void;
  },
) {
  const stateRef = useRef({ kinds, current, onSelect });
  stateRef.current = { kinds, current, onSelect };
  const pendingEnter = useRef<-1 | 0 | 1>(0);
  const settleTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const cancelSettle = () => {
    if (settleTimer.current !== null) {
      clearTimeout(settleTimer.current);
      settleTimer.current = null;
    }
  };

  useLayoutEffect(() => {
    const card = cardRef.current;
    const dir = pendingEnter.current;
    pendingEnter.current = 0;
    if (!card) return;
    cancelSettle();
    if (!enabled || dir === 0 || reducedMotion()) {
      clearCardStyles(card);
      return;
    }
    const enterPx = Math.round(Math.min(120, Math.max(48, card.offsetWidth * 0.28)));
    card.style.animation = "none";
    card.style.transition = "none";
    card.style.transform = `translateX(${dir * enterPx}px)`;
    card.style.opacity = "0.4";
    void card.offsetWidth;
    card.style.transition = `transform ${ENTER_MS}ms ${EASE_OUT}, opacity ${ENTER_MS}ms ${EASE_OUT}`;
    card.style.transform = "";
    card.style.opacity = "";
    settleTimer.current = setTimeout(() => {
      settleTimer.current = null;
      if (card.isConnected) clearCardStyles(card);
    }, ENTER_MS + 40);
  }, [cardRef, current, enabled]);

  useEffect(() => {
    const card = cardRef.current;
    if (!enabled || !card) return;
    const surface = card.closest<HTMLElement>(".page-receive") ?? card;
    let start: { x: number; y: number } | null = null;
    let dragging = false;
    let offset = 0;
    let last = { x: 0, t: 0 };
    let velocity = 0;
    let suppressClick = false;
    let suppressTimer: ReturnType<typeof setTimeout> | null = null;

    const clearSuppress = () => {
      suppressClick = false;
      if (suppressTimer !== null) {
        clearTimeout(suppressTimer);
        suppressTimer = null;
      }
    };

    const armSuppress = () => {
      clearSuppress();
      suppressClick = true;
      suppressTimer = setTimeout(clearSuppress, SUPPRESS_CLICK_MS);
    };

    const place = (x: number, ms = 0, opacity = 1) => {
      cancelSettle();
      if (reducedMotion()) ms = 0;
      if (x === 0 && ms === 0) {
        clearCardStyles(card);
        return;
      }
      card.style.transition = ms ? `transform ${ms}ms ${EASE_OUT}, opacity ${ms}ms ${EASE_OUT}` : "none";
      card.style.transform = x ? `translateX(${x}px)` : "";
      card.style.opacity = opacity < 1 ? String(opacity) : "";
      if (x === 0 && ms > 0) {
        settleTimer.current = setTimeout(() => {
          settleTimer.current = null;
          if (card.isConnected) clearCardStyles(card);
        }, ms + 40);
      }
    };

    const onStart = (e: TouchEvent) => {
      clearSuppress();
      if (e.touches.length !== 1) {
        if (dragging) place(0, BACK_MS);
        dragging = false;
        offset = 0;
        start = null;
        return;
      }
      const touch = e.touches[0];
      if (touch.clientX <= EDGE_GUARD_PX) {
        start = null;
        return;
      }
      const target = e.target instanceof Element ? e.target : null;
      if (!target || ownsHorizontalDrag(target, surface)) {
        start = null;
        return;
      }
      start = { x: touch.clientX, y: touch.clientY };
      dragging = false;
      offset = 0;
      last = { x: touch.clientX, t: e.timeStamp };
      velocity = 0;
    };

    const onMove = (e: TouchEvent) => {
      if (!start || e.touches.length !== 1) return;
      const touch = e.touches[0];
      const dx = touch.clientX - start.x;
      const dy = touch.clientY - start.y;
      if (!dragging) {
        if (Math.abs(dx) < SLOP_PX && Math.abs(dy) < SLOP_PX) return;
        if (Math.abs(dy) >= Math.abs(dx)) {
          start = null;
          return;
        }
        dragging = true;
        cancelSettle();
        card.style.animation = "none";
      }
      e.preventDefault();
      const dt = Math.max(1, e.timeStamp - last.t);
      velocity = (touch.clientX - last.x) / dt;
      last = { x: touch.clientX, t: e.timeStamp };
      const rtl = getComputedStyle(surface).direction === "rtl";
      const hasTarget = swipeTarget(stateRef.current.kinds, stateRef.current.current, dx, rtl) !== null;
      offset = swipeOffset(dx, hasTarget);
      place(offset, 0, swipeOpacity(offset, card.offsetWidth, hasTarget));
    };

    const finish = (e: TouchEvent, cancelled: boolean) => {
      if (!start) return;
      if (e.timeStamp - last.t > REST_MS) velocity = 0;
      const wasDragging = dragging;
      start = null;
      dragging = false;
      if (!wasDragging) return;
      armSuppress();
      const dx = offset;
      offset = 0;
      const rtl = getComputedStyle(surface).direction === "rtl";
      const next = cancelled ? null : swipeTarget(stateRef.current.kinds, stateRef.current.current, dx, rtl);
      if (next !== null && swiped(dx, velocity, card.offsetWidth)) {
        pendingEnter.current = dx < 0 ? 1 : -1;
        device.haptic("selection");
        stateRef.current.onSelect(next);
      } else {
        place(0, BACK_MS);
      }
    };

    const onEnd = (e: TouchEvent) => finish(e, false);
    const onCancel = (e: TouchEvent) => finish(e, true);
    const onClick = (e: MouseEvent) => {
      if (!suppressClick) return;
      clearSuppress();
      e.preventDefault();
      e.stopPropagation();
    };

    surface.addEventListener("touchstart", onStart, { passive: true });
    surface.addEventListener("touchmove", onMove, { passive: false });
    surface.addEventListener("touchend", onEnd);
    surface.addEventListener("touchcancel", onCancel);
    surface.addEventListener("click", onClick, true);
    return () => {
      cancelSettle();
      clearSuppress();
      clearCardStyles(card);
      surface.removeEventListener("touchstart", onStart);
      surface.removeEventListener("touchmove", onMove);
      surface.removeEventListener("touchend", onEnd);
      surface.removeEventListener("touchcancel", onCancel);
      surface.removeEventListener("click", onClick, true);
    };
  }, [cardRef, enabled]);
}
