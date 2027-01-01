import type { Page } from "@playwright/test";

type Seen = { tops: number[]; cards: string[] };

/** From the page's start on, in every frame and between them: where History is in its column, and which DashPay rows are drawn. */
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
    };
    const frame = () => (look(), requestAnimationFrame(frame));
    requestAnimationFrame(frame);
    // WebKit draws no frame while nothing changes.
    setInterval(look, 50);
  });
export const seen = (page: Page) => page.evaluate(() => (window as unknown as { __offer: Seen }).__offer);
