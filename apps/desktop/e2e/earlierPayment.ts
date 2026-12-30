import { expect, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";

// An earlier payment from the Dash wallet to a person's Shielded address, with no result, and Send filled for them again:
// what a window (earlier-payment.spec.ts), a phone (mobile/earlier-payment.spec.ts) and every language's fit open.

export const EARLIER = "c0ffee05".repeat(8);
export type EarlierWorld = { used?: boolean; said?: { arrived: boolean; at: number }; as?: "warn" | "syncing" | "unchecked"; look?: "arrived" | "unchecked"; more?: number; /** The status does not list it. */ unlisted?: boolean; /** They receive somewhere else now. */ moved?: boolean };

/** Gives the open `dashpay-registered` wallet that payment, to mallory's Shielded address; the address. */
export async function seedEarlier(page: Page, { used = false, said, as, look, more = 0, unlisted = false, moved = false }: EarlierWorld = {}): Promise<string> {
  return page.evaluate(
    ({ identity, x, used, said, as, look, more, unlisted, moved }) => {
      const f = window.__dwFixture!;
      const now = f.world.dashpay.tips![identity].shielded!;
      const recipient = moved ? "tdash1z" + "r".repeat(76) : now;
      const s = f.world.pending.shielded!;
      const one = (txid: string) => ({ txid, duffs: 50_010_000, proved: true, consumptionUnknown: true, ...(used && { used }), ...(said && { said }), recipient, paymentPlan: `resume:${txid}:${recipient}:50010000`, recipientUser: { identity, username: "mallory", displayName: null, avatarUrl: null } });
      s.pendingShields = [one(x), ...Array.from({ length: more }, (_, i) => one(`${i}`.repeat(64)))];
      if (as) s.earlier = Object.fromEntries(s.pendingShields.map((p) => [p.txid, as]));
      s.look = look;
      if (unlisted) s.unlisted = [x];
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
      return now;
    },
    { identity: IDENTITY.mallory, x: EARLIER, used, said, as, look, more, unlisted, moved },
  );
}

export type EarlierBalance = "shielded" | "core" | "platform";

/** Send, filled for them from `balance`: by username, or by `address`. */
export async function sendAgain(page: Page, balance: EarlierBalance, address: string | null) {
  const phone = (await page.locator("html").getAttribute("data-layout")) === "compact";
  if (phone) {
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
  } else await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(address ?? `dashpay://user?id=${IDENTITY.mallory}&username=mallory`);
  if (address) await expect(page.getByTestId("pay-address-form")).toContainText("This is a Shielded address.");
  else await expect(page.getByTestId("pay-recipient-note")).toBeVisible();
  if (!phone) {
    await page.getByTestId(`pay-from-${balance}`).getByRole("radio").check();
    return page.getByTestId("pay-amount").fill("0.01");
  }
  const name = { core: "Dash wallet", shielded: "Shielded balance", platform: "Platform balance" }[balance];
  const from = page.getByTestId("pay-from-fold");
  // Tapping the one already chosen leaves its sheet open.
  if (!(await from.textContent())!.includes(name)) {
    await from.tap();
    const sheet = page.getByTestId("pay-from-fold-sheet");
    await sheet.getByText(name, { exact: true }).first().tap();
    await expect(sheet).toHaveCount(0);
  }
  await page.getByTestId("pay-amount").tap();
  for (const k of ["0", "point", "0", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
}

const press = async (page: Page, id: string) => {
  const button = page.getByTestId(id);
  await expect(button).toBeEnabled({ timeout: 15_000 });
  await ((await page.evaluate(() => navigator.maxTouchPoints > 0)) ? button.tap() : button.click());
};
const asks = (world: EarlierWorld, toAddress = false) => async (page: Page) => {
  const address = await seedEarlier(page, world);
  await sendAgain(page, "shielded", toAddress ? address : null);
  await page.getByTestId("earlier-text").waitFor();
};
const warns = (world: EarlierWorld, toAddress = false) => async (page: Page) => {
  const address = await seedEarlier(page, world);
  await sendAgain(page, "shielded", toAddress ? address : null);
  await press(page, "pay-continue");
  await page.getByTestId("earlier-warning-text").waitFor();
};

/** Each thing Send says of it, in `dashpay-registered`. */
export const EARLIER_STATES: Record<string, (page: Page) => Promise<void>> = {
  "earlier-ask": asks({ used: true }),
  "earlier-ask-address": asks({ used: true }, true),
  "earlier-not-checked": async (page) => {
    await asks({ used: true, look: "unchecked" })(page);
    await press(page, "earlier-not-arrived");
    await expect(page.getByTestId("earlier-answer-status")).not.toBeEmpty();
    await expect(page.getByTestId("earlier-not-arrived")).toBeEnabled();
  },
  "earlier-shown": async (page) => {
    await asks({ used: true, look: "arrived" })(page);
    await press(page, "earlier-not-arrived");
    await page.getByTestId("earlier-shown").waitFor();
  },
  "earlier-finish": asks({}),
  "earlier-syncing": asks({ as: "syncing" }),
  "earlier-unchecked": asks({ as: "unchecked" }),
  "sheet-earlier-warning": warns({ as: "warn" }),
  "sheet-earlier-warning-address": warns({}, true),
  "sheet-earlier-warning-several": warns({ as: "warn", more: 2 }),
  "sheet-earlier-warning-several-address": warns({ more: 2 }, true),
};

/** In `shielded-payment-unconfirmed`: that payment's details, once the user said that it did not arrive. */
export async function saidNotArrived(page: Page) {
  await page.getByTestId("earlier-not-arrived").waitFor();
  // Tapped while its sheet still slides in, the button is scrolled to, and what stands above it slips under the title.
  await page.getByTestId("tx-detail").evaluate((sheet) => Promise.all(sheet.getAnimations().map((a) => a.finished.catch(() => undefined))));
  await press(page, "earlier-not-arrived");
  await page.getByTestId("tx-detail-said").waitFor();
}
