import type { Page } from "@playwright/test";

// The two-step payment and Home-notice states the round-2 pending shots walk, phone and desktop:
// DW_ROUTE_SHOTS=<dir> writes them; DW_ROUTE_BEFORE=1 walks the build before (no route row there).

export const OUT = process.env.DW_ROUTE_SHOTS;
export const BEFORE = !!process.env.DW_ROUTE_BEFORE;

export interface RouteShot {
  name: string;
  scenario: string;
  act?: (page: Page, before: boolean) => Promise<void>;
}

const tapRoute = async (page: Page, before: boolean) => {
  if (before) return;
  await page.locator('[data-txid="route:route-1"]').first().click();
  await page.getByTestId("route-sheet").waitFor();
};

const dashSheet = async (page: Page) => {
  await page.getByTestId("breakdown-core").or(page.getByTestId("hero-pending")).first().click();
  await page.getByTestId("balance-info-sheet").waitFor();
};

export const ROUTE_SHOTS: RouteShot[] = [
  { name: "01-home-ready", scenario: "two-step-ready" },
  { name: "02-route-sheet", scenario: "two-step-ready", act: tapRoute },
  { name: "03-dash-sheet-finish", scenario: "two-step-ready", act: dashSheet },
  { name: "04-home-moving-auto", scenario: "two-step-moving-auto" },
  { name: "05-home-refused", scenario: "two-step-auto-refused" },
  { name: "06-home-not-moved", scenario: "two-step-not-moved-unknown" },
  { name: "07-home-dropped", scenario: "dropped-one" },
  { name: "08-home-dropped-several", scenario: "dropped-several" },
];
