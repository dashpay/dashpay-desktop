import { armed, oneCoinJoinCoin } from "../helpers";
import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Transfer's Max on a phone (#2515): Max reads as on only while the field holds the current maximum for the route and
// its source's balance. When the balance or the route changes, or the amount is edited (even back to the same
// digits), the amount stays as it is and Max is off; Max again fills the new maximum and is on. What Continue asks for
// is then the figure in the field, from every source: never the whole new balance. From the Dash wallet and
// Platform, Max is on exactly while Continue would ask for the whole source.
test.slow();

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
type Pool = "core" | "shielded" | "platform";
const ROUTES: [Pool, Pool][] = [
  ["core", "shielded"],
  ["core", "platform"],
  ["shielded", "core"],
  ["shielded", "platform"],
  ["platform", "shielded"],
];

async function open(page: Page, project: string, { scenario = "funded", extra = "", discreet = false } = {}) {
  await openPhone(page, scenario, "light", extra, os(project));
  if (discreet) await page.getByTestId("compact-discreet").tap();
  // Every command and what it carries, from here on.
  await page.evaluate(() => {
    const w = window as unknown as { __sent: [string, unknown][]; __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> } };
    w.__sent = [];
    const ipc = w.__TAURI_INTERNALS__;
    const invoke = ipc.invoke.bind(ipc);
    ipc.invoke = (c, a, o) => {
      w.__sent.push([c, JSON.parse(JSON.stringify(a ?? null))]);
      return invoke(c, a, o);
    };
  });
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
}

async function route(page: Page, from: Pool, to: Pool) {
  for (const [end, pool] of [["from", from], ["to", to]] as const) {
    await page.getByTestId(`transfer-${end}`).tap();
    await page.getByTestId(`transfer-picker-${pool}`).tap();
    await settle(page);
  }
  await expect(page.getByTestId("transfer-max")).toBeEnabled({ timeout: 15_000 });
}

const max = (page: Page) => page.getByTestId("transfer-max");
const field = (page: Page) => page.getByTestId("transfer-amount");

async function takeMax(page: Page) {
  await max(page).tap();
  await expect(max(page)).toHaveAttribute("aria-pressed", "true", { timeout: 15_000 });
  const value = await field(page).inputValue();
  expect(value).toMatch(/\d/);
  return value;
}

const figure = (text: string) => Number(text.replace(/[^\d.]/g, ""));

/** The source's balance grows by 0.5 Dash, as a payment arriving would (`grow`), or falls to about half (`fall`). */
async function grow(page: Page, pool: Pool, by: "grow" | "fall" = "grow") {
  await page.evaluate(([pool, by]) => {
    const f = window.__dwFixture!;
    const network = f.world.launch.network.dirName;
    const wallet = f.world.wallets[0];
    const walletId = wallet.summary.walletId;
    if (pool === "core") {
      const c = wallet.coins[0];
      if (by === "grow") wallet.coins.push({ ...c, outpoint: { ...c.outpoint, vout: 77 }, amount: 50_000_000, spendable: true, confirmations: 10 });
      else wallet.coins = wallet.coins.filter((_, i) => i % 2 === 0);
      f.emit({ kind: "balances", network, walletId, balances: null });
    } else if (pool === "shielded") {
      const s = f.world.pending.shielded!;
      s.balance = by === "grow" ? String(BigInt(s.balance) + 50_000_000_000n) : String(BigInt(s.balance) / 2n);
      f.emit({ kind: "platform", network, walletId, change: { domain: "shielded" } } as never);
    } else {
      const p = f.world.pending.platform!;
      p.addresses[0].credits = by === "grow" ? String(BigInt(p.addresses[0].credits) + 50_000_000_000n) : String(BigInt(p.addresses[0].credits) / 2n);
      f.emit({ kind: "platform", network, walletId, change: { domain: "platformAddresses" } } as never);
    }
  }, [pool, by] as const);
}

const duffsOf = (text: string) => Math.round(figure(text) * 1e8);

/** What Continue asks for from here: the amount its quote carries, in duffs (`all` when it asks for everything). */
async function continueAsks(page: Page): Promise<number | "all"> {
  await page.evaluate(() => ((window as unknown as { __sent: unknown[] }).__sent.length = 0));
  await page.getByTestId("transfer-continue").tap();
  const quote = await expect
    .poll(() => page.evaluate(() => (window as unknown as { __sent: [string, { amount?: { kind: string; duffs?: number; credits?: string }; credits?: string }][] }).__sent.find(([c]) => /_quote$/.test(c))?.[1] ?? null))
    .not.toBeNull()
    .then(() => page.evaluate(() => (window as unknown as { __sent: [string, { amount?: { kind: string; duffs?: number; credits?: string }; credits?: string }][] }).__sent.find(([c]) => /_quote$/.test(c))![1]));
  const amount = quote.amount;
  if (amount?.kind === "all") return "all";
  if (amount?.kind === "duffs") return amount.duffs!;
  return Number(BigInt(amount?.credits ?? quote.credits!) / 1000n);
}

for (const [from, to] of ROUTES) {
  test(`${from} → ${to}: the balance grows while Max is on; the amount stays and Max is off, Max again fills the new maximum`, async ({ page }, info) => {
    await open(page, info.project.name);
    await route(page, from, to);
    const first = await takeMax(page);
    await grow(page, from);
    await expect(max(page)).toHaveAttribute("aria-pressed", "false", { timeout: 15_000 });
    await expect(field(page)).toHaveValue(first);
    const again = await takeMax(page);
    expect(figure(again), `Max again (${again}) against ${first}`).toBeGreaterThan(figure(first));
  });

  test(`${from} → ${to}: Max, then the balance grows: Continue asks for the figure shown, never the whole new balance, and the review says it`, async ({ page }, info) => {
    await open(page, info.project.name);
    await route(page, from, to);
    const first = await takeMax(page);
    await grow(page, from);
    await expect(max(page)).toHaveAttribute("aria-pressed", "false", { timeout: 15_000 });
    await settle(page);
    expect(await continueAsks(page), "what Continue asks for").toBe(duffsOf(first));
    // The review is of that figure: what arrives is the figure less its fees (from the Dash wallet) or the figure itself.
    const receive = page.getByTestId("transfer-body").locator(".review-summary-amount");
    await expect(receive).toBeVisible({ timeout: 15_000 });
    const arrives = duffsOf(await receive.innerText());
    if (from === "core") expect(arrives).toBeLessThanOrEqual(duffsOf(first));
    else expect(arrives).toBe(duffsOf(first));
  });

  test(`${from} → ${to}: Max, then the balance falls below the figure: the figure stays, Max is off, and Continue waits`, async ({ page }, info) => {
    await open(page, info.project.name);
    await route(page, from, to);
    const first = await takeMax(page);
    await grow(page, from, "fall");
    await expect(max(page)).toHaveAttribute("aria-pressed", "false", { timeout: 15_000 });
    await expect(field(page)).toHaveValue(first);
    await expect(page.getByTestId("transfer-continue")).toBeDisabled();
  });

  test(`${from} → ${to}: an edit turns Max off, and typing back the same digits does not turn it on; Max again does`, async ({ page }, info) => {
    await open(page, info.project.name);
    await route(page, from, to);
    const first = await takeMax(page);
    await page.getByTestId("amount-key-delete").tap();
    await expect(max(page)).toHaveAttribute("aria-pressed", "false");
    const last = first.slice(-1);
    await page.getByTestId(`amount-key-${last === "." ? "point" : last}`).tap();
    await expect(field(page)).toHaveValue(first);
    await settle(page);
    await expect(max(page)).toHaveAttribute("aria-pressed", "false");
    expect(await takeMax(page)).toBe(first);
  });
}

/** The Dash wallet's coins change as the user or the network changes them: a coin still confirming arrives (a Core Max
 * does not take it), that coin confirms, or the user locks one of the coins Max took. */
async function coins(page: Page, change: "arrive" | "confirm" | "lock") {
  await page.evaluate(() => ((window as unknown as { __sent: unknown[] }).__sent.length = 0));
  await page.evaluate((change) => {
    const f = window.__dwFixture!;
    const wallet = f.world.wallets[0];
    const c = wallet.coins[0];
    if (change === "arrive") wallet.coins.push({ ...c, outpoint: { ...c.outpoint, vout: 78 }, amount: 30_000_000, spendable: true, confirmations: 0, instantLocked: false, userLocked: false, reserved: false });
    else if (change === "confirm") wallet.coins = wallet.coins.map((u) => (u.outpoint.vout === 78 ? { ...u, confirmations: 1 } : u));
    else {
      const i = wallet.coins.findIndex((u) => u.spendable && !u.userLocked && u.confirmations > 0);
      wallet.coins[i] = { ...wallet.coins[i], userLocked: true };
    }
    f.emit({ kind: "balances", network: f.world.launch.network.dirName, walletId: wallet.summary.walletId, balances: null });
  }, change);
  // Read: the sheet has the wallet's coins again.
  await expect.poll(() => page.evaluate(() => (window as unknown as { __sent: [string][] }).__sent.some(([c]) => c === "utxos")), { timeout: 15_000 }).toBe(true);
  await settle(page);
}

for (const to of ["shielded", "platform"] as const) {
  test(`core → ${to}: a coin Max does not take arrives; Max stays on, the figure stays and Continue asks for the whole wallet`, async ({ page }, info) => {
    await open(page, info.project.name);
    await route(page, "core", to);
    const first = await takeMax(page);
    await sample(page);
    await coins(page, "arrive");
    await framesAfter(page, (await frames(page)).length);
    expect([...new Set(await frames(page))], "Max and the field, every frame").toEqual([`true|${first}`]);
    await expect(max(page)).toHaveAttribute("aria-pressed", "true");
    await expect(field(page)).toHaveValue(first);
    expect(await continueAsks(page), "what Continue asks for while Max holds").toBe("all");
    const receive = page.getByTestId("transfer-body").locator(".review-summary-amount");
    await expect(receive).toBeVisible({ timeout: 15_000 });
    expect(duffsOf(await receive.innerText())).toBeLessThanOrEqual(duffsOf(first));
  });

  test(`core → ${to}: Max, then a coin still confirming confirms: Max is off, the figure stays and Continue asks for it`, async ({ page }, info) => {
    await open(page, info.project.name);
    await route(page, "core", to);
    await coins(page, "arrive");
    const first = await takeMax(page);
    await coins(page, "confirm");
    await expect(max(page)).toHaveAttribute("aria-pressed", "false", { timeout: 15_000 });
    await expect(field(page)).toHaveValue(first);
    await settle(page);
    expect(await continueAsks(page), "what Continue asks for").toBe(duffsOf(first));
  });

  test(`core → ${to}: Max, then a coin it took is locked: Max is off, the figure stays and Continue waits`, async ({ page }, info) => {
    await open(page, info.project.name);
    await route(page, "core", to);
    const first = await takeMax(page);
    await coins(page, "lock");
    await expect(max(page)).toHaveAttribute("aria-pressed", "false", { timeout: 15_000 });
    await expect(field(page)).toHaveValue(first);
    await expect(page.getByTestId("transfer-continue")).toBeDisabled();
  });
}

/** Records Max's pressed state and what the field shows, every animation frame from here (`frames` reads them). */
async function sample(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as { __frames: string[] };
    w.__frames = [];
    const tick = () => {
      const max = document.querySelector('[data-testid="transfer-max"]');
      const field = document.querySelector<HTMLInputElement>('[data-testid="transfer-amount"]');
      w.__frames.push(`${max?.getAttribute("aria-pressed")}|${field?.value ?? ""}`);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}
const frames = (page: Page) => page.evaluate(() => (window as unknown as { __frames: string[] }).__frames);
/** Waits until at least `n` frames are recorded after the `from`th. */
const framesAfter = (page: Page, from: number, n = 30) => expect.poll(async () => (await frames(page)).length - from, { timeout: 15_000 }).toBeGreaterThanOrEqual(n);

for (const [from, to] of ROUTES)
  test(`${from} → ${to}, balances hidden: Max's figure stays masked in every frame once the balance changes, though Max is off and Continue asks for that figure`, async ({ page }, info) => {
    await open(page, info.project.name, { discreet: true });
    await route(page, from, to);
    await max(page).tap();
    await expect(max(page)).toHaveAttribute("aria-pressed", "true", { timeout: 15_000 });
    const mask = await field(page).inputValue();
    expect(mask, "the field masked").not.toMatch(/\d/);
    await sample(page);
    await grow(page, from);
    await expect(max(page)).toHaveAttribute("aria-pressed", "false", { timeout: 15_000 });
    await framesAfter(page, (await frames(page)).length);
    const seen = new Set((await frames(page)).map((f) => f.split("|")[1]));
    expect([...seen], "what the field shows, every frame").toEqual([mask]);
    await settle(page);
    const asks = await continueAsks(page);
    expect(typeof asks, `what Continue asks for (${asks})`).toBe("number");
  });

for (const to of ["core", "platform"] as const)
  for (const when of ["while Max is quoted", "after Max fills"] as const)
    test(`shielded → ${to}: the most one move takes is read ${when}; Max fills and stays on in every frame`, async ({ page }, info) => {
      await open(page, info.project.name, { scenario: "shielded-many-notes-own-key", extra: "&hold=shielded_most" });
      await route(page, "shielded", to);
      await sample(page);
      const quoted = when === "while Max is quoted";
      if (quoted) await page.evaluate(() => ((window as unknown as { __quote: () => void }).__quote = window.__dwFixture!.hold("shielded_move_quote" as never)));
      await max(page).tap();
      if (quoted) {
        await expect.poll(() => page.evaluate(() => (window as unknown as { __sent: [string][] }).__sent.some(([c]) => c === "shielded_move_quote"))).toBe(true);
        await page.evaluate(() => window.__dwFixture!.release("shielded_most" as never));
        await expect(page.getByTestId("transfer-limit")).toHaveText(/\d/, { timeout: 15_000 });
        await settle(page);
        await page.evaluate(() => (window as unknown as { __quote: () => void }).__quote());
      }
      await expect(max(page)).toHaveAttribute("aria-pressed", "true", { timeout: 15_000 });
      if (!quoted) {
        await page.evaluate(() => window.__dwFixture!.release("shielded_most" as never));
        await expect(page.getByTestId("transfer-limit")).toHaveText(/\d/, { timeout: 15_000 });
      }
      await framesAfter(page, (await frames(page)).length);
      const all = await frames(page);
      const pressedAt = all.findIndex((f) => f.startsWith("true|"));
      const after = all.slice(pressedAt);
      expect(after.filter((f) => !f.startsWith("true|")), "frames with Max off once pressed").toEqual([]);
      expect(new Set(after.map((f) => f.split("|")[1])).size, "one figure").toBe(1);
      expect(after.at(-1)).toMatch(/^true\|\d/);
    });

test("from the Dash wallet, Max waits for the wallet's coins: the amount is not offered until they are read, then Max stays on in every frame", async ({ page }, info) => {
  await openPhone(page, "funded", "light", "&hold=utxos", os(info.project.name));
  await page.getByTestId("shortcut-transfer").tap();
  await page.waitForTimeout(1500);
  const offered = await max(page).count();
  if (offered) await expect(max(page), "Max while the coins are unread").toBeDisabled();
  await page.evaluate(() => window.__dwFixture!.release("utxos" as never));
  await page.getByTestId("amount-keypad").waitFor();
  await expect(max(page)).toBeEnabled({ timeout: 15_000 });
  await settle(page);
  await sample(page);
  await max(page).tap();
  await expect(max(page)).toHaveAttribute("aria-pressed", "true", { timeout: 15_000 });
  const pressedAt = (await frames(page)).findIndex((f) => f.startsWith("true|"));
  await framesAfter(page, pressedAt);
  expect((await frames(page)).slice(pressedAt).filter((f) => !f.startsWith("true|"))).toEqual([]);
});

test("platform → shielded on a PIN wallet: Max, then the balance grows; the PIN step names the field's figure, not the whole new balance", async ({ page }, info) => {
  await open(page, info.project.name, { extra: "&unlock=pin-nobio" });
  await route(page, "platform", "shielded");
  const first = await takeMax(page);
  await grow(page, "platform");
  await expect(max(page)).toHaveAttribute("aria-pressed", "false", { timeout: 15_000 });
  await settle(page);
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId("platform-shield-body")).toHaveAttribute("data-step", "confirm", { timeout: 15_000 });
  const go = page.getByTestId("platform-shield-go");
  await armed(go);
  await go.tap();
  const summary = page.getByTestId("grant-sheet-summary");
  await expect(summary).toBeVisible({ timeout: 20_000 });
  const named = (await summary.innerText()).match(/\d[\d.,\u2009]*/)?.[0] ?? "";
  expect(duffsOf(named), `the step says ${await summary.innerText()}`).toBe(duffsOf(first));
});

test("Max on, then the route changes: the new route's Max is off until it is pressed there", async ({ page }, info) => {
  await open(page, info.project.name);
  await route(page, "core", "shielded");
  await takeMax(page);
  await route(page, "core", "platform");
  await expect(max(page)).toHaveAttribute("aria-pressed", "false");
  await takeMax(page);
  await route(page, "shielded", "platform");
  await expect(max(page)).toHaveAttribute("aria-pressed", "false");
  await takeMax(page);
  await route(page, "shielded", "core");
  await expect(max(page)).toHaveAttribute("aria-pressed", "false");
});

test("Max to Shielded with a CoinJoin coin too small to move goes on with the Dash wallet's own coins", async ({ page }, info) => {
  await openPhone(page, "coinjoin-move", "light", "", os(info.project.name));
  await oneCoinJoinCoin(page, 10_000);
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  await route(page, "core", "shielded");
  await expect(page.getByTestId("transfer-include-mixed")).toHaveCount(0);
  await takeMax(page);
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId("shielded-go")).toBeEnabled();
  await expect(page.getByTestId("move-mixed-sheet")).toHaveCount(0);
});
