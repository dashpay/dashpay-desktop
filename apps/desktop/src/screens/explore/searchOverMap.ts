// On a phone the map takes the room the keyboard leaves. So while Stores or ATMs is searched its list slides up over
// the map, the field at the top of the page and the matches right under it. The page is only scrolled there: pulled
// down, the map shows where the matches are, and emptied and left, the search gives the map back by itself.

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { keepScrollers, useCompact } from "../../app/layout";

/** A tap that takes the focus from an empty field lands before the page slides back under it. */
const LEAVE_MS = 250;
const SLIDE_MS = 250;

const MAP_HEIGHT = "--explore-map-height";

/** `away`: the list is not shown (a purchase covers it). `sheet` goes on the list's sheet, `onTyping` on its field. */
export function useSearchOverMap(text: string, away = false) {
  const compact = useCompact();
  const sheet = useRef<HTMLDivElement>(null);
  const leaving = useRef(0);
  const slidTo = useRef(0);
  const [typing, setTyping] = useState(false);
  const searching = compact && (typing || text.trim() !== "");
  const onTyping = (on: boolean) => {
    window.clearTimeout(leaving.current);
    if (on) setTyping(true);
    else leaving.current = window.setTimeout(() => setTyping(false), LEAVE_MS);
  };
  useEffect(() => () => window.clearTimeout(leaving.current), []);
  useEffect(() => {
    if (away) setTyping(false);
  }, [away]);

  const slide = (up: boolean) => {
    const el = sheet.current;
    const page = el?.closest<HTMLElement>(".page");
    if (!el || !page) return;
    const pane = el.parentElement!;
    const from = el.getBoundingClientRect().top;
    if (!up) pane.style.removeProperty(MAP_HEIGHT);
    if (!el.classList.contains("explore-sheet")) return;
    if (up) {
      // The map is a share of the window, which the keyboard shortens: it keeps its height while the list covers it.
      const map = el.previousElementSibling;
      if (map && !pane.style.getPropertyValue(MAP_HEIGHT)) pane.style.setProperty(MAP_HEIGHT, `${map.getBoundingClientRect().height}px`);
      page.scrollTop += from - page.getBoundingClientRect().top;
      slidTo.current = page.scrollTop;
    } else if (Math.abs(page.scrollTop - slidTo.current) > 1) {
      // Scrolled since, the list is being read: it stays where it is.
      page.scrollTop += el.getBoundingClientRect().top - from;
      return;
    } else {
      page.scrollTop = 0;
      keepScrollers();
    }
    const by = from - el.getBoundingClientRect().top;
    if (Math.abs(by) < 1 || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    el.animate([{ transform: `translateY(${by}px)` }, { transform: "none" }], { duration: SLIDE_MS, easing: "cubic-bezier(0.2, 0, 0, 1)" });
  };
  useLayoutEffect(() => {
    if (compact && typing) slide(true);
  }, [compact, typing]);
  const searched = useRef(false);
  useLayoutEffect(() => {
    if (searched.current && !searching) slide(false);
    searched.current = searching;
  }, [searching]);
  return { sheet, searching, onTyping };
}
