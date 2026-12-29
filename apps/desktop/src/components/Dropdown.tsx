// A dropdown: a trigger row and the list of its values drawn over the content under it (or over
// it when there is no room below), never pushing anything. The chosen value carries a check; a
// pick closes it and focus goes back to the trigger, as does Escape. Arrows, Home, End and typing
// a name move through the values and bring the one reached into view. A tap outside, a resize, or
// a scroll that leaves the trigger cut off or covered closes it; the list moves with its trigger, so
// any other scroll (a long locale's taller sheet, a value brought into view) leaves it open.
// On a phone the list's rows are revealed from its trigger's edge as it opens, its whole box taking taps from
// its first frame as a list shown at once would. A pick removes it in the same frame, as before: the eye is on
// the new value. Dismissed (Escape, a tap outside or on the trigger, back), it is covered back to that edge
// (`useClosing`), inert from its first closing frame and held where it was; it goes in one frame when its
// trigger goes away (a scroll, a resize), when another list opens, and inside a sheet that holds a secret.

import { useEffect, useId, useLayoutEffect, useRef, useState, type ButtonHTMLAttributes, type KeyboardEvent, type ReactNode } from "react";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { useBackHandler } from "../app/navigation";
import { SECRET_IN_VIEW, useClosing } from "./sheetExit";

export interface DropdownOption<T> {
  value: T;
  /** The words type-ahead matches. */
  text: string;
  content: ReactNode;
  /** A glyph before the value's words. */
  icon?: ReactNode;
  testId?: string;
  disabled?: boolean;
}

export type TriggerProps = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "onClick" | "children" | "type"> & { [data: `data-${string}`]: string | undefined };

const TYPEAHEAD_MS = 600;

/** The lists closing now: each ends at once when another opens. */
const closingLists = new Set<() => void>();
const GAP = 4;

function clipOf(el: HTMLElement): { top: number; bottom: number } {
  for (let p = el.parentElement; p; p = p.parentElement) {
    const overflow = getComputedStyle(p).overflowY;
    if (overflow !== "visible" && overflow !== "clip") {
      const r = p.getBoundingClientRect();
      return { top: Math.max(r.top, 0), bottom: Math.min(r.bottom, window.innerHeight) };
    }
  }
  return { top: 0, bottom: window.innerHeight };
}

/** An element's content box, inline edges only. */
function contentBox(el: HTMLElement): { left: number; right: number } {
  const style = getComputedStyle(el);
  const r = el.getBoundingClientRect();
  const left = r.left + el.clientLeft + parseFloat(style.paddingLeft);
  return { left, right: r.left + el.clientLeft + el.clientWidth - parseFloat(style.paddingRight) };
}

/** The inline edges the list stays within: the content of the column the nearest scroller holds (a page's
 * column inside its gutters), inside that scroller's own content box; the window when nothing scrolls. */
function inlineClipOf(el: HTMLElement): { left: number; right: number } {
  for (let child: HTMLElement = el, p = el.parentElement; p; child = p, p = p.parentElement) {
    if (getComputedStyle(p).overflowX === "visible" || getComputedStyle(p).overflowX === "clip") continue;
    const outer = contentBox(p);
    const inner = child === el ? outer : contentBox(child);
    return { left: Math.max(outer.left, inner.left, 0), right: Math.min(outer.right, inner.right, window.innerWidth) };
  }
  return { left: 0, right: window.innerWidth };
}

/** Which edge of the trigger the list hangs from: the given one, unless the list would pass the clip's edge
 * there and fits from the other; it keeps the given one when it fits neither. `start` and `end` are logical, so a
 * right-to-left page is the same rule mirrored. */
export function side(anchor: { left: number; right: number }, clip: { left: number; right: number }, width: number, given: "start" | "end", rtl: boolean): "start" | "end" {
  const box = (s: "start" | "end") => ((s === "start") !== rtl ? { left: anchor.left, right: anchor.left + width } : { left: anchor.right - width, right: anchor.right });
  const fits = (s: "start" | "end") => {
    const b = box(s);
    return b.left >= clip.left - 0.5 && b.right <= clip.right + 0.5;
  };
  const other = given === "start" ? "end" : "start";
  return fits(given) || !fits(other) ? given : other;
}

/** Where the list goes: under the trigger, or over it when it does not fit below and there is more
 * room above; capped (and scrolled) when it fits neither. */
export function placement(anchor: { top: number; bottom: number }, clip: { top: number; bottom: number }, needed: number): { above: boolean; maxHeight?: number } {
  const below = clip.bottom - anchor.bottom - GAP * 2;
  const over = anchor.top - clip.top - GAP * 2;
  const above = needed > below && over > below;
  const room = above ? over : below;
  return { above, maxHeight: needed > room ? Math.max(room, 96) : undefined };
}

function CheckIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="m3.5 8.5 3 3 6-7" />
    </svg>
  );
}

/** The trigger's mark: a down chevron, or on an iPhone the up-and-down pair of a pull-down menu. */
export function DropdownChevron({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 12 16" aria-hidden="true" className={className ? `dropdown-chevron ${className}` : "dropdown-chevron"}>
      <path className="dropdown-chevron-down" d="m2.5 6 3.5 3.5L9.5 6" />
      <path className="dropdown-chevron-pair" d="m3 6 3-3 3 3M3 10l3 3 3-3" />
    </svg>
  );
}

export function Dropdown<T>({
  open,
  onOpenChange,
  value,
  options,
  onPick,
  label,
  trigger,
  triggerProps,
  testId,
  align = "start",
  className,
  holdFocus = false,
  pressProps,
  role = "listbox",
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  value: T;
  options: readonly DropdownOption<T>[];
  onPick: (value: T) => void;
  /** The list's accessible name. */
  label: string;
  trigger: ReactNode;
  triggerProps?: TriggerProps;
  testId?: string;
  align?: "start" | "end";
  className?: string;
  /** A press leaves focus where it is (an amount field holding the phone's keypad); keys still
   * move it into the list. */
  holdFocus?: boolean;
  /** Given to the trigger and each value (`useKeepsKeypad`'s, with `holdFocus`). */
  pressProps?: { onPointerDown?: (e: { preventDefault: () => void }) => void; onMouseDown?: (e: { preventDefault: () => void }) => void };
  /** `menu`: a list of actions (a "More" button's), with no chosen value and no check. */
  role?: "listbox" | "menu";
}) {
  const menu = role === "menu";
  const id = useId();
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const typed = useRef({ text: "", at: 0 });
  const [place, setPlace] = useState<ReturnType<typeof placement>>({ above: false });
  // A window's list hangs from the side where it fits (side()); a phone's stays where its caller put it.
  const compact = useCompact();
  const [hang, setHang] = useState(align);
  const start = useRef<"chosen" | "last" | "none">("chosen");
  const pressed = useRef(false);
  // Closed by a pick, or because its trigger went away: the list goes at once.
  const atOnce = useRef(false);
  if (open) atOnce.current = false;
  const exit = useClosing(open, compact && !atOnce.current && !root.current?.closest(".sheet")?.querySelector(SECRET_IN_VIEW));

  const changeOpen = useRef(onOpenChange);
  changeOpen.current = onOpenChange;

  const items = () => [...(list.current?.querySelectorAll<HTMLLIElement>('[role="option"], [role="menuitem"]') ?? [])];
  const focus = (el: HTMLElement | null | undefined) => el?.focus({ preventScroll: true });

  const close = () => {
    onOpenChange(false);
    if (!(holdFocus && pressed.current)) focus(button.current);
  };

  /** Closes; focus that was in the list goes back to the trigger rather than to the page. */
  const dismiss = () => {
    const inMenu = !!list.current?.contains(document.activeElement);
    changeOpen.current(false);
    if (inMenu) focus(button.current);
  };

  useLayoutEffect(() => {
    if (!open || !list.current || !button.current) return;
    // One list at a time: one still closing goes as another opens.
    for (const end of [...closingLists]) end();
    typed.current = { text: "", at: 0 };
    const anchor = button.current.getBoundingClientRect();
    setPlace(placement(anchor, clipOf(root.current!), list.current.scrollHeight));
    if (!compact) setHang(side(anchor, inlineClipOf(root.current!), list.current.getBoundingClientRect().width, align, getComputedStyle(root.current!).direction === "rtl"));
    const all = items();
    if (start.current !== "none") focus(start.current === "last" ? all.at(-1) : (all.find((el) => el.getAttribute("aria-selected") === "true") ?? all[0]));
    start.current = "chosen";
  }, [open]);

  // Dismissed, the list is held at its own box, out of the flow of what holds it: a sheet that fits itself to its
  // content (Transfer) sees what main showed, no list. It goes at once, as an open list does, when the window
  // changes size or what it hangs from moves (a scroll, a keypad moving the sheet): hidden in the frame that
  // sees the move, it is never drawn anywhere the open list was not.
  useLayoutEffect(() => {
    const el = list.current;
    if (!el || !exit.closing || !button.current) return;
    const holder = el.offsetParent ?? document.documentElement;
    const where = () => {
      const h = holder.getBoundingClientRect();
      const b = button.current?.getBoundingClientRect();
      return b ? [h.left, h.top, h.right, place.above ? b.top : b.bottom] : null;
    };
    const from = where();
    const at = el.getBoundingClientRect();
    Object.assign(el.style, { position: "fixed", top: `${at.top}px`, left: `${at.left}px`, right: "auto", bottom: "auto", width: `${at.width}px`, height: `${at.height}px`, minWidth: "0", maxWidth: "none", margin: "0" });
    const moved = el.getBoundingClientRect();
    el.style.top = `${2 * at.top - moved.top}px`;
    el.style.left = `${2 * at.left - moved.left}px`;
    const gone = () => exit.end();
    let frame = requestAnimationFrame(function still() {
      const now = where();
      if (!from || !now || now.some((v, k) => Math.abs(v - from[k]) > 0.5)) {
        el.style.visibility = "hidden";
        return gone();
      }
      frame = requestAnimationFrame(still);
    });
    const resized = () => {
      el.style.visibility = "hidden";
      gone();
    };
    window.addEventListener("resize", resized);
    closingLists.add(gone);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("resize", resized);
      closingLists.delete(gone);
      for (const p of ["position", "top", "left", "right", "bottom", "width", "height", "min-width", "max-width", "margin", "visibility"]) el.style.removeProperty(p);
    };
  }, [exit.closing]);

  useBackHandler(open, close);

  useEffect(() => {
    if (!open) return;
    const escape = (e: globalThis.KeyboardEvent) => {
      const at = root.current;
      if (e.isComposing || e.key !== "Escape" || !at || at.closest("[inert]")) return;
      const dialog = e.target instanceof Element ? e.target.closest('[aria-modal="true"]') : null;
      if (dialog && !dialog.contains(at)) return;
      e.preventDefault();
      e.stopPropagation();
      dismiss();
    };
    const outside = (e: Event) => {
      if (!root.current?.contains(e.target as Node)) dismiss();
    };
    // A menu of actions stays open as its page scrolls, as a menu button's does; a list of values
    // closes once its trigger is no longer wholly in view (cut off by its scroller, or under a sticky
    // footer): the list then hangs from nothing the user can see.
    const scrolled = (e: Event) => {
      if (menu || list.current?.contains(e.target as Node) || !root.current || !button.current) return;
      const at = button.current.getBoundingClientRect();
      const clip = clipOf(root.current);
      const hit = document.elementFromPoint(at.left + at.width / 2, at.top + at.height / 2);
      if (at.top < clip.top || at.bottom > clip.bottom || !hit || !button.current.contains(hit)) {
        atOnce.current = true;
        dismiss();
      }
    };
    const resized = () => {
      atOnce.current = true;
      dismiss();
    };
    document.addEventListener("keydown", escape, true);
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("scroll", scrolled, true);
    window.addEventListener("resize", resized);
    return () => {
      document.removeEventListener("keydown", escape, true);
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("scroll", scrolled, true);
      window.removeEventListener("resize", resized);
    };
  }, [open]);

  const pick = (option: DropdownOption<T>) => {
    if (option.disabled) return;
    device.haptic("selection");
    atOnce.current = true;
    close();
    onPick(option.value);
  };

  const onTriggerKey = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (open || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
    e.preventDefault();
    start.current = e.key === "ArrowUp" ? "last" : "chosen";
    pressed.current = false;
    onOpenChange(true);
  };

  const onListKey = (e: KeyboardEvent<HTMLUListElement>) => {
    const all = items();
    const at = all.indexOf(document.activeElement as HTMLLIElement);
    const move = (to: HTMLElement | undefined) => {
      e.preventDefault();
      focus(to);
      to?.scrollIntoView({ block: "nearest", inline: "nearest" });
    };
    switch (e.key) {
      case "ArrowDown":
        return move(all[at < 0 ? 0 : Math.min(at + 1, all.length - 1)]);
      case "ArrowUp":
        return move(all[at < 0 ? all.length - 1 : Math.max(at - 1, 0)]);
      case "Home":
        return move(all[0]);
      case "End":
        return move(all.at(-1));
      case "Tab":
        e.preventDefault();
        return close();
      case "Enter":
      case " ": {
        e.preventDefault();
        const option = options.find((o) => String(o.value) === all[at]?.dataset.value);
        if (option) pick(option);
        return;
      }
    }
    if (e.key.length !== 1 || e.ctrlKey || e.metaKey || e.altKey) return;
    const now = performance.now();
    const t = typed.current;
    t.text = now - t.at > TYPEAHEAD_MS ? e.key.toLowerCase() : t.text + e.key.toLowerCase();
    t.at = now;
    const texts = new Map(options.map((o) => [String(o.value), o.text.toLowerCase()]));
    const from = t.text.length === 1 ? at + 1 : Math.max(at, 0);
    const order = [...all.slice(from), ...all.slice(0, from)];
    const hit = order.find((el) => texts.get(el.dataset.value ?? "")?.startsWith(t.text));
    if (hit) move(hit);
  };

  return (
    <div ref={root} className={className ? `dropdown ${className}` : "dropdown"} data-open={open || undefined}>
      <button
        ref={button}
        type="button"
        {...triggerProps}
        className={triggerProps?.className ? `dropdown-trigger ${triggerProps.className}` : "dropdown-trigger"}
        aria-haspopup={role}
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        {...pressProps}
        onKeyDown={onTriggerKey}
        onClick={(e) => {
          if (open) return dismiss();
          device.haptic("selection");
          pressed.current = e.detail > 0;
          start.current = holdFocus && pressed.current ? "none" : "chosen";
          onOpenChange(true);
        }}
      >
        {trigger}
      </button>
      {exit.shown && (
        <ul
          ref={list}
          id={id}
          role={role}
          aria-label={label}
          className="dropdown-menu"
          data-closing={exit.closing || undefined}
          inert={exit.closing}
          aria-hidden={exit.closing || undefined}
          onAnimationEnd={(e) => exit.closing && e.target === e.currentTarget && exit.end()}
          data-testid={testId}
          data-align={compact ? align : hang}
          data-placement={place.above ? "above" : "below"}
          style={place.maxHeight === undefined ? undefined : { maxHeight: place.maxHeight }}
          onKeyDown={onListKey}
        >
          <li role="none" className="dropdown-rows">
            <ul role="none">
              {options.map((o) => {
                const chosen = !menu && Object.is(o.value, value);
                return (
                  <li
                    key={String(o.value)}
                    role={menu ? "menuitem" : "option"}
                    tabIndex={-1}
                    className="dropdown-option"
                    aria-selected={menu ? undefined : chosen}
                    aria-disabled={o.disabled || undefined}
                    data-value={String(o.value)}
                    data-testid={exit.closing ? undefined : o.testId}
                    {...pressProps}
                    onClick={() => pick(o)}
                  >
                    {!menu && <span className="dropdown-check">{chosen && <CheckIcon />}</span>}
                    {o.icon && <span className="dropdown-option-icon">{o.icon}</span>}
                    <span className="dropdown-option-body">{o.content}</span>
                  </li>
                );
              })}
            </ul>
          </li>
        </ul>
      )}
    </div>
  );
}
