import { expect, type Page } from "@playwright/test";
import { fontsReady } from "./helpers";

/** What Home says is held in the Dash wallet of the `pending-unproven` fixture. */
export const HELD = "0.7499";

/** Sets Main's balance buckets, as the engine's event does. */
export async function setCore(page: Page, over: Record<string, number>) {
  await page.waitForFunction(() => !!window.__dwFixture);
  await page.evaluate((over) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    w.summary = { ...w.summary, balances: { ...w.summary.balances!, ...over } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
  }, over);
}

/** DW_HELD_SHOTS=<dir>: writes the state there. */
export async function shot(page: Page, name: string) {
  const dir = process.env.DW_HELD_SHOTS;
  if (!dir) return;
  await fontsReady(page);
  await page.screenshot({ path: `${dir}/${name}.png` });
}

/** Where each of `ids` is; one that is not there is `null`. */
export const placesOf = (page: Page, ids: readonly string[]) =>
  page.evaluate((ids) => Object.fromEntries(ids.map((id) => {
    const box = document.querySelector(`[data-testid="${id}"]`)?.getBoundingClientRect();
    return [id, box ? [Math.round(box.top), Math.round(box.bottom)] : null];
  })), ids);

/** What is held becomes `withheld`, and `id` is pressed as soon as that is drawn and has moved it, where it is then: a
 * finger that was on its way to something else there. Returns how far it moved, and what the press reached. */
export async function pressAsHeldChanges(page: Page, id: string, withheld: number) {
  return page.evaluate(async ({ id, withheld }) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const box = () => document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
    const frame = () => new Promise(requestAnimationFrame);
    const before = box().top;
    const drawn = () => document.body.innerText.match(/held/g)?.length ?? 0;
    const was = drawn();
    w.summary = { ...w.summary, balances: { ...w.summary.balances!, withheld } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
    const until = performance.now() + 10_000;
    while (drawn() === was && performance.now() < until) await frame();
    // A phone's sheet fits itself to the words a frame or two later.
    const settles = performance.now() + 200;
    while (Math.abs(box().top - before) < 2 && performance.now() < settles) await frame();
    const at = box();
    const target = document.elementFromPoint(at.left + at.width / 2, at.top + at.height / 2)!;
    const reached: string[] = [];
    const heard = (e: Event) => void reached.push((e.target as Element).closest("[data-testid]")?.getAttribute("data-testid") ?? "");
    document.addEventListener("click", heard);
    const init = { bubbles: true, cancelable: true, composed: true, pointerId: 1, isPrimary: true, button: 0 };
    target.dispatchEvent(new PointerEvent("pointerdown", init));
    target.dispatchEvent(new PointerEvent("pointerup", init));
    target.dispatchEvent(new MouseEvent("click", { ...init, detail: 1 }));
    document.removeEventListener("click", heard);
    return { moved: Math.round(at.top - before), reached };
  }, { id, withheld });
}

/** Once nothing moves any more, `id` takes a press again. */
export async function takesPresses(page: Page, id: string) {
  await expect(async () => {
    const reached = await page.evaluate((id) => {
      let clicked = false;
      const el = document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
      const heard = () => void (clicked = true);
      document.addEventListener("click", heard, { once: true });
      for (const type of ["pointerdown", "pointerup"]) el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1 }));
      el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 }));
      document.removeEventListener("click", heard);
      return clicked;
    }, id);
    expect(reached).toBe(true);
  }).toPass({ timeout: 5_000 });
}

/** A block takes `duffs` of what the Dash wallet can send and holds it: its first coin loses them to a held one. */
export const holdsMore = (page: Page, duffs: number) =>
  page.evaluate((duffs) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const coin = w.coins.find((c) => c.spendable && c.confirmations > 0 && !c.coinjoinDenominated && c.amount > 2 * duffs)!;
    w.coins = [...w.coins.map((c) => (c === coin ? { ...c, amount: c.amount - duffs } : c)), { ...coin, outpoint: { txid: "f7".repeat(32), vout: 0 }, amount: duffs, confirmations: 0, blockHeight: null, instantLocked: false, chainLocked: false, isChange: true, reserved: true, spendable: false, excluded: "pendingUnproven" }];
    const b = w.summary.balances!;
    w.summary = { ...w.summary, balances: { ...b, confirmed: b.confirmed - duffs, total: b.total - duffs, withheld: b.withheld + duffs } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
  }, duffs);
