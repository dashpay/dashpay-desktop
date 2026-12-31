import { expect, type Page } from "@playwright/test";
import { IDENTITY } from "../src/fixture/dashpay";
import { fixtureUrl } from "./helpers";
import { dashWalletHolds } from "./sendFunds";

export const USERNAME = `dashpay://user?id=${IDENTITY.mallory}&username=mallory`;

export const CONTACT = `dashpay://user?id=${IDENTITY.bob}&username=bob`;

/** What Shielded says while the app still prepares it. */
export const PENDING = ["isn't read yet", "isn't bound yet", "waits for its first scan", "is in its first scan", "waits for the wallet's own scan"] as const;
export type Pending = (typeof PENDING)[number];
/** The payment is left to the wallet then: Shielded's balance is read, or may still turn out to pay. */
export const LEFT: readonly Pending[] = ["isn't read yet", "isn't bound yet", "waits for the wallet's own scan"];
const SAYS: Partial<Record<Pending, object>> = { "isn't bound yet": { account: "binding", ready: false }, "waits for its first scan": { scanning: false, ready: false }, "is in its first scan": { scanning: true, ready: false } };

export const shielded = (page: Page, set: object) => page.evaluate((set) => {
  const f = window.__dwFixture!;
  // Closed is what its read says then, not that it fails.
  if ("closed" in set) f.fail("shielded_status", null);
  Object.assign(f.world.pending.shielded!, set);
  f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
}, set);

/** The wallet's own scan is behind the network's tip, or has reached it. */
const walletScan = (page: Page, behind: boolean) => page.evaluate((behind) => {
  const f = window.__dwFixture!;
  if (behind) f.world.wallets[0].scanHeight = f.world.sync.tipHeight! - 5_000;
  else delete f.world.wallets[0].scanHeight;
  f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
}, behind);

/** Send, opened while Shielded is still being prepared. */
export async function openPending(page: Page, state: Pending, extra = "", openSend = async () => page.getByTestId("shortcut-send").click(), start = async (options: string) => {
  await page.goto(fixtureUrl("dashpay-registered", "light", options));
  await page.getByTestId("shortcut-send").waitFor();
}, says: object = {}, pastWait = true) {
  await start(`${state === "isn't read yet" ? "&hold=shielded_status" : ""}${extra}`);
  await dashWalletHolds(page, 500_000_000);
  if (SAYS[state]) await shielded(page, { ...SAYS[state], ...says });
  if (state === "waits for the wallet's own scan") await walletScan(page, true);
  await openSend();
  // Until it is known what Shielded says of itself, only an address or a contact brings the Dash wallet. A balance it
  // has read is waited for.
  await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", LEFT.includes(state) && !extra.includes("fail=") ? "auto" : "core");
  // Past the three seconds after which the form goes on without an answer.
  if (state === "isn't read yet" && pastWait) await page.waitForTimeout(3_600);
}

/** Shielded is ready, with its balance, or with none. */
export async function prepared(page: Page, state: Pending, holds = true, says: object = {}) {
  const now = { account: "bound", ready: true, scanning: false, ...(holds ? {} : { balance: "0" }), ...says };
  await shielded(page, now);
  if (state === "waits for the wallet's own scan") await walletScan(page, false);
  if (state === "isn't read yet") await page.evaluate(() => window.__dwFixture!.release("shielded_status"));
}

/** The username is entered, and found once what this returns is called. */
export async function enterHeld(page: Page, who = USERNAME): Promise<() => Promise<void>> {
  await page.evaluate(() => void ((window as unknown as { __find: () => void }).__find = window.__dwFixture!.hold("dashpay_verify_scanned", undefined, true)));
  await page.getByTestId("pay-address").fill(who);
  return () => page.evaluate(() => (window as unknown as { __find: () => void }).__find());
}

/** Notes in every frame which balances From lists, and where. */
export const watchRows = (page: Page) => page.evaluate(() => {
  const w = window as unknown as { __rows: string[] };
  w.__rows = [];
  const look = () => {
    const now = [...document.querySelectorAll(".pay-from-row")].map((r) => `${r.getAttribute("data-testid")} ${Math.round(r.getBoundingClientRect().x)} ${Math.round(r.getBoundingClientRect().y)}`).join(", ");
    if (now !== w.__rows.at(-1)) w.__rows.push(now);
    requestAnimationFrame(look);
  };
  look();
});
export const rowsSeen = (page: Page) => page.evaluate(() => (window as unknown as { __rows: string[] }).__rows);
