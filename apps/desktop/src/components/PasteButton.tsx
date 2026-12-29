// Paste beside a field. On iOS 16+ the system's own Paste button (UIPasteControl) lies exactly over this
// one: one tap pastes with no "Allow Paste" prompt, and the text comes back as the shell event `pasted`.
// Elsewhere, and where the system button can't show, this button reads the clipboard itself.
// Both are the clipboard glyph alone: in its icon form the system button takes this one's colours and corner
// radius, while its word forms draw a fixed square tint. A window, with no system button, adds the word.
import { useEffect, useLayoutEffect, useRef, useState, type ButtonHTMLAttributes } from "react";
import { useBackend } from "../api/queries";
import type { PastePlace } from "../api/generated/types";
import { device } from "../app/device";

type Props = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "onClick" | "onPaste" | "type" | "children"> & {
  /** The clipboard's text, trimmed: `""` when it held none, `null` when it could not be read. */
  onText(text: string | null): void;
  /** A press began (a click on this button, however it came, or a tap on the system button over it):
   * the text that answers it follows in `onText`, unless a newer press or an unmount drops it. */
  onPress?(): void;
  /** Its name ("Paste"): read out, and shown beside the glyph in a window. */
  label: string;
  /** The system button empties the clipboard after its paste (a recovery phrase): the web view
   * refuses `writeText` without a tap in the page. */
  clearAfter?: boolean;
};

/** Which clipboard answers a Paste button takes: only the newest press's, and only while the button
 * is mounted. A read the OS answers late (after a permission prompt, a slow clipboard) must not fill a
 * field that is gone, or overwrite what a later press brought. */
export function pressAnswers() {
  let newest = 0;
  let mounted = true;
  return {
    /** A press: the returned function runs `take` only if this press is still the one that counts. */
    press(): (take: () => void) => void {
      const n = ++newest;
      return (take) => {
        if (mounted && n === newest) take();
      };
    },
    mount: () => void (mounted = true),
    unmount: () => void (mounted = false),
  };
}

const STILL_FRAMES = 6;
const MOTION_ENDS = ["transitionend", "transitioncancel", "animationend", "animationcancel"] as const;

/** The one renderer button the system Paste button covers now: its `pasted` is this button's. */
let owner: symbol | null = null;

type Rgba = [r: number, g: number, b: number, a: number];

const alphaOf = (part: string | undefined) => (part === undefined ? 1 : part.endsWith("%") ? Number(part.slice(0, -1)) / 100 : Number(part));

/** A computed CSS colour as 0–255 channels and an alpha: the `rgb`/`rgba` forms, and WebKit's `color(srgb …)` for a
 * `color-mix()`; `null` for anything else. */
function channels(color: string): Rgba | null {
  const c = color.trim();
  const rgb = /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:\s*[,/]\s*([\d.]+%?))?\s*\)$/.exec(c);
  if (rgb) return [+rgb[1], +rgb[2], +rgb[3], alphaOf(rgb[4])];
  const srgb = /^color\(srgb\s+([\d.]+)\s+([\d.]+)\s+([\d.]+)(?:\s*\/\s*([\d.]+%?))?\s*\)$/.exec(c);
  if (srgb) return [+srgb[1] * 255, +srgb[2] * 255, +srgb[3] * 255, alphaOf(srgb[4])];
  return null;
}

const hex = ([r, g, b, a]: Rgba) => {
  const byte = (n: number) => Math.round(Math.min(255, Math.max(0, n))).toString(16).padStart(2, "0");
  return `#${byte(r)}${byte(g)}${byte(b)}${a < 1 ? byte(a * 255) : ""}`;
};

/** A computed CSS colour as eight hex digits with alpha (six when opaque); `undefined` for a transparent one (the system's own then). */
export function cssHex(color: string): string | undefined {
  const c = channels(color);
  return c && c[3] > 0 ? hex(c) : undefined;
}

type Painted = { parentElement: Painted | null };

/** What is painted where a button stands: its own fill laid over each ancestor's down to the first opaque one,
 * as one opaque colour. The system Paste button has no "see-through": left without a colour it fills itself
 * with the system's blue. `undefined` when nothing on the way paints. */
export function paintedUnder<E extends Painted>(el: E | null, read: (el: E) => string): string | undefined {
  const layers: Rgba[] = [];
  for (let at: E | null = el; at; at = at.parentElement as E | null) {
    const c = channels(read(at));
    if (!c || c[3] === 0) continue;
    layers.push(c);
    if (c[3] >= 1) break;
  }
  if (layers.length === 0 || layers[layers.length - 1][3] < 1) return layers.length ? hex(layers[0]) : undefined;
  const [r, g, b] = layers.reduceRight<[number, number, number]>(
    (under, [lr, lg, lb, la]) => [lr * la + under[0] * (1 - la), lg * la + under[1] * (1 - la), lb * la + under[2] * (1 - la)],
    [0, 0, 0],
  );
  return hex([r, g, b, 1]);
}

/** The button's box in the web view's own coordinates (the visual viewport's: the page scrolled for the
 * keyboard moves it) when it can be tapped: wholly on screen, not under a sheet or a header, not inert, not
 * zoomed. */
export function tappableBox(el: HTMLButtonElement): Pick<PastePlace, "x" | "y" | "width" | "height"> | null {
  if (!el.isConnected || el.disabled || el.closest("[inert]")) return null;
  const r = el.getBoundingClientRect();
  if (r.width === 0 || r.height === 0) return null;
  const view = window.visualViewport;
  if (view && view.scale !== 1) return null;
  const left = view?.offsetLeft ?? 0;
  const top = view?.offsetTop ?? 0;
  const width = view?.width ?? window.innerWidth;
  const height = view?.height ?? window.innerHeight;
  if (r.top < top || r.left < left || r.bottom > top + height || r.right > left + width) return null;
  // Its centre and the middle of each edge are its own (a rounded corner hits its parent): nothing (a sheet, a
  // sticky header) lies over any part of it.
  const inset = 2;
  const [midX, midY] = [r.left + r.width / 2, r.top + r.height / 2];
  const points = [[midX, midY], [r.left + inset, midY], [r.right - inset, midY], [midX, r.top + inset], [midX, r.bottom - inset]];
  for (const [x, y] of points) {
    const hit = document.elementFromPoint(x, y);
    if (!hit || !el.contains(hit)) return null;
  }
  return { x: r.left - left, y: r.top - top, width: r.width, height: r.height };
}

export function PasteButton({ onText, onPress, label, clearAfter, disabled, className, ...rest }: Props) {
  const ref = useRef<HTMLButtonElement>(null);
  const b = useBackend();
  const latest = useRef(onText);
  latest.current = onText;
  const pressed = useRef(onPress);
  pressed.current = onPress;
  // A tap on the system button counts as a press, and its text is taken only as that press's answer.
  const tapped = useRef<{ id: number; answer: (take: () => void) => void } | null>(null);
  const [answers] = useState(pressAnswers);
  // In the commit that removes the button, not after it: an answer arriving in between must not land.
  useLayoutEffect(() => {
    answers.mount();
    return () => answers.unmount();
  }, [answers]);
  const system = device.info.capabilities.pasteButton === true;
  // Offered only when the clipboard holds text (asked without reading it, so no prompt).
  const [hasText, setHasText] = useState(true);
  const off = !!disabled || !hasText;

  useEffect(() => {
    if (!system) return;
    let live = true;
    const hint = () => void device.pasteHint().then((h) => live && setHasText(h !== false));
    hint();
    const stop = b.onShellEvent((e) => {
      if (e.kind === "presence" && e.state === "front") hint();
    });
    // A copy or cut in the page, or a return to the window, offers Paste again.
    document.addEventListener("copy", hint);
    document.addEventListener("cut", hint);
    window.addEventListener("focus", hint);
    return () => {
      live = false;
      void stop.then((f) => f());
      document.removeEventListener("copy", hint);
      document.removeEventListener("cut", hint);
      window.removeEventListener("focus", hint);
    };
  }, [system, b]);

  useEffect(() => {
    if (!system) return;
    const me = Symbol("paste");
    let placed = "";
    let frame = 0;
    // The system button could not show (before iOS 16): this button reads the clipboard itself from then on.
    let unsupported = false;
    let everShown = false;
    // A slide or a sheet's motion raises no event while it runs: followed frame by frame until the box
    // has held still for a few frames (one still frame can be a stall mid-motion), for two seconds at most.
    let seen = "";
    let still = 0;
    let following = 0;
    const place = () => {
      frame = 0;
      const el = ref.current;
      const box = el && !off ? tappableBox(el) : null;
      const now = JSON.stringify(box);
      still = now === seen ? still + 1 : 0;
      seen = now;
      if (!unsupported && still < STILL_FRAMES && following < 120) {
        following++;
        frame = requestAnimationFrame(place);
      } else following = still = 0;
      if (box === null || unsupported) {
        if (owner === me && placed !== "") void device.placePaste(null);
        if (owner === me) {
          owner = null;
          tapped.current = null;
        }
        placed = "";
        return;
      }
      const style = getComputedStyle(el!);
      const at: PastePlace = { ...box, background: paintedUnder<Element>(el, (e) => getComputedStyle(e).backgroundColor), foreground: cssHex(style.color), radius: parseFloat(style.borderTopLeftRadius) || 0, mode: "icon", ...(clearAfter ? { clear: true } : {}) };
      const key = JSON.stringify(at);
      if (owner === me && key === placed) return;
      owner = me;
      placed = key;
      void device.placePaste(at).then((shown) => {
        if (shown) {
          everShown = true;
          return;
        }
        if (placed !== key) return;
        placed = "";
        unsupported = true;
        // A failed call may have left an earlier placement standing: take it away.
        if (everShown && owner === me) void device.placePaste(null);
        if (owner === me) owner = null;
      });
    };
    const soon = () => {
      still = 0;
      if (!frame) frame = requestAnimationFrame(place);
    };
    const stop = b.onShellEvent((e) => {
      if (e.kind === "pasteBegan" && owner === me) {
        pressed.current?.();
        tapped.current = { id: e.id, answer: answers.press() };
      } else if (e.kind === "pasted" && owner === me) {
        const text = e.text.trim();
        const tap = tapped.current;
        if (e.id === undefined) latest.current(text);
        else if (tap?.id === e.id) {
          tapped.current = null;
          tap.answer(() => latest.current(text));
        }
      }
      // The shell takes the button away when the app goes to the background (`away`, not `covered`): placed
      // again in front.
      else if (e.kind === "presence") {
        if (e.state === "away") placed = "";
        if (e.state === "front") soon();
      }
    });
    const resized = new ResizeObserver(soon);
    if (ref.current) resized.observe(ref.current);
    const mounted = new MutationObserver(soon);
    mounted.observe(document.body, { childList: true, subtree: true });
    const view = window.visualViewport;
    window.addEventListener("scroll", soon, true);
    window.addEventListener("resize", soon);
    view?.addEventListener("resize", soon);
    view?.addEventListener("scroll", soon);
    // A slide cut short (its `data-nav` cleared before it ends) jumps into place with only a cancel.
    for (const type of MOTION_ENDS) document.addEventListener(type, soon, true);
    document.addEventListener("click", soon, true);
    soon();
    return () => {
      cancelAnimationFrame(frame);
      void stop.then((f) => f());
      resized.disconnect();
      mounted.disconnect();
      window.removeEventListener("scroll", soon, true);
      window.removeEventListener("resize", soon);
      view?.removeEventListener("resize", soon);
      view?.removeEventListener("scroll", soon);
      for (const type of MOTION_ENDS) document.removeEventListener(type, soon, true);
      document.removeEventListener("click", soon, true);
      tapped.current = null;
      if (owner === me) {
        owner = null;
        if (placed !== "") void device.placePaste(null);
      }
    };
  }, [system, clearAfter, off, b, answers]);

  return (
    <button {...rest} ref={ref} type="button" className={className ? `paste-button ${className}` : "paste-button"} aria-label={label} disabled={off} onClick={() => {
        pressed.current?.();
        const answer = answers.press();
        void device.readClipboard().then((text) => answer(() => latest.current(text)));
      }}>
      <svg className="paste-glyph" viewBox="0 0 24 24" aria-hidden="true">
        <rect x="6.5" y="2.5" width="6" height="3.5" rx="1" />
        <path d="M6.5 4.25H5A1.75 1.75 0 0 0 3.25 6v11.5A1.75 1.75 0 0 0 5 19.25h5.25M12.5 4.25H14A1.75 1.75 0 0 1 15.75 6v2.25" />
        <path d="M12 8.25h4.75l4 4v7.25a1.75 1.75 0 0 1-1.75 1.75H12a1.75 1.75 0 0 1-1.75-1.75V10A1.75 1.75 0 0 1 12 8.25Z" />
        <path d="M16.75 8.25v4h4" />
      </svg>
      <span className="paste-word" aria-hidden="true">
        {label}
      </span>
    </button>
  );
}
