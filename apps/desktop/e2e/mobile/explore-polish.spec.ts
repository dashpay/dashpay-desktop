import { expect, test, type Page } from "./base";
import { stubMapTiles } from "../helpers";
import { fromMore, openPhone } from "./phone";

// Stores: every divider in a list ends at the row's trailing edge, a gift card's star or not; a place whose
// provider data says its suite twice ("Ste 2036 Ste 2036") reads it once.

async function stores(page: Page, theme: "light" | "dark" = "light") {
  await stubMapTiles(page);
  await openPhone(page, "funded", theme, "&network=mainnet");
  await fromMore(page, "explore-spend");
  await page.getByTestId("explore-location").tap();
  await page.getByTestId("explore-place-input").fill("New");
  await page.getByTestId("explore-place-results").getByRole("button", { name: "New York, New York" }).tap();
  await expect(page.getByTestId("explore-merchant-row").first()).toBeVisible();
}

test("every divider in the Stores list is inset alike and runs to the trailing edge", async ({ page }) => {
  await stores(page);
  for (const scope of ["Nearby", "Online", "All"]) {
    await page.locator(".explore-scope").getByText(scope, { exact: true }).tap();
    await page.waitForTimeout(300);
    const edges = await page.evaluate(() =>
      [...document.querySelectorAll(".explore-list > li + li")].map((li) => {
        const list = li.parentElement!.getBoundingClientRect();
        const s = getComputedStyle(li, "::before");
        const box = li.getBoundingClientRect();
        return { start: Math.round(box.left + parseFloat(s.insetInlineStart || s.left) - list.left), end: Math.round(list.right - (box.right - parseFloat(s.insetInlineEnd || s.right))), star: li.classList.contains("has-star"), h: s.height };
      }),
    );
    expect(edges.length, scope).toBeGreaterThan(1);
    expect(edges.some((e) => e.star), scope).toBe(true);
    expect(new Set(edges.map((e) => `${e.start}/${e.end}/${e.h}`)).size, scope).toBe(1);
    expect(edges[0].end, scope).toBe(0);
  }
});

test("a place whose provider says its suite twice reads it once", async ({ page }) => {
  await stores(page);
  await page.locator(".explore-scope").getByText("All", { exact: true }).tap();
  await page.locator('[data-testid="explore-merchant-row"]', { hasText: "Hudson Market" }).tap();
  const places = page.getByTestId("gift-purchase-pane").getByTestId("explore-locations");
  await expect(places).toContainText("1600 Market St Ste 2036");
  await expect(places).not.toContainText("Ste 2036 Ste 2036");
});
