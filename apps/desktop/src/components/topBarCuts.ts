import { useLayoutEffect, useState } from "react";

/** Whether the phone's top bar, one line, cuts `title`. The bar sets its title's width, not the text,
 * so this is known before the first paint. Once the bar shows `title`, it is read from the layout
 * (`scrollWidth` past `clientWidth`). Until then, an estimate from the bar's font. It is read again
 * when that width changes, when the bar's text changes and when fonts finish loading. What it decides
 * changes only the screen under the bar, never the bar, so it cannot loop. */
export function useTopBarCuts(title: string, active: boolean): boolean {
  const [cut, setCut] = useState(false);
  useLayoutEffect(() => {
    const bar = active ? document.querySelector<HTMLElement>(".compact-topbar-title") : null;
    if (!bar || title === "") {
      setCut(false);
      return;
    }
    const pen = document.createElement("canvas").getContext("2d");
    let room = -1;
    let live = true;
    const measure = (force: boolean) => {
      if (!live || (!force && bar.clientWidth === room)) return;
      room = bar.clientWidth;
      if (bar.textContent === title) return setCut(bar.scrollWidth > room);
      if (!pen) return setCut(false);
      const look = getComputedStyle(bar);
      pen.font = `${look.fontStyle} ${look.fontWeight} ${look.fontSize} ${look.fontFamily}`;
      const spacing = (parseFloat(look.letterSpacing) || 0) * title.length;
      // Within a px of the room counts as cut: a second whole name rather than none.
      setCut(pen.measureText(title).width + spacing > room - 1);
    };
    measure(true);
    const sized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => measure(false));
    sized?.observe(bar);
    // The bar's own title only: its text, set by the page once it opens.
    const named = new MutationObserver(() => measure(true));
    named.observe(bar, { childList: true, characterData: true, subtree: true });
    // A web font arriving changes the text's width, not the bar's.
    const fonts = document.fonts;
    const loaded = () => measure(true);
    fonts?.addEventListener("loadingdone", loaded);
    void fonts?.ready.then(loaded);
    return () => {
      live = false;
      sized?.disconnect();
      named.disconnect();
      fonts?.removeEventListener("loadingdone", loaded);
    };
  }, [title, active]);
  return cut;
}
