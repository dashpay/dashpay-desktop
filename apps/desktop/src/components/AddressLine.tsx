import { useLayoutEffect, useRef } from "react";
import { useCompact } from "../app/layout";
import { addressFit } from "../format/addressFit";

const TAIL = 8;
const ELLIPSIS = "…";

/** A hidden line in the page that measures text in another element's font. */
let ruler: HTMLSpanElement | null = null;
export function measureIn(el: HTMLElement): (text: string) => number {
  if (!ruler) {
    ruler = document.createElement("span");
    ruler.setAttribute("aria-hidden", "true");
    Object.assign(ruler.style, { position: "fixed", left: "-10000px", top: "0", visibility: "hidden", whiteSpace: "pre", pointerEvents: "none" });
    document.body.append(ruler);
  }
  const r = ruler;
  const style = getComputedStyle(el);
  for (const k of ["fontFamily", "fontSize", "fontWeight", "fontStyle", "fontStretch", "fontFeatureSettings", "fontVariantNumeric", "fontKerning", "fontVariantLigatures", "letterSpacing"] as const) r.style[k] = style[k];
  return (text) => {
    r.textContent = text;
    return r.getBoundingClientRect().width;
  };
}

/** The longest start of `head` that, with the ellipsis after it, is at most `room` wide as `width`
 * measures it; the whole of `head` when it fits. */
export function headThatFits(head: string, room: number, width: (text: string) => number): string {
  if (width(head) <= room) return head;
  let lo = 0;
  let hi = head.length - 1;
  while (lo < hi) {
    const mid = Math.ceil((lo + hi) / 2);
    if (width(head.slice(0, mid) + ELLIPSIS) <= room) lo = mid;
    else hi = mid - 1;
  }
  return head.slice(0, lo) + ELLIPSIS;
}

/** On a phone, the head's visible text is measured into its box: the ellipsis meets the tail with
 * no gap, in the line's own font, and the head is no wider than what it shows. The head keeps the
 * whole text (what is read and copied); the cut is drawn from `data-cut`. A review (`.confirm`) never cuts:
 * it states who is paid whole (B-31). */
function useMeasuredCut(head: { current: HTMLSpanElement | null }, text: string, on: boolean, ends = false) {
  useLayoutEffect(() => {
    const el = head.current;
    if (!on || !el || (!ends && el.closest(".confirm"))) return;
    let live = true;
    const fit = () => {
      if (!live) return;
      el.style.maxWidth = "";
      const room = el.clientWidth;
      if (el.scrollWidth <= room + 0.5) return void el.removeAttribute("data-cut");
      const width = measureIn(el);
      const cut = headThatFits(text, room + 0.5, width);
      el.setAttribute("data-cut", cut);
      el.style.maxWidth = `${Math.ceil(width(cut))}px`;
    };
    fit();
    // The room is the line's place in its row: every box from the line up to its row is watched, as
    // the head itself is sized to its cut and room can open anywhere between.
    const row = el.closest(".detail-row, .io-row, li, .sheet-body, main");
    const sizes = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(fit);
    for (let at = el.parentElement; at; at = at.parentElement) {
      if (getComputedStyle(at).display !== "contents") sizes?.observe(at);
      if (at === row) break;
    }
    void document.fonts?.ready.then(fit);
    return () => {
      live = false;
      sizes?.disconnect();
      el.style.maxWidth = "";
    };
  }, [head, text, on, ends]);
}

/** An address on one line: whole when it fits, else with its middle elided. Its text is always
 * the whole address; the style truncates the head and keeps the tail. The phone's one helper for
 * every long identifier (an address, a transaction id, raw data). `whole`: never elided, wrapping at
 * any character as a review's does, for a prompt that authorises a payment to it. `ends`: one line even in a
 * review, for an address that only tells a named payee apart (another wallet of this app). */
export function AddressLine({ address, testId, mono = false, whole = false, ends = false }: { address: string; testId?: string; mono?: boolean; whole?: boolean; ends?: boolean }) {
  const cut = Math.max(0, address.length - TAIL);
  const head = useRef<HTMLSpanElement>(null);
  useMeasuredCut(head, address.slice(0, cut), useCompact() && !whole, ends);
  const classes = ["address-line", "verbatim", ...(mono ? ["mono"] : []), ...(whole ? ["is-whole"] : []), ...(ends ? ["is-ends"] : [])].join(" ");
  return (
    <span className={classes} style={addressFit(address)} title={address} data-testid={testId}>
      <span ref={head} className="address-line-head">
        {address.slice(0, cut)}
      </span>
      <span className="address-line-tail">{address.slice(cut)}</span>
    </span>
  );
}
