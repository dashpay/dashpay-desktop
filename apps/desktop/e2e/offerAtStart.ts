import type { Page } from "@playwright/test";

type Seen = { tops: number[]; cards: string[] };

/** In every frame from the page's start: where History is in its column, and which DashPay rows are drawn. */
export const watch = (page: Page) =>
  page.addInitScript(() => {
    const seen: Seen = { tops: [], cards: [] };
    (window as unknown as { __offer: Seen }).__offer = seen;
    const note = <T,>(list: T[], now: T) => void (list.at(-1) !== now && list.push(now));
    const look = () => {
      const history = document.querySelector('[data-testid="history-header"]');
      if (history?.checkVisibility({ visibilityProperty: true })) {
        note(seen.tops, Math.round(history.getBoundingClientRect().top - history.closest(".page-column")!.getBoundingClientRect().top));
        note(seen.cards, ["dashpay-card", "home-join-row", "home-looking-row"].filter((id) => document.querySelector(`[data-testid="${id}"]`)?.checkVisibility()).join(" "));
      }
      requestAnimationFrame(look);
    };
    requestAnimationFrame(look);
  });
export const seen = (page: Page) => page.evaluate(() => (window as unknown as { __offer: Seen }).__offer);
