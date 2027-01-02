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

/** What is held becomes `withheld` while a finger is on its way to `id`: the press lands where it was aimed, as soon as what
 * it says is drawn. Returns how far `id` moved, and what the press reached. */
export async function pressAsHeldChanges(page: Page, id: string, withheld: number) {
  return page.evaluate(async ({ id, withheld }) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const box = () => document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
    const before = box();
    const at = { x: before.left + before.width / 2, y: before.top + before.height / 2 };
    const drawn = () => document.body.innerText.match(/held/g)?.length ?? 0;
    const was = drawn();
    w.summary = { ...w.summary, balances: { ...w.summary.balances!, withheld } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
    const until = performance.now() + 10_000;
    while (drawn() === was && performance.now() < until) await new Promise(requestAnimationFrame);
    const target = document.elementFromPoint(at.x, at.y)!;
    const clicks: string[] = [];
    const heard = (e: Event) => void clicks.push((e.target as Element).closest("[data-testid]")?.getAttribute("data-testid") ?? "");
    document.addEventListener("click", heard);
    const init = { bubbles: true, cancelable: true, composed: true, clientX: at.x, clientY: at.y, pointerId: 1, isPrimary: true, button: 0 };
    target.dispatchEvent(new PointerEvent("pointerdown", init));
    target.dispatchEvent(new PointerEvent("pointerup", init));
    target.dispatchEvent(new MouseEvent("click", { ...init, detail: 1 }));
    document.removeEventListener("click", heard);
    return { moved: Math.round(box().top - before.top), reached: clicks };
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
      el.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true }));
      el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 }));
      document.removeEventListener("click", heard);
      return clicked;
    }, id);
    expect(reached).toBe(true);
  }).toPass({ timeout: 5_000 });
}
