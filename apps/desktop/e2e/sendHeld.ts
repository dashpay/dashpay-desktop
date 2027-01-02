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
 * finger that was on its way to something else there. Returns how far it moved, and what the press reached. A machine that
 * stalls in between would press after the moment that is guarded: then it changes back and begins again. */
export async function pressAsHeldChanges(page: Page, id: string, withheld: number) {
  return page.evaluate(async ({ id, withheld }) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const box = () => document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
    const frame = () => new Promise(requestAnimationFrame);
    const drawn = () => document.body.innerText.match(/held/g)?.length ?? 0;
    const set = (duffs: number) => {
      w.summary = { ...w.summary, balances: { ...w.summary.balances!, withheld: duffs } };
      f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
    };
    const was = w.summary.balances!.withheld;
    for (let tries = 1; ; tries++) {
      // A sheet that still slides in moves by itself.
      await Promise.all(document.getAnimations().filter((a) => a.effect?.getComputedTiming().endTime !== Infinity).map((a) => a.finished.catch(() => undefined)));
      const [before, said] = [box().top, drawn()];
      // Told before the browser draws again.
      const changed = new Promise<void>((done) => {
        const watch = new MutationObserver(() => void (drawn() !== said && (watch.disconnect(), done())));
        watch.observe(document.body, { childList: true, subtree: true, characterData: true });
      });
      set(withheld);
      await Promise.race([changed, new Promise((done) => setTimeout(done, 10_000))]);
      const since = performance.now();
      // A phone's sheet fits itself to the words a frame or two later.
      while (Math.abs(box().top - before) < 2 && performance.now() - since < 200) await frame();
      if (performance.now() - since > 400 && tries < 5) {
        set(was);
        await new Promise((done) => setTimeout(done, 1_500));
        continue;
      }
      const at = box();
      // Where it was not before: at the edge it moved towards.
      const [x, y] = [at.left + at.width / 2, at.top > before ? at.bottom - 2 : at.top + 2];
      const target = document.elementFromPoint(x, y)!;
      const reached: string[] = [];
      const heard = (e: Event) => void reached.push((e.target as Element).closest("[data-testid]")?.getAttribute("data-testid") ?? "");
      document.addEventListener("click", heard);
      const init = { bubbles: true, cancelable: true, composed: true, pointerId: 1, isPrimary: true, button: 0, clientX: x, clientY: y };
      target.dispatchEvent(new PointerEvent("pointerdown", init));
      target.dispatchEvent(new PointerEvent("pointerup", init));
      target.dispatchEvent(new MouseEvent("click", { ...init, detail: 1 }));
      document.removeEventListener("click", heard);
      return { moved: Math.round(at.top - before), reached };
    }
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

/** The held amount changes again and again for `ms`, each time moving `id`, which a finger presses each time. Returns when,
 * from the first change on, the last press was swallowed, and how many counted. */
export const pressesThroughChanges = (page: Page, id: string, ms: number) =>
  page.evaluate(async ({ id, ms }) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const el = () => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
    let [swallowed, counted, moves] = [0, 0, 0];
    const start = performance.now();
    for (let turn = 0; performance.now() - start < ms; turn++) {
      const before = el()?.getBoundingClientRect().top;
      w.summary = { ...w.summary, balances: { ...w.summary.balances!, withheld: turn % 2 ? 0 : 74_999_774 } };
      f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
      await new Promise((done) => setTimeout(done, 120));
      const target = el();
      if (!target) continue;
      const at = target.getBoundingClientRect();
      if (before !== undefined && Math.abs(at.top - before) >= 2) moves++;
      let reached = false;
      // Heard, and kept from doing anything: the next turn finds the screen as it is.
      const heard = (e: Event) => {
        reached = true;
        e.preventDefault();
        e.stopImmediatePropagation();
      };
      target.addEventListener("click", heard, { capture: true, once: true });
      // At the edge it moved towards, where it was not before.
      const init = { bubbles: true, cancelable: true, composed: true, pointerId: 1, isPrimary: true, button: 0, clientX: at.left + at.width / 2, clientY: before !== undefined && at.top > before ? at.bottom - 2 : at.top + 2 };
      for (const type of ["pointerdown", "pointerup"]) target.dispatchEvent(new PointerEvent(type, init));
      target.dispatchEvent(new MouseEvent("click", { ...init, detail: 1 }));
      target.removeEventListener("click", heard, true);
      if (reached) counted++;
      else swallowed = Math.round(performance.now() - start);
    }
    return { swallowed, counted, moves };
  }, { id, ms });

/** Changes what is held, and presses `id` as a key and a screen reader do, without a finger. Returns which of them reached it. */
export const pressWithoutFinger = (page: Page, id: string, withheld: number) =>
  page.evaluate(async ({ id, withheld }) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const el = () => document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!;
    const before = el().getBoundingClientRect().top;
    w.summary = { ...w.summary, balances: { ...w.summary.balances!, withheld } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
    await new Promise((done) => setTimeout(done, 120));
    const target = el();
    // Heard, and kept from doing anything: the second press finds the screen as it is.
    const reaches = (press: () => void) => {
      let reached = false;
      const heard = (e: Event) => {
        reached = true;
        e.preventDefault();
        e.stopImmediatePropagation();
      };
      target.addEventListener("click", heard, { capture: true, once: true });
      press();
      target.removeEventListener("click", heard, true);
      return reached;
    };
    return {
      moved: Math.abs(target.getBoundingClientRect().top - before) >= 2,
      key: reaches(() => target.click()),
      reader: reaches(() => void target.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, detail: 1 }))),
    };
  }, { id, withheld });

/** Opens Send with `id`, and a finger presses every control there is, frame by frame: for `ms`, and for 20 frames with the
 * form there however long they take. Returns in how many of those it pressed, and the controls that did not get theirs. */
export const pressesAsSendOpens = (page: Page, id: string, ms: number) =>
  page.evaluate(async ({ id, ms }) => {
    const hold = (e: Event) => {
      e.preventDefault();
      e.stopImmediatePropagation();
    };
    const lost = new Set<string>();
    let frames = 0;
    document.querySelector<HTMLElement>(`[data-testid="${id}"]`)!.click();
    for (const start = performance.now(); performance.now() - start < ms || (frames < 20 && performance.now() - start < 20_000); await new Promise(requestAnimationFrame)) {
      const controls = document.querySelectorAll<HTMLElement>(".pay-form button");
      if (controls.length > 0) frames++;
      for (const el of controls) {
        let reached = false;
        const heard = (e: Event) => {
          reached = true;
          hold(e);
        };
        const at = el.getBoundingClientRect();
        const init = { bubbles: true, cancelable: true, composed: true, pointerId: 1, isPrimary: true, button: 0, clientX: at.left + at.width / 2, clientY: at.top + at.height / 2 };
        for (const type of ["pointerdown", "pointerup"]) el.addEventListener(type, hold, { capture: true, once: true });
        el.addEventListener("click", heard, { capture: true, once: true });
        for (const type of ["pointerdown", "pointerup"]) el.dispatchEvent(new PointerEvent(type, init));
        el.dispatchEvent(new MouseEvent("click", { ...init, detail: 1 }));
        for (const type of ["pointerdown", "pointerup"]) el.removeEventListener(type, hold, true);
        el.removeEventListener("click", heard, true);
        if (!reached) lost.add(el.dataset.testid ?? el.textContent ?? "");
      }
    }
    return { frames, lost: [...lost] };
  }, { id, ms });

/** What is held becomes `withheld`, which grows From's row on a phone. A finger comes down just then where Options began,
 * and one on From where it was already. Returns what each was on, and whether it got through. */
export const tapsAsFromGrows = (page: Page, withheld: number) =>
  page.evaluate(async (withheld) => {
    const f = window.__dwFixture!;
    const w = f.world.wallets[0];
    const from = () => document.querySelector(`[data-testid="pay-from-fold"]`)!.getBoundingClientRect();
    const before = from();
    // Told before the browser draws again: a machine that stalls then would tap after the moment that is guarded.
    const grown = new Promise<void>((done) => {
      const watch = new MutationObserver(() => void (from().bottom - before.bottom >= 2 && (watch.disconnect(), done())));
      watch.observe(document.body, { childList: true, subtree: true, characterData: true });
    });
    w.summary = { ...w.summary, balances: { ...w.summary.balances!, withheld } };
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: w.summary.walletId, balances: w.summary.balances });
    await Promise.race([grown, new Promise((done) => setTimeout(done, 10_000))]);
    const tap = (y: number) => {
      const x = before.left + before.width / 2;
      const target = document.elementFromPoint(x, y)!;
      let reached = false;
      // Heard, and kept from doing anything: the second one finds the screen as it is.
      const heard = (e: Event) => {
        reached = true;
        e.preventDefault();
        e.stopImmediatePropagation();
      };
      target.addEventListener("click", heard, { capture: true, once: true });
      const init = { bubbles: true, cancelable: true, composed: true, pointerId: 1, isPrimary: true, button: 0, clientX: x, clientY: y };
      for (const type of ["pointerdown", "pointerup"]) target.dispatchEvent(new PointerEvent(type, init));
      target.dispatchEvent(new MouseEvent("click", { ...init, detail: 1 }));
      target.removeEventListener("click", heard, true);
      return { on: target.closest("[data-testid]:is(button, a)")?.getAttribute("data-testid") ?? "", reached };
    };
    return { grew: from().bottom - before.bottom >= 8 && Math.abs(from().top - before.top) < 2, strip: tap(before.bottom + 5), itself: tap(before.top + before.height / 2) };
  }, withheld);
