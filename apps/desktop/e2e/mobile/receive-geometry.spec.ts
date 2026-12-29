import { expect, test, type Page } from "./base";
import { groupedRows, expectGroupedRows } from "./listGeometry";
import { openPhone, settle } from "./phone";
import { box, expectCentredX, expectGap, expectSameBox, inkBox } from "./stateGeometry";
import { amountRowBoxes, expectAmountInTrack, expectSameAmountFrame } from "./moneyGeometry";
import { failOnResizeLoops } from "../resizeLoops";

failOnResizeLoops();

// Receive on a phone holds its geometry (audit B): a payment arriving and a change of kind move
// nothing (Share, the rows, the list under them); the address is centred on the code; the kind
// switch spans the card; the request sheet keeps one rhythm. Both phone projects, both themes where
// the look differs.

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function openReceive(page: Page, scenario: string, project: string, extra = "") {
  await page.addInitScript(() => {
    navigator.share = async () => undefined;
  });
  await openPhone(page, scenario, "light", extra, os(project));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("receive-qr").waitFor();
  await settle(page);
}

for (const scale of ["", "&textScale=1.3"])
  test(`B-01: a payment arriving moves nothing under the code${scale && " (text 1.3)"}`, async ({ page }, info) => {
    await openReceive(page, "fiat-testnet-dash-only", info.project.name, scale);
    const share = await box(page.getByTestId("receive-share"));
    const rows = await box(page.getByTestId("receive-rows"));
    const to = (await page.getByTestId("receive-address").textContent())!.replace(/\s/g, "");
    // The next address waits, so the moment stays on the code while it is measured.
    await page.evaluate(`window.__dwFixture.hold('current_receive_address')`);
    await page.evaluate(`window.__dwFixture.receivePayment(150000000, undefined, ${JSON.stringify(to)}, "live")`);
    await expect(page.getByTestId("receive-moment")).toBeVisible();
    await expect(page.getByTestId("receive-watching")).toHaveCount(0);
    await settle(page);
    expectSameBox(share, await box(page.getByTestId("receive-share")), "Share");
    expectSameBox(rows, await box(page.getByTestId("receive-rows")), "the rows");
  });

test("B-02, B2-03: Dash, Shielded and Platform put Share, the rows and the list at one place", async ({ page }, info) => {
  await openReceive(page, "fiat-testnet-dashpay", info.project.name);
  const at = async (share: string) => ({
    share: await box(page.getByTestId(share)),
    rows: (await box(page.getByTestId("receive-rows"))).y,
    column: await box(page.getByTestId("receive-request-column")),
  });
  const dash = await at("receive-share");
  await page.getByTestId("shielded-receive-open").tap();
  await page.getByTestId("shielded-receive-share").waitFor();
  await settle(page);
  const shielded = await at("shielded-receive-share");
  // B2-03: nothing about tokens on a phone's Receive (they are in My profile and Send's options).
  await expect(page.getByTestId("page-receive")).not.toContainText(/token/i);
  await page.getByTestId("platform-receive-toggle").tap();
  await page.getByTestId("platform-receive-share").waitFor();
  await settle(page);
  const platform = await at("platform-receive-share");
  for (const [name, other] of [["Shielded", shielded], ["Platform", platform]] as const) {
    expectSameBox(dash.share, other.share, `Share on ${name}`);
    expect(Math.abs(other.rows - dash.rows), `rows on ${name}`).toBeLessThanOrEqual(0.5);
    // The rows' column keeps two rows' room: whatever follows it stays put.
    expect(Math.abs(other.column.y + other.column.height - dash.column.y - dash.column.height), `under the rows on ${name}`).toBeLessThanOrEqual(0.5);
  }
});

test("B-20: the address is centred on the code, on every kind and in the request sheet", async ({ page }, info) => {
  await openReceive(page, "fiat-testnet-dashpay", info.project.name);
  const check = async (qr: string, address: string, what: string) => {
    const line = page.getByTestId(address);
    expectCentredX(await inkBox(line), await box(page.getByTestId(qr)), what);
    return line;
  };
  const dash = await check("receive-qr", "receive-address", "Dash");
  // A testnet address is whole on a 390 pt phone: the centring takes no room from it.
  if (info.project.name.startsWith("iphone"))
    expect(await dash.locator(".address-line-head").evaluate((e) => e.scrollWidth <= e.clientWidth), "Dash address whole").toBe(true);
  await page.getByTestId("shielded-receive-open").tap();
  await page.getByTestId("shielded-receive-qr").waitFor();
  await settle(page);
  await check("shielded-receive-qr", "shielded-receive-address-text", "Shielded");
  await page.getByTestId("platform-receive-toggle").tap();
  await page.getByTestId("platform-receive-qr").waitFor();
  await settle(page);
  await check("platform-receive-qr", "platform-receive-address", "Platform");
  await page.getByTestId("receive-select-dash").tap();
  await requestSheet(page, "1.5");
  await check("request-qr", "request-address-text", "the request sheet");
});

test("B-71, B-77: the kind switch spans the card; the rows are the shared grouped list", async ({ page }, info) => {
  await openReceive(page, "fiat-testnet-dashpay", info.project.name);
  const selector = await box(page.locator(".receive-selector"));
  const card = await box(page.getByTestId("receive-card"));
  expect(Math.abs(selector.x - card.x), "start edge").toBeLessThanOrEqual(0.5);
  expect(Math.abs(selector.x + selector.width - card.x - card.width), "end edge").toBeLessThanOrEqual(0.5);
  // The press around each segment is the shared segmented control's (D-25, another change): here, 36 high.
  for (const id of ["receive-select-dash", "shielded-receive-open", "platform-receive-toggle"]) expect((await box(page.getByTestId(id))).height).toBeGreaterThanOrEqual(36);
  expectGroupedRows(await groupedRows(page.getByTestId("receive-rows")));
  expect(await page.locator("[data-testid=receive-rows] .ph-item").count()).toBe(2);
});

async function requestSheet(page: Page, amount: string) {
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-amount").tap();
  for (const k of amount) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("request-create")).toBeEnabled();
  await page.getByTestId("request-create").tap();
  await page.getByTestId("request-qr").waitFor();
  await settle(page);
}

test("B-39: the request sheet keeps one rhythm: 16 · 8 · 24 · 8", async ({ page }, info) => {
  await openReceive(page, "fiat-testnet-dash-only", info.project.name);
  await requestSheet(page, "1.5");
  const sheet = page.getByTestId("request-sheet");
  const qr = await box(page.getByTestId("request-qr"));
  const ask = await box(page.getByTestId("request-ask"));
  const address = await box(page.getByTestId("request-address-text"));
  const share = await box(page.getByTestId("request-share"));
  const remove = await box(sheet.locator(".request-remove"));
  expectGap(qr, ask, 16, "code → amount");
  expectGap(ask, address, 8, "amount → address");
  expectGap(address, share, 24, "address → Share");
  expectGap(share, remove, 8, "Share → Remove");
  expect(remove.height, "Remove a tap's height").toBeGreaterThanOrEqual(44);
  // The request's primary is the same size and type as every other.
  const font = (id: string) => page.getByTestId(id).evaluate((e) => getComputedStyle(e).fontSize);
  expect(await font("request-share")).toBe("17px");
});

test("B2-27, D-31: on a 375 × 667 phone the request sheet's Share and Remove are both on screen", async ({ page }, info) => {
  await page.setViewportSize({ width: 375, height: 667 });
  await openReceive(page, "fiat-testnet-dash-only", info.project.name);
  await requestSheet(page, "1.5");
  const sheet = page.getByTestId("request-sheet");
  for (const target of [page.getByTestId("request-share"), sheet.locator(".request-remove")]) {
    const b = await box(target);
    expect(b.y, "below the top").toBeGreaterThanOrEqual(0);
    expect(b.y + b.height, "above the bottom edge").toBeLessThanOrEqual(667);
  }
});

test("B-07, B-38: Create waits for an amount, then keeps its look while the first digit is read; its type is the primaries'", async ({ page }, info) => {
  await openReceive(page, "fiat-testnet-dash-only", info.project.name);
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-amount").tap();
  const create = page.getByTestId("request-create");
  // An empty amount makes no request on a phone (main): Create waits for a digit.
  await expect(create).toBeDisabled();
  expect(await create.evaluate((e) => getComputedStyle(e).fontSize)).toBe("17px");
  // Every frame from the key on: once Create can be pressed it never turns grey again, and the other currency
  // never says zero.
  await page.evaluate(() => {
    const w = window as unknown as { __frames: { disabled: boolean; zero: boolean; value: string }[] };
    w.__frames = [];
    const tick = () => {
      const b = document.querySelector<HTMLButtonElement>('[data-testid="request-create"]');
      const field = document.querySelector<HTMLInputElement>('[data-testid="request-amount"]');
      w.__frames.push({ disabled: !!b?.disabled, zero: !!document.querySelector('[data-testid="request-amount-other-zero"]'), value: field?.value ?? "" });
      if (w.__frames.length < 90) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await page.getByTestId("amount-key-1").tap();
  await expect.poll(() => page.evaluate(() => (window as unknown as { __frames: unknown[] }).__frames.length), { timeout: 10_000 }).toBe(90);
  const frames = await page.evaluate(() => (window as unknown as { __frames: { disabled: boolean; zero: boolean; value: string }[] }).__frames);
  // Create can be pressed from the first frame that shows the digit, and stays so while the digit is read.
  const typed = frames.findIndex((f) => f.value !== "");
  expect(typed, "a frame shows the digit").toBeGreaterThanOrEqual(0);
  expect(frames.slice(0, typed).every((f) => f.disabled), "Create waits while the amount is empty").toBe(true);
  expect(frames.slice(typed).filter((f) => f.disabled).length, "frames showing the digit with Create grey").toBe(0);
  // The zero line belongs to the empty field only: none once the key landed.
  const after = frames.slice(frames.findIndex((f) => !f.zero));
  expect(after.filter((f) => f.zero).length, "frames with a zero after the key").toBe(0);
});

test("D-17: copying the address says so on the line itself; no toast covers the rows", async ({ page }, info) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText: async () => undefined, readText: async () => "" } });
  });
  await openReceive(page, "fiat-testnet-dash-only", info.project.name);
  // Any toast that shows at all, however briefly.
  await page.evaluate(() => {
    const w = window as unknown as { __toast: boolean };
    w.__toast = false;
    new MutationObserver(() => void (w.__toast ||= !!document.querySelector(".toast"))).observe(document.body, { childList: true, subtree: true });
  });
  await page.getByTestId("receive-copy-address").tap();
  await expect(page.getByTestId("receive-copy-address").getByTestId("copied")).toBeVisible();
  await expect(page.getByTestId("receive-copy-address-status")).toHaveText("Copied");
  // A toast follows the copy within a frame or two when there is one.
  await page.waitForTimeout(500);
  expect(await page.evaluate(() => (window as unknown as { __toast: boolean }).__toast), "a toast showed").toBe(false);
});

test("Request's amount is the shared amount row: in its track, one frame from empty to typed", async ({ page }, info) => {
  await openReceive(page, "fiat-testnet-dash-only", info.project.name);
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-amount").tap();
  await settle(page);
  const row = page.locator(".request-amount-row");
  const empty = await amountRowBoxes(row);
  expectAmountInTrack(empty);
  for (const k of "1.5") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("request-amount-other")).toBeVisible();
  await settle(page);
  const typed = await amountRowBoxes(row);
  expectAmountInTrack(typed);
  expectSameAmountFrame(empty, typed);
});

test("B-78: the requests sit under the shared group title; a request is named by its note, its day under it", async ({ page }, info) => {
  await openReceive(page, "fiat-testnet-dash-only", info.project.name);
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-amount").tap();
  await page.getByTestId("amount-key-2").tap();
  await page.getByTestId("request-note").tap();
  const note = page.getByTestId("request-note-sheet");
  await note.getByTestId("request-message").fill("Lunch");
  await note.getByTestId("request-note-done").tap();
  await expect(note).toHaveCount(0);
  await page.getByTestId("request-create").tap();
  await page.getByTestId("request-qr").waitFor();
  for (let i = 0; i < 3 && (await page.getByRole("dialog").count()) > 0; i++) {
    await page.keyboard.press("Escape");
    await settle(page);
  }
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const row = page.getByTestId("requests-rows").locator(".request-row").first();
  await expect(row.locator(".request-row-title")).toHaveText("Lunch");
  await expect(row.locator(".request-row-note")).toHaveText(/\b\d{4}\b/);
  const caption = page.locator("#requests-title");
  const look = await caption.evaluate((e) => {
    const s = getComputedStyle(e);
    return { group: e.classList.contains("ph-group-title"), transform: s.textTransform, size: s.fontSize };
  });
  expect(look).toEqual({ group: true, transform: "none", size: "13px" });
  // The caption's words start where the rows' titles do.
  const textX = (l: import("@playwright/test").Locator) =>
    l.evaluate((e) => {
      const r = document.createRange();
      r.selectNodeContents(e);
      return r.getBoundingClientRect().x;
    });
  expect(Math.abs((await textX(caption)) - (await textX(row.locator(".request-row-title"))))).toBeLessThanOrEqual(1);
});

test("B-79: the request's Note row is a card on the canvas sheet, with no halo", async ({ page }, info) => {
  await openReceive(page, "fiat-testnet-dash-only", info.project.name);
  await page.getByTestId("request-fold").tap();
  await page.getByTestId("request-note").waitFor();
  await settle(page);
  const group = page.getByTestId("request-note").locator("xpath=ancestor::*[contains(concat(' ', normalize-space(@class), ' '), ' ph-group ')][1]");
  await expect(group).toHaveCount(1);
  const look = await group.evaluate((g) => {
    const fill = (e: Element | null): string => {
      for (; e; e = e.parentElement) {
        const c = getComputedStyle(e).backgroundColor;
        if (c !== "rgba(0, 0, 0, 0)" && c !== "transparent") return c;
      }
      return "";
    };
    return { group: fill(g), under: fill(g.parentElement), shadow: getComputedStyle(g).boxShadow };
  });
  expect(look.shadow, "no halo").toBe("none");
  expect(look.group, "the card stands on the sheet").not.toBe(look.under);
});
