import { expect, test, type Page } from "@playwright/test";
import { seriousAxeViolations } from "./axe";
import { PAYEE } from "./wallet";
import { fixtureUrl, fontsReady, SHELL_WIDTHS, trackPageErrors } from "./helpers";

// Send's layout on the fixture backend: nothing moves while the form reports on what is typed or
// picked, every way to name the recipient keeps its name and its place in the keyboard order, the
// balances stay one row of tiles that folds to two when the window is narrow, and it mirrors in a
// right-to-left language.

async function openSend(page: Page, { scenario = "funded", lang = "" } = {}) {
  const errors = trackPageErrors(page);
  await page.setViewportSize(SHELL_WIDTHS.default);
  await page.goto(fixtureUrl(scenario, "light", lang ? `&lang=${lang}` : ""));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
  await page.getByTestId("pay-from-core-balance").waitFor();
  await fontsReady(page);
  return errors;
}

const boxes = (page: Page, ids: readonly string[]) => Promise.all(ids.map((id) => page.getByTestId(id).boundingBox()));

const rowTops = async (page: Page) => new Set((await page.getByTestId("pay-from").locator(".pay-from-row").evaluateAll((rows) => rows.map((r) => Math.round(r.getBoundingClientRect().top)))));

test("Send keeps every control where it was while hints, errors, the fee and a balance's reason come and go", async ({ page }) => {
  const errors = await openSend(page);
  const field = page.getByTestId("pay-address");
  const amount = page.getByTestId("pay-amount");
  const all = ["pay-contacts", "pay-scan-image", "pay-amount", "pay-max", "pay-subtract-fee", "pay-from-core", "pay-from-mixed", "pay-add-note-toggle", "pay-add-recipient", "pay-more-options-toggle", "pay-continue"] as const;
  const before = await boxes(page, all);
  const fieldBox = await field.boundingBox();
  for (const box of before) expect(box).not.toBeNull();

  await field.focus();
  await expect(page.getByTestId("pay-scan").locator(".pay-scan-hint")).toHaveCSS("opacity", "1");
  expect(await boxes(page, all), "the paste hint").toEqual(before);

  await field.fill("not an address");
  await expect(field).toHaveAttribute("aria-invalid", "true");
  expect(await boxes(page, all), "an address error").toEqual(before);
  expect(await field.boundingBox(), "the field under its own error").toEqual(fieldBox);

  await field.fill(PAYEE);
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  expect(await boxes(page, all), "a recipient").toEqual(before);

  await amount.fill("99999");
  await expect(amount).toHaveAttribute("aria-invalid", "true");
  expect(await boxes(page, all), "an amount error").toEqual(before);

  await amount.fill("0.5");
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-subtract-fee").check();
  await page.getByTestId("pay-fee-line").waitFor();
  expect(await boxes(page, all), "the fee and the total").toEqual(before);

  // A balance that cannot pay says why on the line under the tiles, which is kept for it.
  const kept = ["pay-contacts", "pay-amount", "pay-from-core", "pay-from-mixed", "pay-add-note-toggle"] as const;
  const keptBefore = await boxes(page, kept);
  await page.getByTestId("pay-from-mixed").getByRole("radio").check();
  const said = page.getByTestId("pay-from-said");
  await expect(said.getByTestId("pay-from-mixed-reason")).toBeVisible();
  await expect(page.getByTestId("pay-from-mixed").getByRole("radio")).toHaveAccessibleDescription(/mixed/i);
  expect(await boxes(page, kept), "a balance's reason").toEqual(keptBefore);
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await expect(said.getByTestId("pay-from-mixed-reason")).toHaveCount(0);
  expect(await boxes(page, kept), "back on the Dash wallet").toEqual(keptBefore);
  expect(errors).toEqual([]);
});

for (const scenario of ["funded", "shielded-held"] as const) {
  test(`a Dash address keeps the balances where they are whichever one pays (${scenario})`, async ({ page }) => {
    const errors = await openSend(page, { scenario });
    await page.getByTestId("pay-address").fill(PAYEE);
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    const tiles = ["pay-from-core", "pay-from-mixed", "pay-from-shielded", "pay-from-platform"] as const;
    const amount = page.getByTestId("pay-amount");
    const warning = page.getByTestId("pay-route-warning");
    const pick = (source: string) => page.getByTestId(`pay-from-${source}`).getByRole("radio").check();
    const amountTop = async () => (await amount.boundingBox())!.y;
    await pick("core");
    await expect(page.getByTestId("pay-subtract-fee")).toBeVisible();
    const before = await boxes(page, tiles);
    for (const box of before) expect(box).not.toBeNull();
    const top = await amountTop();

    for (const source of ["shielded", "platform"] as const) {
      await pick(source);
      await expect(warning).toHaveCount(0);
      // The fee can come out of the amount from the Dash wallet and from Shielded.
      await expect(page.getByTestId("pay-subtract-fee")).toHaveCount(source === "shielded" ? 1 : 0);
      expect(await boxes(page, tiles), `${source} picked`).toEqual(before);
      expect(await amountTop(), `the amount with ${source} picked`).toBe(top);

      await amount.fill("abc");
      await expect(amount).toHaveAttribute("aria-invalid", "true");
      expect(await boxes(page, tiles), `${source}: an amount error`).toEqual(before);
      await amount.fill("0.5");
      await expect(amount).toHaveAttribute("aria-invalid", "false");
      expect(await boxes(page, tiles), `${source}: an amount`).toEqual(before);

      if (source === "shielded") {
        const held = page.getByTestId("pay-shielded-held");
        await expect(held).toHaveCount(scenario === "shielded-held" ? 1 : 0);
        if (scenario === "shielded-held") {
          const last = before[before.length - 1]!;
          expect((await held.boundingBox())!.y, "what is held, under the tiles").toBeGreaterThanOrEqual(last.y + last.height);
        }
      }

      await pick("mixed");
      await expect(warning).toHaveCount(0);
      expect(await boxes(page, tiles), `Mixed after ${source}`).toEqual(before);
      await pick("core");
      await expect(page.getByTestId("pay-subtract-fee")).toBeVisible();
      expect(await boxes(page, tiles), `the Dash wallet after ${source}`).toEqual(before);
    }
    expect(errors).toEqual([]);
  });
}

test("every way to name the recipient keeps its name, takes the keyboard in reading order and still works", async ({ page }) => {
  const errors = await openSend(page);
  const sources = [
    ["pay-contacts", "Contacts"],
    ["pay-address-book", "Address book…"],
    ["pay-myself", "Myself"],
    ["pay-scan-camera", "Camera"],
    ["pay-scan-screen", "Screen"],
    ["pay-scan-image", "Image"],
  ] as const;
  for (const [id, name] of sources) {
    const button = page.getByTestId(id);
    await expect(button, id).toHaveAccessibleName(name);
    const box = (await button.boundingBox())!;
    expect(Math.min(box.width, box.height), `${id}: a target of 24 px or more`).toBeGreaterThanOrEqual(24);
  }
  await expect(page.getByRole("group", { name: "Scan a QR code" })).toBeVisible();
  expect(await seriousAxeViolations(page)).toEqual([]);

  await page.getByTestId("pay-contacts").focus();
  for (const [id] of sources.slice(1)) {
    await page.keyboard.press("Tab");
    await expect(page.getByTestId(id), `${id} takes focus next`).toBeFocused();
  }
  await page.keyboard.press("Tab");
  await expect(page.getByRole("combobox", { name: "Send to" })).toBeFocused();

  await page.getByTestId("pay-myself").focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("transfer-body")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("transfer-body")).toHaveCount(0);

  await page.getByTestId("pay-address-book").click();
  await expect(page.getByRole("dialog")).toBeVisible();
  expect(errors).toEqual([]);
});

test("any balance is a row of its own over the four balances in one row, each name and amount on a line of its own, and two to a row in a narrow window", async ({ page }) => {
  const errors = await openSend(page, { scenario: "coinjoin-mixing" });
  const from = page.getByTestId("pay-from");
  await expect(from.getByRole("radio")).toHaveCount(5);
  expect((await rowTops(page)).size, "any balance, then one row at the default width").toBe(2);
  const oneLine = () => from.locator(".pay-from-name, .pay-from-balance").evaluateAll((els) => els.filter((el) => el.getBoundingClientRect().height > parseFloat(getComputedStyle(el).lineHeight) * 1.5).map((el) => el.textContent));
  expect(await oneLine(), "no name or amount wraps").toEqual([]);

  await page.setViewportSize(SHELL_WIDTHS.narrow);
  await expect.poll(async () => (await rowTops(page)).size, { message: "any balance, then two rows in the narrow window" }).toBe(3);
  expect(await oneLine(), "no name or amount wraps when narrow").toEqual([]);
  const overflow = await page.getByTestId("pay-address-form").evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(overflow, "nothing runs past the card").toBeLessThanOrEqual(0);
  const card = (await page.getByTestId("pay-address-form").boundingBox())!;
  for (const id of ["pay-contacts", "pay-scan-image", "pay-subtract-fee", "pay-more-options-toggle", "pay-continue"]) {
    const box = (await page.getByTestId(id).boundingBox())!;
    expect(box.x, `${id}: inside the card`).toBeGreaterThanOrEqual(card.x);
    expect(box.x + box.width, `${id}: inside the card`).toBeLessThanOrEqual(card.x + card.width);
  }
  expect(errors).toEqual([]);
});

// A Platform address starts on its own balance, a Shielded one on any balance. The amount stands above the tiles whichever
// balance is picked: they and what is above them stay where they are.
const OWN_BALANCE = [
  ["Shielded", "shielded", "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2", "funded"],
  ["Shielded", "shielded", "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2", "shielded-held"],
  ["Platform", "platform", "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h", "funded"],
] as const;

for (const [kind, own, address, scenario] of OWN_BALANCE) {
  test(`a ${kind} address keeps the balances where they are and the amount above them whichever one is picked (${scenario})`, async ({ page }) => {
    const errors = await openSend(page, { scenario });
    const places = ["pay-amount", "pay-from-core", "pay-from-platform"] as const;
    const blank = await boxes(page, places);
    await page.getByTestId("pay-address").fill(address);
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    const sources = ["core", "mixed", "shielded", "platform"] as const;
    const kept = ["pay-contacts", "pay-scan-image", "pay-recipient", ...sources.map((s) => `pay-from-${s}`)];
    const start = own === "shielded" ? "auto" : own;
    const radio = (source: string) => page.getByTestId(`pay-from-${source}`).getByRole("radio");
    const amount = page.getByTestId("pay-amount");
    await expect(radio(start)).toBeChecked();
    expect((await boxes(page, places)).map((b) => b!.y), "the address read").toEqual(blank.map((b) => b!.y));
    const before = await boxes(page, kept);
    for (const box of before) expect(box).not.toBeNull();
    const amountTop = async () => (await amount.boundingBox())!.y;
    const top = await amountTop();

    for (const source of sources) {
      if (source === start) continue;
      await radio(source).check();
      const paysHere = own === "shielded" && (source === "core" || source === "shielded");
      await expect(page.getByTestId(`pay-from-${source}-next`)).toHaveCount(paysHere ? 0 : 1);
      expect(await boxes(page, kept), `${source} picked`).toEqual(before);
      expect(await amountTop(), `the amount with ${source} picked`).toBe(top);
      await radio(start).check();
      await expect(amount).toBeVisible();
      expect(await boxes(page, kept), `${start} after ${source}`).toEqual(before);
    }

    await amount.fill("abc");
    await expect(amount).toHaveAttribute("aria-invalid", "true");
    expect(await boxes(page, kept), "an amount error").toEqual(before);
    await amount.fill("0.1");
    await expect(amount).toHaveAttribute("aria-invalid", "false");
    expect(await boxes(page, kept), "an amount").toEqual(before);

    const last = before[before.length - 1]!;
    const under = last.y + last.height;
    expect((await page.getByTestId("pay-continue").boundingBox())!.y, "Review under the tiles").toBeGreaterThan(under);
    if (own === "shielded") {
      const memoTop = (await page.getByTestId("pay-shielded-memo").boundingBox())!.y;
      expect(memoTop, "the memo under the tiles").toBeGreaterThan(under);
      const held = page.getByTestId("pay-shielded-held");
      await expect(held).toHaveCount(scenario === "shielded-held" ? 1 : 0);
      if (scenario === "shielded-held") {
        const heldTop = (await held.boundingBox())!.y;
        expect(heldTop, "what is held, under the tiles").toBeGreaterThanOrEqual(under);
        expect(heldTop, "what is held, above the memo").toBeLessThan(memoTop);
      }
    }
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

// A balance that pays through another ends the card sooner. In a window too short for the card,
// scrolled to its end, the page keeps the room the card took: it does not scroll back and move
// the tiles under the pointer.
for (const [kind, address] of [["Dash", PAYEE], ["Shielded", OWN_BALANCE[0][2]], ["Platform", OWN_BALANCE[2][2]]] as const) {
  test(`a ${kind} address in a short window scrolled to its end keeps the balances under the pointer whichever one is picked`, async ({ page }) => {
    const errors = await openSend(page);
    await page.setViewportSize(SHELL_WIDTHS.narrow);
    await page.getByTestId("pay-address").fill(address);
    await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
    const sources = ["core", "mixed", "shielded", "platform"] as const;
    const tiles = sources.map((s) => `pay-from-${s}`);
    const scroller = page.getByTestId("page-pay");
    const scrolled = () => scroller.evaluate((el) => el.scrollTop);
    await scroller.evaluate((el) => el.scrollTo(0, el.scrollHeight));
    const top = await scrolled();
    expect(top, "the card is taller than the window").toBeGreaterThan(0);
    const before = await boxes(page, tiles);
    for (const box of before) expect(box).not.toBeNull();
    // A click as the pointer makes it: the page is not scrolled to bring the tile into view first.
    for (const source of [...sources, ...sources]) {
      const radio = page.getByTestId(`pay-from-${source}`).getByRole("radio");
      await radio.evaluate((el: HTMLInputElement) => el.click());
      await expect(radio).toBeChecked();
      expect(await boxes(page, tiles), `${source} picked`).toEqual(before);
      expect(await scrolled(), `the page with ${source} picked`).toBe(top);
    }
    expect(errors).toEqual([]);
  });
}

test("Send mirrors in a right-to-left language", async ({ page }) => {
  const errors = await openSend(page, { lang: "ar" });
  const right = async (id: string) => { const b = (await page.getByTestId(id).boundingBox())!; return Math.round(b.x + b.width); };
  const left = async (id: string) => Math.round((await page.getByTestId(id).boundingBox())!.x);
  const rowRight = await right("pay-recipient");
  expect(await right("pay-from-core"), "the first balance on the rows' starting edge").toBe(rowRight);
  expect(await right("pay-add-note-toggle"), "the first option on the rows' starting edge").toBe(rowRight);
  expect(await left("pay-scan-image"), "the ways to name a recipient end the row").toBe(await left("pay-recipient"));
  expect(await left("pay-contacts")).toBeGreaterThan(await left("pay-scan-image"));
  expect(await left("pay-continue"), "Review ends the footer").toBe(await left("pay-recipient"));
  expect(errors).toEqual([]);
});
