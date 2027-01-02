import { useCallback, useLayoutEffect, useRef, type ReactNode } from "react";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { ARM_MS } from "./arm";
import { holdEnterRepeat } from "./sheet";

/** Whether a sheet's foot can be pinned here: in a computer's window. */
export function usePinsFeet(): boolean {
  return !useCompact() && !device.info.mobile;
}

/** How far `body` scrolls to show all that stands above `foot`: to its end (and what its size was rounded by), or until
 * what follows the foot. */
function endOf(foot: HTMLElement, body: HTMLElement): number {
  const next = foot.nextElementSibling;
  return next ? body.scrollTop + next.getBoundingClientRect().top - body.getBoundingClientRect().bottom : body.scrollHeight - body.clientHeight + 1;
}

/** Whether something is behind `foot`. */
const covers = (foot: HTMLElement, body: HTMLElement) => body.scrollTop < endOf(foot, body) - 2;

/** Whether `at`, something in `body`, stands above `foot`. */
const isAbove = (foot: HTMLElement, body: HTMLElement, at: Element | null) =>
  !!at && body.contains(at) && !foot.contains(at) && !!(foot.compareDocumentPosition(at) & Node.DOCUMENT_POSITION_PRECEDING);

/** A field text is typed into, not a choice. */
const isTyped = (at: Element | null) => at instanceof HTMLTextAreaElement || (at instanceof HTMLInputElement && !["checkbox", "radio"].includes(at.type));

/** Keeps `foot`, the last part of a sheet's body (a passphrase and the actions), in view in a window, whatever the
 * sheet's length: what is above scrolls behind it (`.pinned-foot`). A sheet too long for the window opens at its end,
 * its last figures and warnings right above the foot, with what is above fading out under the title; it stays there as
 * a line comes or the window changes its size, until the user scrolls. Left to the browser, the field's focus chose the
 * place. A sheet that begins with a choice opens at its `top`, and shows its end once the foot's field is focused, and
 * again as it is filled and when a line comes after that, so nobody confirms past a warning they have not seen. What
 * is typed above the foot keeps its place as the sheet changes under it: then the end is shown once the field is left, or
 * instead of the confirming button's press. A phone lays its sheets out itself, and a tablet's, whose field takes no
 * focus, open at their top: nothing is pinned there, and this says so. */
export function usePinnedFoot(foot: () => HTMLElement | null, wanted = true, opens: "end" | "top" = "end"): boolean {
  const pinned = usePinsFeet() && wanted;
  const find = useRef(foot);
  find.current = foot;
  const atEnd = useRef(opens === "end");
  const size = useRef("");
  const top = useRef(0);
  const end = useRef(0);
  /** Something above was typed after the foot's field was filled, and the sheet's end has not been in view since. */
  const unseen = useRef(false);
  const place = useCallback(() => {
    const el = find.current();
    const body = el?.closest<HTMLElement>(".sheet-body");
    if (!el || !body) return;
    // At the end, what comes is followed; a choice made before the passphrase keeps its place as the sheet grows under it.
    const follows = opens === "end" || atEnd.current || el.contains(document.activeElement);
    // A scroll of the user's is told a moment after it happened: one away from where this left it is theirs, up, or down
    // to where the end was.
    if (body.scrollTop < top.current - 1 && covers(el, body)) atEnd.current = false;
    else if (body.scrollTop > top.current + 1 && body.scrollTop >= end.current - 2) atEnd.current = follows;
    const filled = opens === "top" && !!el.querySelector("input")?.value;
    const now = `${body.clientHeight} ${body.scrollHeight} ${filled}`;
    const typing = opens === "top" && isTyped(document.activeElement) && isAbove(el, body, document.activeElement);
    if (now !== size.current && typing) unseen.current ||= filled;
    else if (now !== size.current && (atEnd.current || filled)) body.scrollTop = Math.max(body.scrollTop, endOf(el, body));
    size.current = now;
    const over = covers(el, body);
    if (!over) unseen.current = false;
    atEnd.current = !over && follows;
    el.toggleAttribute("data-over", over);
    body.toggleAttribute("data-above", body.scrollTop > 1);
    top.current = body.scrollTop;
    end.current = endOf(el, body);
  }, [opens]);
  useLayoutEffect(() => {
    const el = find.current();
    // Read now: once the foot is out of the sheet, it no longer leads to the body.
    const body = el?.closest<HTMLElement>(".sheet-body");
    if (!pinned || !el || !body) return;
    el.classList.add("pinned-foot");
    const sizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(place);
    const watch = () => {
      sizes?.disconnect();
      sizes?.observe(body);
      for (const part of body.children) sizes?.observe(part);
    };
    watch();
    const added = typeof MutationObserver === "undefined" ? null : new MutationObserver(watch);
    added?.observe(body, { childList: true });
    body.addEventListener("scroll", place, { passive: true });
    const show = () => {
      body.scrollTop = endOf(el, body);
      unseen.current = false;
    };
    // The browser brings what takes the focus into the body's view, which can be behind the foot.
    const reveal = ({ target }: FocusEvent) => {
      if (!(target instanceof HTMLElement)) return;
      if (el.contains(target)) {
        if (unseen.current || (opens === "top" && target instanceof HTMLInputElement)) show();
        return;
      }
      // What follows the foot is never behind it.
      if (el.compareDocumentPosition(target) & Node.DOCUMENT_POSITION_FOLLOWING) return;
      requestAnimationFrame(() => {
        const under = target.getBoundingClientRect().bottom - el.getBoundingClientRect().top;
        if (under > 0 && el.classList.contains("pinned-foot")) body.scrollTop += under;
      });
    };
    body.addEventListener("focusin", reveal);
    const typed = ({ target }: Event) => {
      if (opens === "top" && target instanceof Element && isAbove(el, body, target) && el.querySelector("input")?.value) unseen.current = true;
    };
    // A press moves the focus, and with it the sheet, before its click: what was unseen is read as it begins.
    let pressed = false;
    let stopped = -ARM_MS;
    const press = () => void (pressed = unseen.current && covers(el, body));
    const confirm = (e: MouseEvent) => {
      // The rest of a double click, or of a doubled Enter, is still that press.
      const past = (e.detail > 0 && pressed) || (unseen.current && covers(el, body)) || performance.now() - stopped < ARM_MS;
      pressed = false;
      // The confirming button is a footer's last one.
      if (!past || !(e.target instanceof Element) || e.target.closest("button") !== [...el.querySelectorAll("button")].at(-1)) return;
      e.preventDefault();
      e.stopPropagation();
      if (performance.now() - stopped >= ARM_MS) stopped = performance.now();
      if (e.detail === 0) holdEnterRepeat();
      el.querySelector("input")?.focus();
      show();
    };
    const leave = ({ target }: Event) => {
      const control = target instanceof Element ? target.closest("label, input, textarea, button, summary, a") : null;
      if (unseen.current && !isAbove(el, body, control) && !isAbove(el, body, document.activeElement)) show();
    };
    body.addEventListener("input", typed);
    body.addEventListener("click", leave);
    el.addEventListener("pointerdown", press, true);
    el.addEventListener("click", confirm, true);
    return () => {
      added?.disconnect();
      sizes?.disconnect();
      body.removeEventListener("scroll", place);
      body.removeEventListener("focusin", reveal);
      body.removeEventListener("input", typed);
      body.removeEventListener("click", leave);
      el.removeEventListener("pointerdown", press, true);
      el.removeEventListener("click", confirm, true);
      atEnd.current = opens === "end";
      size.current = "";
      top.current = 0;
      end.current = 0;
      unseen.current = false;
      el.classList.remove("pinned-foot");
      el.removeAttribute("data-over");
      body.removeAttribute("data-above");
    };
  }, [pinned, place, opens]);
  useLayoutEffect(() => {
    if (pinned) place();
  });
  return pinned;
}

/** The passphrase and the actions that end a sheet, pinned where a sheet's foot is (`usePinnedFoot`); elsewhere they
 * are the sheet's own, as if this were not here. */
export function PinnedFoot({ wanted, opens, children }: { wanted?: boolean; opens?: "end" | "top"; children: ReactNode }) {
  const foot = useRef<HTMLDivElement>(null);
  const here = usePinsFeet();
  usePinnedFoot(() => foot.current, wanted, opens);
  // The same element pinned or not: the focus stays when `wanted` is known only after the sheet has opened.
  return here ? <div ref={foot} className="sheet-foot">{children}</div> : <>{children}</>;
}

/** What a focused field draws around itself, in px. */
const FOCUS_RING = 4;

/** Brings `part` of a form out from behind `row`, its buttons that stay in view. The browser leaves it there, as it counts
 * it as in view. */
function showAbove(row: HTMLElement, part: Element | undefined) {
  const body = row.closest(".sheet-body");
  if (!part || !body?.contains(part) || row.contains(part) || getComputedStyle(row).position !== "sticky") return;
  const under = part.getBoundingClientRect().bottom + FOCUS_RING - row.getBoundingClientRect().top;
  if (under > 0) body.scrollTop += Math.ceil(under);
}

/** The buttons of a form step that only goes on to its review (Cancel and Continue), in view in a low window while the
 * form scrolls behind them (`.is-staying`, app.css). Never a step that approves or sends: its button would stand ready
 * beside warnings nobody has scrolled to. What takes the focus, a field that a choice brings and a problem that comes
 * up are brought out from behind them. */
export function StayingActions({ className, children }: { className?: string; children: ReactNode }) {
  const row = useRef<HTMLDivElement>(null);
  const said = useRef("");
  const fields = useRef<Set<Element> | null>(null);
  const staying = usePinsFeet();
  useLayoutEffect(() => {
    const el = row.current;
    const form = el?.parentElement;
    if (!staying || !el || !form) return;
    const problems = [...form.querySelectorAll<HTMLElement>(":scope > .form-problem")].filter((p) => p.textContent);
    const now = problems.map((p) => p.textContent).join("\n");
    const there = new Set(form.querySelectorAll("input, textarea, select"));
    const before = fields.current;
    if (before) showAbove(el, [...there].findLast((field) => !before.has(field)));
    if (now !== said.current) showAbove(el, problems.at(-1));
    said.current = now;
    fields.current = there;
  });
  useLayoutEffect(() => {
    const el = row.current;
    const body = el?.closest<HTMLElement>(".sheet-body");
    if (!staying || !el || !body) return;
    const focused = ({ target }: FocusEvent) => void requestAnimationFrame(() => target instanceof Element && showAbove(el, target));
    body.addEventListener("focusin", focused);
    // A window made lower pins the buttons over what was in view: the field in use, else what the form says is wrong.
    const resized = () => {
      const form = el.parentElement!;
      const at = document.activeElement;
      const problem = [...form.querySelectorAll(":scope > .form-problem")].findLast((p) => p.textContent);
      showAbove(el, at && form.contains(at) && !el.contains(at) ? at : problem);
    };
    const size = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(resized);
    size?.observe(body);
    return () => {
      body.removeEventListener("focusin", focused);
      size?.disconnect();
    };
  }, [staying]);
  return (
    <div ref={row} className={`sheet-actions${staying ? " is-staying" : ""}${className ? ` ${className}` : ""}`}>
      {children}
    </div>
  );
}
