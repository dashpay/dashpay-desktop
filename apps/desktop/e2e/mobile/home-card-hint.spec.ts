import { expect, test, type Page } from "./base";
import { openActivity, openPhone, settle, tab } from "./phone";

// Home remembers, per network and wallet, which DashPay row its last read showed (nothing, the join
// row, or a card). A wallet last seen with nothing draws no "Looking for your DashPay account…" row
// while its status is read again, so no empty band is left where that row was (#2513).

const hintKey = (page: Page) =>
  page.evaluate(() => {
    const f = window.__dwFixture!;
    return `dashpay.home.card:${f.world.launch.network.dirName}:${f.world.wallets[0].summary.walletId}`;
  });
const hint = (page: Page, key: string) => page.evaluate((k) => localStorage.getItem(k), key);
/** History's place in the column the DashPay row is in: the balance band above it may still grow. */
const historyTop = (page: Page) =>
  page.getByTestId("history-header").evaluate((el) => Math.round(el.getBoundingClientRect().top - el.closest(".page-column")!.getBoundingClientRect().top));

/** Counts every frame from the page's start in which a Looking row or a kept room is in the page. */
async function watchFrames(page: Page) {
  await page.addInitScript(() => {
    const seen = { looking: 0, room: 0 };
    (window as unknown as { __seen: typeof seen }).__seen = seen;
    const tick = () => {
      if (document.querySelector('[data-testid="home-looking-row"]')) seen.looking += 1;
      if (document.querySelector(".home-kept-room")) seen.room += 1;
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}
const seen = (page: Page) => page.evaluate(() => (window as unknown as { __seen: { looking: number; room: number } }).__seen);

/** Opens `scenario` once with nothing held, so its read is kept, and returns the key and History's place. */
async function visit(page: Page, scenario: string) {
  await openPhone(page, scenario);
  await settle(page);
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
  return { key: await hintKey(page), top: await historyTop(page) };
}

test("a wallet last seen with nothing draws no Looking row and keeps no room while its status is read, and History holds", async ({ page }) => {
  const first = await visit(page, "dashpay-registered");
  await watchFrames(page);
  await openPhone(page, "dashpay-registered", "light", "&hold=dashpay_status");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  const held = await historyTop(page);
  expect(held).toBe(first.top);
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await settle(page);
  expect(await historyTop(page)).toBe(held);
  expect(await seen(page)).toEqual({ looking: 0, room: 0 });
  expect(await hint(page, first.key)).toBe("none");
});

test("remembered nothing, then the wallet has a card: the join row arrives as Home's other late rows do, and History moves down by it", async ({ page }) => {
  const registered = await visit(page, "dashpay-registered");
  await watchFrames(page);
  await openPhone(page, "funded", "light", "&hold=dashpay_status");
  expect(await hintKey(page)).toBe(registered.key);
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  const before = await historyTop(page);
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  const row = page.getByTestId("home-join-row");
  await expect(row).toBeVisible();
  await settle(page);
  const after = await historyTop(page);
  const rowBottom = await row.evaluate((el) => Math.round(el.getBoundingClientRect().bottom));
  const historyAt = await page.getByTestId("history-header").evaluate((el) => Math.round(el.getBoundingClientRect().top));
  expect(after).toBeGreaterThan(before);
  expect(rowBottom).toBeLessThanOrEqual(historyAt);
  expect((await seen(page)).looking).toBe(0);
  expect(await hint(page, registered.key)).toBe("join");
});

test("nothing remembered (first load), the read finds none: the Looking row goes, no empty band stays, and History matches after switching tabs", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&hold=dashpay_status&hold=identities");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  const key = await hintKey(page);
  expect(await hint(page, key)).toBeNull();
  const looking = page.getByTestId("home-looking-row");
  await expect(looking).toBeVisible();
  const whileLooking = await historyTop(page);
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await page.waitForTimeout(300);
  await expect(looking).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.release("identities"));
  await expect(looking).toHaveCount(0);
  await settle(page);
  await expect(page.locator(".home-kept-room")).toHaveCount(0);
  const firstLoad = await historyTop(page);
  expect(firstLoad).toBeLessThan(whileLooking);
  expect(await hint(page, key)).toBe("none");
  await openActivity(page);
  await tab(page, "home");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  expect(await historyTop(page)).toBe(firstLoad);
});

test("remembered a row, then the read finds none: the Looking row goes, no empty band stays, and History moves up once", async ({ page }) => {
  const registered = await visit(page, "dashpay-registered");
  const funded = await visit(page, "funded");
  expect(funded.key).toBe(registered.key);
  await openPhone(page, "dashpay-registered", "light", "&hold=dashpay_status");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await expect(page.getByTestId("home-looking-row")).toBeVisible();
  const before = await historyTop(page);
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
  await settle(page);
  await expect(page.locator(".home-kept-room")).toHaveCount(0);
  const after = await historyTop(page);
  expect(after).toBeLessThan(before);
  expect(after).toBe(registered.top);
  expect(await hint(page, registered.key)).toBe("none");
});

/** History's place in its column, read once per painted frame after the page's own frame work. */
async function sampleHistory(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as { __tops: number[]; __rec: boolean };
    w.__tops = [];
    w.__rec = false;
    const tick = () =>
      requestAnimationFrame(() =>
        setTimeout(() => {
          const h = document.querySelector('[data-testid="history-header"]');
          const c = h?.closest(".page-column");
          if (w.__rec && h && c) w.__tops.push(Math.round(h.getBoundingClientRect().top - c.getBoundingClientRect().top));
          tick();
        }, 0),
      );
    tick();
  });
}

for (const scenario of ["dashpay-low-credits", "dashpay-no-username"])
  for (const kept of [null, "card", "join"] as const)
    test(`${scenario}, ${kept ? `"${kept}" remembered` : "nothing remembered"}, the identity read answering after the status: the Looking row stays until the card takes its place, and nothing is written meanwhile`, async ({ page }) => {
      await openPhone(page, scenario);
      await settle(page);
      const key = await hintKey(page);
      await expect.poll(() => hint(page, key)).toBe("card");
      await page.evaluate(([k, v]) => (v === null ? localStorage.removeItem(k) : localStorage.setItem(k, v)), [key, kept] as const);
      await sampleHistory(page);
      await openPhone(page, scenario, "light", "&hold=dashpay_status&hold=identities");
      await page.getByTestId("hero-amount").waitFor();
      await settle(page);
      const looking = page.getByTestId("home-looking-row");
      await expect(looking).toBeVisible();
      const start = await historyTop(page);
      await page.evaluate(() => ((window as unknown as { __rec: boolean }).__rec = true));
      await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
      await page.waitForTimeout(700);
      await expect(looking).toBeVisible();
      expect(await hint(page, key)).toBe(kept);
      await page.evaluate(() => window.__dwFixture!.release("identities"));
      await expect(page.getByTestId("dashpay-card")).toBeVisible();
      await expect(looking).toHaveCount(0);
      await settle(page);
      const tops = [...(await page.evaluate(() => (window as unknown as { __tops: number[] }).__tops)), await historyTop(page)];
      expect(Math.min(...tops), JSON.stringify(tops)).toBeGreaterThanOrEqual(start);
      expect(tops.filter((t, i) => i > 0 && t !== tops[i - 1]).length).toBeLessThanOrEqual(1);
      expect(await hint(page, key)).toBe("card");
    });

test(`dashpay-no-username, "none" remembered, the identity read answering after the status: no Looking row or spacer appears before the card arrives`, async ({ page }) => {
  const registered = await visit(page, "dashpay-registered");
  await watchFrames(page);
  await openPhone(page, "dashpay-no-username", "light", "&hold=dashpay_status&hold=identities");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  const start = await historyTop(page);
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await page.waitForTimeout(300);
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
  await expect(page.locator(".home-kept-room")).toHaveCount(0);
  expect(await historyTop(page)).toBe(start);
  expect(await hint(page, registered.key)).toBe("none");
  await page.evaluate(() => window.__dwFixture!.release("identities"));
  await expect(page.getByTestId("dashpay-card")).toBeVisible();
  await settle(page);
  expect(await seen(page)).toEqual({ looking: 0, room: 0 });
  expect(await hint(page, registered.key)).toBe("card");
});

/** Changes the fixture's DashPay state during the visit and tells Home, as the engine's event does. */
async function patchDashPay(page: Page, patch: { identity?: Record<string, unknown>; status?: Record<string, unknown> }) {
  await page.evaluate((p) => {
    const f = window.__dwFixture!;
    const w = f.world as unknown as { dashpay: { identities: Record<string, unknown>[]; status: Record<string, unknown> } };
    if (p.identity) Object.assign(w.dashpay.identities[0], p.identity);
    if (p.status) w.dashpay.status = p.status;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "names" } } as never);
  }, patch);
}

const NAMED = { namesUpdating: false, namesCheck: null, mainName: "alice", names: ["alice"] };
for (const [ending, settled] of [
  ["a username", NAMED],
  ["a failed names check", { namesUpdating: false, namesCheck: "failed", mainName: null, names: [] }],
  ["no username again", { namesUpdating: false, namesCheck: null, mainName: null, names: [] }],
] as const)
  test(`"card" remembered, a names pass starting after the card is shown and ending with ${ending}: History holds every frame, as on main`, async ({ page }) => {
    await openPhone(page, "dashpay-no-username");
    await settle(page);
    const key = await hintKey(page);
    await expect.poll(() => hint(page, key)).toBe("card");
    await sampleHistory(page);
    await openPhone(page, "dashpay-no-username");
    const card = page.locator('[data-testid="dashpay-card"][data-state="noUsername"]');
    await expect(card).toBeVisible();
    await settle(page);
    const start = await historyTop(page);
    await page.evaluate(() => ((window as unknown as { __rec: boolean }).__rec = true));
    await patchDashPay(page, { identity: { namesUpdating: true } });
    await expect(card).toHaveCount(0);
    await page.waitForTimeout(500);
    await patchDashPay(page, { identity: settled });
    await page.waitForTimeout(500);
    await settle(page);
    const tops = [...(await page.evaluate(() => (window as unknown as { __tops: number[] }).__tops)), await historyTop(page)];
    expect([...new Set(tops)], JSON.stringify(tops)).toEqual([start]);
  });

test(`"card" remembered, a startup pass running again after the card is shown: the Looking row takes the card's place and no band larger than it is left, as on main`, async ({ page }) => {
  await openPhone(page, "dashpay-no-username");
  await settle(page);
  const key = await hintKey(page);
  await expect.poll(() => hint(page, key)).toBe("card");
  await openPhone(page, "dashpay-no-username");
  await expect(page.getByTestId("dashpay-card")).toBeVisible();
  await settle(page);
  const ready = await page.evaluate(() => (window as unknown as { __dwFixture: { world: { dashpay: { status: Record<string, unknown> } } } }).__dwFixture.world.dashpay.status);
  await patchDashPay(page, { status: { kind: "startupIncomplete", startup: "starting" } });
  await expect(page.getByTestId("home-looking-row")).toBeVisible();
  await settle(page);
  const looking = await historyTop(page);
  await patchDashPay(page, { status: ready, identity: NAMED });
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
  await page.waitForTimeout(500);
  await settle(page);
  expect(await historyTop(page)).toBe(looking);
});

test("a failed identity read after the status writes nothing", async ({ page }) => {
  await openPhone(page, "dashpay-no-username");
  await settle(page);
  const key = await hintKey(page);
  await expect.poll(() => hint(page, key)).toBe("card");
  await page.evaluate((k) => localStorage.removeItem(k), key);
  await openPhone(page, "dashpay-no-username", "light", "&fail=identities:notDispatched");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await page.waitForTimeout(700);
  expect(await hint(page, key)).toBeNull();
});

test("nothing remembered, a visit between the status and the identity read writes nothing", async ({ page }) => {
  await openPhone(page, "dashpay-low-credits");
  await settle(page);
  const key = await hintKey(page);
  await expect.poll(() => hint(page, key)).toBe("card");
  await page.evaluate((k) => localStorage.removeItem(k), key);
  await openPhone(page, "dashpay-low-credits", "light", "&hold=dashpay_status&hold=identities");
  await page.getByTestId("hero-amount").waitFor();
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await page.waitForTimeout(700);
  expect(await hint(page, key)).toBeNull();
});

test("a failed read shows its card and keeps nothing from the failure", async ({ page }) => {
  const first = await visit(page, "dashpay-registered");
  await openPhone(page, "dashpay-registered", "light", "&fail=dashpay_status:notDispatched");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await expect(page.locator('[data-testid="dashpay-card"][data-state="error"]')).toBeVisible();
  expect(await hint(page, first.key)).toBe("none");
  await page.evaluate((k) => localStorage.removeItem(k), first.key);
  await openPhone(page, "dashpay-registered", "light", "&fail=dashpay_status:notDispatched");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  expect(await hint(page, first.key)).toBeNull();
});

test("with a card remembered, a card that goes during the visit still leaves History where it was", async ({ page }) => {
  const first = await visit(page, "dashpay-registered");
  await page.evaluate((k) => localStorage.setItem(k, "card"), first.key);
  await openPhone(page, "dashpay-registered", "light", "&fail=dashpay_status:notDispatched");
  await page.getByTestId("hero-amount").waitFor();
  const error = page.locator('[data-testid="dashpay-card"][data-state="error"]');
  await expect(error).toBeVisible();
  await settle(page);
  const before = await historyTop(page);
  await page.evaluate(() => window.__dwFixture!.fail("dashpay_status", null));
  await error.getByTestId("dashpay-card-action").tap();
  await expect(error).toHaveCount(0);
  await settle(page);
  expect(await historyTop(page)).toBe(before);
  expect(await hint(page, first.key)).toBe("none");
});

test("a startup status that is still looking: remembered nothing draws no Looking row; remembered a card keeps it", async ({ page }) => {
  const first = await visit(page, "dashpay-registered");
  await openPhone(page, "dashpay-starting");
  await page.getByTestId("hero-amount").waitFor();
  await settle(page);
  await expect(page.getByTestId("home-looking-row")).toHaveCount(0);
  await expect(page.locator(".home-kept-room")).toHaveCount(0);
  expect(await hint(page, first.key)).toBe("none");
  await page.evaluate((k) => localStorage.setItem(k, "card"), first.key);
  await openPhone(page, "dashpay-starting");
  await page.getByTestId("hero-amount").waitFor();
  await expect(page.getByTestId("home-looking-row")).toBeVisible();
  await settle(page);
  expect(await hint(page, first.key)).toBe("card");
});

test("the hint is the open network's and the open wallet's: another network or another wallet keeps today's Looking row", async ({ page }) => {
  const registered = await visit(page, "dashpay-registered");
  expect(await hint(page, registered.key)).toBe("none");
  await openPhone(page, "funded", "light", "&network=mainnet&hold=dashpay_status");
  await page.getByTestId("hero-amount").waitFor();
  expect(await hintKey(page)).not.toBe(registered.key);
  await expect(page.getByTestId("home-looking-row")).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await expect(page.getByTestId("home-join-row")).toBeVisible();

  const other = registered.key.replace(/:[^:]+$/, ":another-wallet");
  await page.evaluate(([k, o]) => {
    localStorage.removeItem(k);
    localStorage.setItem(o, "none");
  }, [registered.key, other] as const);
  await openPhone(page, "funded", "light", "&hold=dashpay_status");
  await page.getByTestId("hero-amount").waitFor();
  await expect(page.getByTestId("home-looking-row")).toBeVisible();
  await page.evaluate(() => window.__dwFixture!.release("dashpay_status"));
  await expect(page.getByTestId("home-join-row")).toBeVisible();
});

// B19: offline, a figure that is not final is said as the line above the balance says it.
test("offline, the total and a kept balance say No connection to a screen reader, shown or hidden", async ({ page }) => {
  await openPhone(page, "funded");
  await settle(page);
  await page.evaluate(() => {
    const f = window.__dwFixture!;
    localStorage.setItem(`dw-fixture.home-pools:${f.world.launch.network.dirName}:${f.world.wallets[0].summary.walletId}`, JSON.stringify({ shielded: 125_000_000, platform: 40_000_000 }));
  });
  await openPhone(page, "funded", "light", "&offline=1&hold=shielded_status&hold=platform_addresses");
  await expect(page.getByTestId("hero-sync-line")).toHaveText("No connection");
  const amount = page.getByTestId("hero-amount");
  await expect(amount).toHaveAttribute("data-provisional", "true");
  await expect(amount.locator(":scope > .sr-only")).toHaveText("No connection");
  await expect(amount).not.toContainText("syncing");
  for (const pool of ["shielded", "platform"]) {
    const row = page.getByTestId(`breakdown-${pool}`);
    await expect(row).toHaveAttribute("data-syncing", "true");
    await expect(row).toContainText("No connection");
    await expect(row).not.toContainText("syncing");
  }
  await amount.tap();
  await expect(amount).not.toContainText("syncing");
  await expect(amount).toContainText("No connection");
  for (const pool of ["shielded", "platform"]) {
    const row = page.getByTestId(`breakdown-${pool}`);
    await expect(row).toContainText("No connection");
    await expect(row).not.toContainText("syncing");
  }
});
