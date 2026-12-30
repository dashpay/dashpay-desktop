import { expect, type Page, type test as Test } from "@playwright/test";
import type { AppError } from "../src/api/generated/commands";
import { SIGN_HOST, SIGN_LINKS } from "../src/fixture/sign";
import { CONNECT_HOST, CONNECT_LINKS } from "./connect";
import { fixtureUrl, type Theme } from "./helpers";
import { leaveAndReturn, openPhone } from "./mobile/phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./mobile/pin";

// A sign-in or signing link opened before the app can verify Platform's answers, in a window and on
// phones: it waits for the network and shows the request by itself.

const LINKS = {
  connect: { kind: "appConnect", links: CONNECT_LINKS, returnsTo: CONNECT_HOST, read: "app_connect_sheet", retry: "connect-load-retry" },
  sign: { kind: "appSign", links: SIGN_LINKS, returnsTo: SIGN_HOST, read: "app_sign_sheet", retry: "sign-retry-load" },
} as const;
export type Link = keyof typeof LINKS;

/** The network's headers and masternode list, without which no answer of Platform can be verified. */
export const networkReady = (page: Page, ready: boolean) =>
  page.evaluate((done) => {
    const f = window.__dwFixture!;
    const sync = f.world.sync;
    f.world.sync = { ...sync, caughtUp: done, activePhase: done ? null : "masternodes", phases: sync.phases.map((p) => (p.phase === "headers" ? p : { ...p, done })) };
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  }, ready);

export const failRead = (page: Page, link: Link, code: AppError["code"] | null) =>
  page.evaluate(({ read, code }) => window.__dwFixture!.fail(read, code === null ? null : { code, message: code, data: null }), { read: LINKS[link].read, code });

export async function openLink(page: Page, link: Link, phone: "ios" | "android" | null, ready: boolean, outcome: "ok" | "stale" = "ok", theme: Theme = "light") {
  if (phone) await openPhone(page, "dashpay-registered", theme, "", phone);
  else await page.goto(fixtureUrl("dashpay-registered", theme));
  await page.getByTestId("hero-amount").waitFor();
  await networkReady(page, ready);
  await failRead(page, link, ready ? "platform.timeout" : "platform.context_unavailable");
  const { kind, links, returnsTo } = LINKS[link];
  await page.evaluate((r) => window.__dwFixture!.deliverLinks([r]), { kind, linkId: links[outcome], returnsTo } as const);
  await page.getByTestId(`${link}-sheet`).waitFor();
}

export function linkWaits(test: typeof Test, phone: boolean) {
  const os = () => (phone ? (test.info().project.name.startsWith("android") ? "android" : "ios") : null);
  const waits = (page: Page, link: Link) => expect(page.getByTestId(`${link}-loading`)).toHaveText("Waiting for the Dash network");
  const shows = (page: Page, link: Link) => expect(page.getByTestId(`${link}-body`)).toHaveAttribute("data-phase", "sheet");

  for (const link of ["connect", "sign"] as const) {
    test(`a ${link} link waits for the network, then shows the request by itself`, async ({ page }) => {
      await openLink(page, link, os(), false);
      await waits(page, link);
      await failRead(page, link, null);
      await networkReady(page, true);
      await shows(page, link);
    });

    test(`a ${link} link whose check fails can be tried again`, async ({ page }) => {
      await openLink(page, link, os(), true);
      const retry = page.getByTestId(LINKS[link].retry);
      await expect(retry).toHaveText("Try again");
      await expect(page.getByTestId(`${link}-return`)).toHaveCount(0);
      await retry.click();
      await expect(retry).toBeVisible();
      await failRead(page, link, null);
      await retry.click();
      await shows(page, link);
    });

    test(`a ${link} link that expires while it waits ends, with no new try`, async ({ page }) => {
      await openLink(page, link, os(), false, "stale");
      await waits(page, link);
      await failRead(page, link, null);
      await networkReady(page, true);
      await expect(page.getByTestId(`${link}-refusal`)).toContainText("expired");
      await expect(page.getByTestId(LINKS[link].retry)).toHaveCount(0);
    });

    test(`a ${link} link that waits is still there after a lock`, async ({ page }) => {
      await openLink(page, link, os(), false);
      await waits(page, link);
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
      await page.getByTestId("lock-screen").waitFor();
      if (phone) {
        await leaveAndReturn(page);
        await enterPin(page, "lock-pin", FIXTURE_PIN_DIGITS);
      } else {
        await page.getByTestId("lock-field").fill("demo");
        await page.getByTestId("lock-field").press("Enter");
      }
      await page.getByTestId("lock-screen").waitFor({ state: "detached" });
      await waits(page, link);
      await failRead(page, link, null);
      await networkReady(page, true);
      await shows(page, link);
    });
  }
}
