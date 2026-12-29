import { useLayoutEffect, type RefObject } from "react";

const FONT = ["fontFamily", "fontSize", "fontWeight", "fontStyle", "fontStretch", "fontFeatureSettings", "fontKerning", "letterSpacing"] as const;

let ruler: HTMLSpanElement | null = null;
function widthOf(text: string, style: CSSStyleDeclaration): number {
  if (!ruler) {
    ruler = document.createElement("span");
    ruler.setAttribute("aria-hidden", "true");
    Object.assign(ruler.style, { position: "fixed", left: "-10000px", top: "0", visibility: "hidden", whiteSpace: "pre", pointerEvents: "none" });
    document.body.append(ruler);
  }
  for (const k of FONT) ruler.style[k] = style[k];
  ruler.textContent = text;
  return ruler.getBoundingClientRect().width;
}

/** On a phone, an input's placeholder is never cut: past its room its type scales down to fit
 * (`--placeholder-size`), before the frame is painted: as the input lays out, as its box changes and as fonts load. */
export function usePlaceholderFit(input: RefObject<HTMLInputElement | null>, placeholder: string, on: boolean) {
  useLayoutEffect(() => {
    const el = input.current;
    if (!on || !el) return;
    const fit = () => {
      el.style.removeProperty("--placeholder-size");
      if (!el.placeholder) return;
      const style = getComputedStyle(el, "::placeholder");
      const box = getComputedStyle(el);
      const room = el.clientWidth - parseFloat(box.paddingLeft) - parseFloat(box.paddingRight);
      const width = widthOf(el.placeholder, style);
      // A pixel to spare: a glyph's width does not scale exactly with its size.
      if (room > 0 && width > room) el.style.setProperty("--placeholder-size", `${Math.floor(((parseFloat(style.fontSize) * (room - 1)) / width) * 10) / 10}px`);
    };
    fit();
    const sizes = new ResizeObserver(fit);
    sizes.observe(el);
    document.fonts?.addEventListener("loadingdone", fit);
    return () => {
      sizes.disconnect();
      document.fonts?.removeEventListener("loadingdone", fit);
      el.style.removeProperty("--placeholder-size");
    };
  }, [input, placeholder, on]);
}
