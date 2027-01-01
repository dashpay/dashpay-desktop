import { expect, type Page } from "@playwright/test";
import { CONTACT, enterHeld, type Pending, prepared, USERNAME } from "./sendAnyPlace";
import { PAYEE } from "./wallet";

export const SOURCES = ["core", "shielded", "platform"] as const;
type Source = (typeof SOURCES)[number] | "auto";

/** A moment at which Send's form chooses a balance by itself: once what it waits for is there (`event`), or once the
 * three seconds are over in which it waits for Shielded's status (`late`). */
export interface Moment {
  name: string;
  state: Pending;
  enter?: (page: Page) => Promise<unknown>;
  /** Shielded can pay from the start. */
  ready?: true;
  event: "found" | "ready" | "empty" | "scanned" | "late";
}

const enter = (text: string) => (page: Page) => page.getByTestId("pay-address").fill(text);
const withAmount = async (page: Page) => {
  await enter(PAYEE)(page);
  await page.getByTestId("pay-amount").fill("0.0125");
};

export const MOMENTS: Moment[] = [
  { name: "a username is found while Shielded is bound", state: "isn't bound yet", enter: enterHeld, event: "found" },
  { name: "a username is found while Shielded scans", state: "is in its first scan", enter: enterHeld, event: "found" },
  { name: "a contact's username is found while Shielded is bound", state: "isn't bound yet", enter: (page) => enterHeld(page, CONTACT), event: "found" },
  { name: "Shielded gets ready with nobody entered", state: "is in its first scan", event: "ready" },
  { name: "Shielded gets ready for an address", state: "is in its first scan", enter: enter(PAYEE), event: "ready" },
  { name: "Shielded gets ready for an address with an amount", state: "is in its first scan", enter: withAmount, event: "ready" },
  { name: "the wallet's own scan ends for an address with an amount", state: "waits for the wallet's own scan", enter: withAmount, event: "scanned" },
  { name: "Shielded gets ready for a username", state: "isn't bound yet", enter: enter(USERNAME), event: "ready" },
  { name: "Shielded turns out empty with nobody entered", state: "isn't bound yet", event: "empty" },
  { name: "Shielded turns out empty for a username", state: "isn't bound yet", enter: enter(USERNAME), event: "empty" },
  { name: "Shielded has no answer for three seconds, to an address", state: "isn't read yet", enter: enter(PAYEE), event: "late" },
  { name: "Shielded has no answer for three seconds, to a contact", state: "isn't read yet", enter: enter(CONTACT), event: "late" },
];

/** For the way back to "Any balance", once the Dash wallet was picked. */
export const BACK: Moment[] = [
  { name: "a username is found", state: "isn't bound yet", ready: true, enter: enterHeld, event: "found" },
  { name: "Shielded gets ready for an address", state: "is in its first scan", enter: enter(PAYEE), event: "ready" },
  { name: "Shielded gets ready for a username", state: "isn't bound yet", enter: enter(USERNAME), event: "ready" },
];

/** When the balance is picked: as the event comes, or as the form first changes for it, and so many turns of the
 * browser's queue later. The form chooses after it has changed, so these lie before, between and after its own steps. */
const INSTANTS = [["event", 0], ["event", 2], ["change", 0], ["change", 1], ["change", 2]] as const;

/** Picks `source` in each of those instants, in a form opened anew by `open`, and expects it to stay picked. `list`: brings
 * the balances up once somebody is entered. */
export async function expectPickStays(page: Page, { state, enter, event, ready }: Moment, source: Source, open: (state: Pending) => Promise<unknown>, list?: () => Promise<unknown>) {
  for (const [from, turns] of INSTANTS) {
    if (event === "late" && from === "event") continue;
    await open(state);
    if (ready) {
      await prepared(page, state);
      await expect(page.getByTestId("pay-from-auto-balance")).toHaveText(/^6\.2/);
    }
    if (source === "auto") {
      await page.getByTestId("pay-from-core").click();
      await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
    }
    // The three seconds run from the start: the watch is set before the address, however long a slow machine takes for it.
    if (event !== "late") {
      await enter?.(page);
      await list?.();
      await page.waitForTimeout(400);
    }
    await page.evaluate(({ event, source, from, turns }) => {
      const f = window.__dwFixture!;
      const w = window as unknown as { __find: () => void; __picked: "" | "yes" | "off" };
      w.__picked = "";
      const pick = (left: number) => {
        if (left === 0) {
          const radio = document.querySelector<HTMLInputElement>(`[data-testid="pay-from-${source}"] input`)!;
          w.__picked = radio.disabled ? "off" : "yes";
          return radio.click();
        }
        const next = new MessageChannel();
        next.port1.onmessage = () => pick(left - 1);
        next.port2.postMessage(null);
      };
      if (from === "change") {
        const seen = new MutationObserver(() => {
          seen.disconnect();
          pick(turns);
        });
        // With no event of its own, the moment shows as the form's own choice.
        if (event === "late") seen.observe(document.querySelector('[data-testid="pay-from"]')!, { attributes: true, attributeFilter: ["data-source"] });
        else seen.observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
      }
      if (event === "found") w.__find();
      else if (event === "scanned") {
        delete f.world.wallets[0].scanHeight;
        f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
      } else if (event !== "late") {
        Object.assign(f.world.pending.shielded!, { account: "bound", ready: true, scanning: false, ...(event === "empty" && { balance: "0" }) });
        f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } });
      }
      if (from === "event") pick(turns);
    }, { event, source, from, turns });
    if (event === "late") await enter?.(page);
    const picked = () => page.evaluate(() => (window as unknown as { __picked: string }).__picked);
    await expect.poll(picked, { timeout: 8_000 }).not.toBe("");
    await page.waitForTimeout(400);
    // "Any balance" is off until Shielded can pay: pressed before, the Dash wallet stays.
    const stays = source === "auto" && (await picked()) === "off" ? "core" : source;
    await expect(page.getByTestId("pay-from"), `${turns} turns after the ${from}`).toHaveAttribute("data-source", stays);
  }
}
