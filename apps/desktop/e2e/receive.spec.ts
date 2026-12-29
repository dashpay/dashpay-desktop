import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { contrast } from "./contrast";
import { artifactPath, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, THEMES, trackPageErrors } from "./helpers";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";

const TAB = { dash: "receive-select-dash", platform: "platform-receive-toggle", shielded: "shielded-receive-open" } as const;
type Tab = keyof typeof TAB;
type Box = { x: number; y: number; width: number; height: number };

async function open(page: Page, theme: (typeof THEMES)[number]) {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl("funded", theme));
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("sidebar-receive").click();
  await expect(page.getByTestId("receive-qr")).toBeVisible();
  return errors;
}

/** Picks `tab` and waits for its address; the boxes of the request column, the card it shows and the address column. */
async function pick(page: Page, tab: Tab) {
  await page.getByTestId(TAB[tab]).click();
  await expect(page.getByTestId(TAB[tab])).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId(tab === "dash" ? "receive-qr" : `${tab}-receive-qr`)).toBeVisible();
  const column = page.getByTestId("receive-request-column");
  const card = page.getByTestId("request-form");
  await expect(column).toBeVisible();
  await expect(card).toBeVisible();
  const box = async (l: ReturnType<Page["locator"]>) => (await l.boundingBox()) as Box;
  return { column: await box(column), card: await box(card), left: await box(page.locator(".receive-columns > section").first()), tabs: await box(page.getByRole("group", { name: "Receive in" })) };
}

function same(a: Box, b: Box, what: string) {
  for (const k of ["x", "y", "width", "height"] as const) expect(Math.abs(a[k] - b[k]), `${what} ${k}: ${a[k]} vs ${b[k]}`).toBeLessThanOrEqual(1);
}

for (const theme of THEMES) {
  test(`a failed unlock leaves keyboard focus inside Quick Receive (${theme})`, async ({ page }) => {
    await page.goto(fixtureUrl("funded", theme, "&hold=unlock"));
    await page.getByTestId("toolbar-lock").click();
    const field = page.getByTestId("lock-field");
    await field.fill("wrong");
    await field.press("Enter");
    await expect(field).toBeDisabled();

    const opener = page.getByTestId("lock-quick-receive");
    await opener.press("Enter");
    const close = page.getByTestId("quick-receive").locator(".sheet-close");
    const done = page.getByTestId("quick-receive-done");
    await expect(close).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await expect(done).toBeFocused();
    await page.evaluate(() => window.__dwFixture!.release("unlock"));
    await expect(page.getByTestId("lock-error")).toContainText("7 attempts remaining");
    await expect(done).toBeFocused();
    expect(await contrast(done, "outline")).toBeGreaterThanOrEqual(3);
    await page.keyboard.press("Tab");
    await expect(close).toBeFocused();
    expect(await contrast(close, "outline")).toBeGreaterThanOrEqual(3);
    await page.keyboard.press("Escape");
    await expect(opener).toBeFocused();
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Quick Receive on the lock screen shows a QR and the address without unlocking (${theme})`, async ({ page }) => {
    const errors = trackPageErrors(page);
    await page.goto(fixtureUrl("funded", theme));
    await page.getByTestId("hero").waitFor();
    await page.getByTestId("toolbar-lock").click();
    await expect(page.getByTestId("lock-screen")).toBeVisible();
    await page.getByTestId("lock-quick-receive").click();
    await expect(page.getByTestId("quick-receive")).toBeVisible();
    await expect(page.getByTestId("quick-receive-qr")).toBeVisible();
    await expect(page.getByTestId("quick-receive-address")).not.toBeEmpty();
    await page.getByTestId("quick-receive-done").click();
    await expect(page.getByTestId("quick-receive")).toHaveCount(0);
    await expect(page.getByTestId("lock-screen")).toBeVisible();
    expect(errors).toEqual([]);
  });
}

for (const theme of THEMES) {
  test(`the request column keeps its place and size on every tab, both ways (${theme})`, async ({ page }) => {
    const errors = await open(page, theme);
    const first = await pick(page, "dash");
    // The tabs are above both columns.
    expect(first.tabs.y + first.tabs.height).toBeLessThanOrEqual(Math.min(first.left.y, first.column.y));
    expect(first.tabs.width).toBeCloseTo(first.column.x + first.column.width - first.left.x, 0);
    for (const tab of ["platform", "shielded", "dash", "shielded", "platform", "dash"] as const) {
      const now = await pick(page, tab);
      same(now.column, first.column, `${tab} request column`);
      same(now.card, first.column, `${tab} request card`);
      expect(Math.abs(now.left.y - first.left.y), `${tab} address column top`).toBeLessThanOrEqual(1);
      same(now.tabs, first.tabs, `${tab} tabs`);
      expect(await contrast(page.getByTestId(TAB[tab]))).toBeGreaterThanOrEqual(4.5);
    }
    expect(errors).toEqual([]);
  });
}

for (const theme of THEMES) {
  test(`#67 a payment that arrived says so with a tick and text that meet AA contrast (${theme})`, async ({ page }, info) => {
    const errors = await open(page, theme);
    const address = page.getByTestId("receive-address");
    const paidTo = (await address.textContent())!;
    // The next address read waits until released: RECEIVED_HOLD_MS starts only once it answers, so the
    // Received line stays through the measurement, the axe scan and the screenshot.
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("current_receive_address"));
    await page.evaluate(`window.__dwFixture.receivePayment(150000000, undefined, ${JSON.stringify(paidTo)})`);
    const received = page.getByTestId("receive-received");
    await expect(received).toHaveText("✓ Received 1.50 tDASH");
    // The tick is aria-hidden, so axe skips it; as a graphic it needs 3:1 against the tint it sits on.
    expect(await contrast(received.locator("span"))).toBeGreaterThanOrEqual(3);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `${theme}-receive-received.png`) });
    await expect(received).toBeVisible();
    await expect(address).toHaveText(paidTo);
    await release.evaluate((r) => r());
    expect(errors).toEqual([]);
  });
}

for (const pool of ["platform", "shielded"] as const) {
  test(`${pool}: save, reopen and remove a request for the selected balance`, async ({ page }) => {
    await open(page, "light");
    await page.getByTestId("request-label").fill("Draft rent");
    await pick(page, pool);
    const shown = (await page.getByTestId(`${pool}-receive-address`).textContent())!.trim();
    if (pool === "platform") await expect(page.getByTestId("platform-receive-warning")).toContainText("cannot pay this address");
    else await expect(page.getByTestId("request-include-username")).toHaveCount(0);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await expect(page.getByTestId("request-label")).toHaveValue("Draft rent");
    await page.getByTestId("request-amount").fill("0.25");
    await page.getByTestId("request-message").fill("May");
    await expect(page.getByTestId("request-create")).toBeEnabled();
    await page.getByTestId("request-create").click();
    // A Shielded request takes an address of its own, as a Dash one does; Platform has one address.
    const address = (await page.getByTestId("request-address").locator(".copy-value").innerText()).trim();
    expect(address === shown).toBe(pool === "platform");
    expect(address).toMatch(/^tdash1/);
    const uri = `dash:${address}?amount=0.25&label=Draft%20rent&message=May`;
    await expect(page.getByTestId("request-uri")).toContainText(uri);
    await expect(page.getByTestId("request-qr")).toBeVisible();
    await page.keyboard.press("Escape");
    await page.getByTestId("sidebar-home").click();
    await page.getByTestId("sidebar-receive").click();
    const row = page.getByTestId("requests-table").locator("tbody tr");
    await expect(row).toContainText(pool === "platform" ? "Platform" : "Shielded");
    await row.getByRole("button", { name: "Show" }).click();
    await expect(page.getByTestId("request-uri")).toContainText(uri);
    await page.keyboard.press("Escape");
    await row.getByRole("button", { name: /Remove/ }).click();
    await expect(page.getByTestId("requests-empty")).toBeVisible();
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-address").fill(uri);
    await expect(page.getByTestId("pay-address")).toHaveValue(address);
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.25");
    await expect(page.getByTestId(pool === "platform" ? "pay-from-platform" : "pay-from-auto").getByRole("radio")).toBeChecked();
    if (pool === "shielded") await expect(page.getByTestId("pay-from-auto-detail")).toHaveText("Comes from your Shielded balance.");
  });
}

for (const theme of FUNCTIONAL_THEMES) {
  test(`Shielded Receive polls for new notes only while showing the address (${theme})`, async ({ page }, info) => {
    await page.clock.install();
    const errors = await open(page, theme);
    const scans = () => page.evaluate(() => window.__dwFixture!.calls.filter((cmd) => cmd === "shielded_receive_check").length);
    expect(await scans()).toBe(0);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("shielded_receive_check"));
    await pick(page, "shielded");
    await fontsReady(page);
    await page.screenshot({ path: artifactPath(info, `${theme}-receive-shielded.png`) });
    await expect.poll(scans).toBe(1);
    await page.clock.fastForward(12_000);
    expect(await scans()).toBe(1);
    await release.evaluate((resume) => resume());
    await page.evaluate(() => window.__dwFixture!.fail("shielded_receive_check", "none"));
    await page.clock.fastForward(5_000);
    await expect.poll(scans).toBe(2);
    await expect(page.getByTestId("shielded-receive-qr")).toBeVisible();
    await page.evaluate(() => window.__dwFixture!.fail("shielded_receive_check", null));
    await page.clock.fastForward(5_000);
    await expect.poll(scans).toBe(3);
    await pick(page, "platform");
    await page.clock.fastForward(12_000);
    expect(await scans()).toBe(3);
    await pick(page, "shielded");
    await expect.poll(scans).toBe(4);
    await page.getByTestId("sidebar-home").click();
    await expect(page.getByTestId("hero")).toBeVisible();
    await page.clock.fastForward(12_000);
    expect(await scans()).toBe(4);
    expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("shielded_sync");
    expect(errors).toEqual([]);
  });
}

// The Shielded card is Dash's card with another address (Pasta, 2026-12-27): a title, the code, the address and the
// same three buttons, with nothing about tokens or balances around them.
test("the Shielded card is Dash's card: the same buttons in the same places, and no other text", async ({ page }) => {
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-receive").click();
  await expect(page.getByTestId("receive-qr")).toBeVisible();
  const card = (id: string) =>
    page.getByTestId(id).evaluate((el) => ({
      text: [...el.children].filter((c) => !c.querySelector("svg, canvas, img") && !c.matches("svg, canvas, img, [data-testid$=address], .card-title")).map((c) => (c as HTMLElement).innerText),
      buttons: [...el.querySelectorAll("button")].map((b) => ({ name: b.textContent, x: Math.round(b.getBoundingClientRect().x), height: b.getBoundingClientRect().height })),
      parts: [...el.children].length,
    }));
  const dash = await card("receive-card");
  await page.getByTestId("shielded-receive-open").click();
  await expect(page.getByTestId("shielded-receive-copy-uri")).toBeEnabled();
  const shielded = await card("shielded-receive-section");
  expect(shielded).toEqual(dash);
  expect(shielded.buttons.map((b) => b.name)).toEqual(["Copy address", "Copy link", "New address"]);
});

test("Shielded's New address changes the code, the address and the link; a refusal says so and keeps them", async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { value: { writeText: async (t: string) => void ((window as unknown as { __copied: string }).__copied = t) } });
  });
  const copied = () => page.evaluate(() => (window as unknown as { __copied: string }).__copied);
  await page.goto(fixtureUrl("funded", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("shielded-receive-open").click();
  const address = page.getByTestId("shielded-receive-address");
  const own = await page.evaluate(() => window.__dwFixture!.world.pending.shielded!.address);
  await expect(address).toHaveText(own);
  await page.getByTestId("shielded-receive-new-address").click();
  await expect(address).not.toHaveText(own);
  const fresh = (await address.textContent())!;
  await expect(page.getByTestId("shielded-receive-qr")).toHaveAccessibleName(new RegExp(fresh));
  await page.getByTestId("shielded-receive-copy").click();
  await expect.poll(copied).toBe(fresh);
  await page.getByTestId("shielded-receive-copy-uri").click();
  await expect.poll(copied).toBe(`dash:${fresh}`);
  await page.getByTestId("receive-select-dash").click();
  await page.getByTestId("shielded-receive-open").click();
  await expect(address).toHaveText(fresh);
  await page.evaluate(() => window.__dwFixture!.fail("shielded_new_address", "none"));
  await page.getByTestId("shielded-receive-new-address").click();
  await expect(page.getByTestId("shielded-receive-section").getByRole("alert")).toBeVisible();
  await expect(address).toHaveText(fresh);
});

for (const kind of ["dash", "shielded"] as const)
  test(`${kind}: "Copied" goes with the address it was said of`, async ({ page }) => {
    await page.addInitScript(() => Object.defineProperty(navigator, "clipboard", { value: { writeText: async () => undefined } }));
    await page.clock.install();
    await page.goto(fixtureUrl("funded", "light"));
    await page.getByTestId("sidebar-receive").click();
    const id = kind === "dash" ? "receive" : "shielded-receive";
    if (kind === "shielded") await page.getByTestId("shielded-receive-open").click();
    const address = page.getByTestId(`${id}-address`);
    const copy = page.getByTestId(kind === "dash" ? "receive-copy-address" : "shielded-receive-copy");
    const link = page.getByTestId(`${id}-copy-uri`);
    await expect(link).toBeEnabled();
    const before = (await address.textContent())!;
    await page.clock.pauseAt(Date.now() + 60_000);
    await copy.click();
    await link.click();
    await expect(copy).toHaveText("✓ Copied");
    await expect(link).toHaveText("✓ Copied");
    await page.getByTestId(`${id}-new-address`).click();
    await page.clock.runFor(200);
    await expect(address).not.toHaveText(before);
    await expect(copy).toHaveText("Copy address");
    await expect(link).toHaveText("Copy link");
  });

// Receive in Shielded while the first scan runs shows the address with the scan's progress; while the
// viewing key waits for a full unlock it says so with no address, and its Unlock binds the key.
test("Shielded shows its address while the first scan runs", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-syncing", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("shielded-receive-open").click();
  await expect(page.getByTestId("shielded-receive-address")).toBeVisible();
  await expect(page.getByTestId("shielded-receive-scan")).toContainText("Syncing Shielded… 42.0%");
  await expect(page.getByTestId("shielded-receive-scan")).toContainText("You can receive now.");
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("shielded_receive_check");
});

test("Shielded waiting for an unlock says so and shows no address", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-locked", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("shielded-receive-open").click();
  await expect(page.getByTestId("shielded-receive-locked")).toContainText("Unlock the wallet to show your Shielded address.");
  await expect(page.getByTestId("request-create")).toBeDisabled();
  await expect(page.getByTestId("shielded-receive-unlock")).toHaveText("Unlock");
  await expect(page.getByTestId("shielded-receive-address")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("shielded_receive_check");
});

test("Shielded unlocked for mixing only shows no address, and its Unlock fully shows it", async ({ page }) => {
  await page.goto(fixtureUrl("shielded-mixing-only", "light"));
  await page.getByTestId("sidebar-receive").click();
  await page.getByTestId("shielded-receive-open").click();
  await expect(page.getByTestId("shielded-receive-locked")).toContainText("Unlock the wallet fully to show your Shielded address.");
  await expect(page.getByTestId("shielded-receive-unlock")).toHaveText("Unlock fully");
  await expect(page.getByTestId("shielded-receive-address")).toHaveCount(0);
  await expect(page.getByTestId("shielded-receive-progress")).toHaveCount(0);
  await page.getByTestId("shielded-receive-unlock").click();
  await page.getByTestId("unlock-sheet-field").fill(FIXTURE_PASSPHRASE);
  await page.getByTestId("unlock-sheet-submit").click();
  await expect(page.getByTestId("shielded-receive-address")).toBeVisible();
  await expect(page.getByTestId("shielded-receive-locked")).toHaveCount(0);
});
