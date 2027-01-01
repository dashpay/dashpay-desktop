import { expect, test, type Page } from "./base";
import { expectGroupedRows, groupedRows } from "./listGeometry";
import { openPhone, raiseKeyboard, settle } from "./phone";
import { box, expectSameBox } from "./stateGeometry";
import { amountRowBoxes, expectAmountInTrack, expectSameAmountFrame } from "./moneyGeometry";
import { expectOneReviewLayout, expectRowReads, reviewLayout } from "./reviewGeometry";
import { sendFromDash } from "../helpers";

// Send on a phone (audit B): the recipient field draws one ring; its suggestions list each person
// once, in one column, at body size, over the form; Options and Advanced are grouped lists on the
// canvas, sized to their rows; the address book's title is one line over the shared search; the
// scanner's header is the app's; a pay link's label names who is paid; every outcome's mark is one
// size and the sent actions read top to bottom.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function openSend(page: Page, project: string, scenario = "fiat-testnet-dashpay") {
  await openPhone(page, scenario, "light", "", os(project));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").waitFor();
  await settle(page);
}

test("B-10: the focused recipient field is one control with one ring", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.getByTestId("pay-address").tap();
  await settle(page);
  const input = await page.getByTestId("pay-address").evaluate((e) => {
    const s = getComputedStyle(e);
    return { shadow: s.boxShadow, background: s.backgroundColor, border: s.borderTopWidth };
  });
  expect(input.shadow, "the input draws no ring of its own").toBe("none");
  expect(input.background, "nor a box").toBe("rgba(0, 0, 0, 0)");
  expect(input.border).toBe("0px");
});

test("B-32, B-33, B-34: each person once, one leading column, body-size names, sentence-case headings, over the form", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.getByTestId("pay-address").tap();
  const popover = page.getByTestId("pay-recipient-popover");
  await expect(popover.locator("[role=option]").first()).toBeVisible();
  await settle(page);
  const shown = await popover.evaluate((el) => {
    const rows = [...el.querySelectorAll<HTMLElement>(".pay-shortcut, [role=option]")];
    return {
      contacts: [...el.querySelectorAll<HTMLElement>("[role=option][data-contact]")].map((o) => o.dataset.contact!),
      leads: rows.map((r) => r.firstElementChild!.getBoundingClientRect().width),
      // Where the text starts: everything after the leading picture or glyph.
      texts: rows.map((r) => {
        const range = document.createRange();
        range.setStartAfter(r.firstElementChild!);
        range.setEndAfter(r.lastChild!);
        return [...range.getClientRects()].filter((q) => q.width > 0).reduce((m, q) => Math.min(m, q.left), Infinity);
      }),
      names: [...el.querySelectorAll<HTMLElement>("[role=option] :is(.contact-row-name, .pay-frequent-name), .pay-shortcut")].map((n) => getComputedStyle(n).fontSize),
      headings: [...el.querySelectorAll<HTMLElement>(".pay-option-heading")].map((h) => ({ text: h.textContent!, size: getComputedStyle(h).fontSize, weight: getComputedStyle(h).fontWeight })),
      shadow: getComputedStyle(el).boxShadow,
    };
  });
  expect(new Set(shown.contacts).size, `listed twice: ${shown.contacts}`).toBe(shown.contacts.length);
  for (const w of shown.leads) expect(w, "leading column").toBe(40);
  for (const x of shown.texts) expect(Math.abs(x - shown.texts[0]), "text at one x").toBeLessThanOrEqual(0.5);
  for (const s of shown.names) expect(s, "names at body size").toBe("17px");
  for (const h of shown.headings) {
    expect(h.text, "sentence case").toMatch(/^\S+(?: [^A-Z]+)*$/);
    expect(h.size).toBe("13px");
    expect(Number(h.weight)).toBeGreaterThanOrEqual(600);
  }
  expect(shown.shadow, "the list floats over the form").not.toBe("none");
});

test("B-35, B-36: Options and Advanced are grouped lists on the canvas, sized to their rows", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-options-fold").tap();
  const options = page.getByTestId("pay-options-fold-sheet");
  await expect(options).toBeVisible();
  await settle(page);
  const viewport = page.viewportSize()!;
  const rows = await box(page.getByTestId("pay-options-rows"));
  const sheet = await box(options);
  // No more than the sheet's padding and the home indicator under the last row.
  expect(sheet.y + sheet.height - (rows.y + rows.height), "room under the rows").toBeLessThanOrEqual(80);
  expect(sheet.height, "not full height").toBeLessThan(viewport.height * 0.6);
  expectGroupedRows(await groupedRows(page.getByTestId("pay-options-rows")));
  await page.getByTestId("pay-more-options-toggle").tap();
  await expect(page.getByTestId("fee-row")).toBeVisible();
  await settle(page);
  const advanced = page.getByTestId("pay-more-options");
  expectGroupedRows(await groupedRows(advanced));
  // Coins, while the wallet picks them: what it uses, no chevron, the values in one column.
  await expect(page.getByTestId("coin-choose")).toContainText("Automatic");
  await expect(page.getByTestId("coin-choose").locator(".ph-item-chevron")).toBeHidden();
  const valueEnd = async (id: string) => {
    const b = await box(page.getByTestId(id).locator(".ph-item-value"));
    return b.x + b.width;
  };
  expect(Math.abs((await valueEnd("coin-choose")) - (await valueEnd("fee-row"))), "values end in one column").toBeLessThanOrEqual(0.5);
  // The unsigned transaction is a row with its chevron at the end, opening its own sheet.
  const psbt = page.getByTestId("pay-advanced-psbt");
  await expect(psbt.locator(".ph-item-chevron")).toBeVisible();
  await psbt.tap();
  await expect(page.getByTestId("pay-advanced-psbt-sheet")).toBeVisible();
  await expect(page.getByTestId("pay-create-psbt")).toBeVisible();
});

test("B-69: the scanner's Close and title sit where every screen's back button and title do", async ({ page }, info) => {
  await openSend(page, info.project.name);
  const back = await box(page.getByTestId("compact-back"));
  const title = await box(page.getByTestId("compact-title"));
  await page.getByTestId("pay-scan-open").tap();
  await page.getByTestId("pay-scanner-close").waitFor();
  await settle(page);
  const close = await box(page.getByTestId("pay-scanner-close"));
  expectSameBox(back, close, "Close where Back is");
  const scanTitle = await box(page.locator(".scan-screen .scan-title"));
  expect(Math.abs(scanTitle.y + scanTitle.height / 2 - (title.y + title.height / 2)), "title on one line").toBeLessThanOrEqual(0.5);
  const retry = page.locator(".scan-screen .scan-retry");
  if (await retry.count()) {
    await expect(retry).toHaveText(/^Try again$|^Open Settings$/);
    expect(await retry.evaluate((e) => getComputedStyle(e).fontSize)).toBe("17px");
  }
});

test("B-90: Options says a pay link's note itself; the chip keeps the wallet's own word for the recipient, never the link's label", async ({ page }, info) => {
  await openPhone(page, "fiat-testnet-dashpay", "light", "", os(info.project.name));
  await page.evaluate(`window.__dwFixture.deliverLinks([{kind:'pay',uri:{address:'${ADDRESS}',amount:50000000,label:'Corner Shop',message:'Invoice 12',memo:null},username:null}])`);
  await expect(page.getByTestId("pay-recipient-kind")).toHaveText("Dash address");
  await expect(page.getByTestId("pay-recipient-chip")).not.toContainText("Corner Shop");
  await expect(page.getByTestId("pay-options-fold")).toContainText("Invoice 12");
});

async function result(page: Page, project: string, broadcast: string | null) {
  await openSend(page, project);
  if (broadcast) await page.evaluate(`window.__dwFixture.world.send.broadcast=${JSON.stringify(broadcast)}`);
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  const send = page.getByTestId("pay-confirm-send");
  await expect(send).toBeEnabled({ timeout: 15_000 });
  await send.tap();
  await page.getByTestId("pay-result").waitFor();
  await settle(page);
}

test("Status unknown keeps its Close on a phone, as main: the user does not know if money left", async ({ page }, info) => {
  await result(page, info.project.name, "unknown");
  await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
  const close = page.getByTestId("pay-result-close");
  await expect(close).toBeVisible();
  await expect(close).toBeEnabled();
  await close.tap();
  await expect(page.getByTestId("pay-result")).toHaveCount(0);
});

for (const outcome of ["sent", "rejected", "unknown"] as const)
  test(`B-28, D-60: every outcome's mark is one size (${outcome})${outcome === "sent" ? "; its actions read top to bottom" : ""}`, async ({ page }, info) => {
    await result(page, info.project.name, outcome === "sent" ? null : outcome);
    const mark = await box(page.locator(".result > :is(svg.success-mark, .vbadge):visible"));
    expect({ width: mark.width, height: mark.height }).toEqual({ width: 64, height: 64 });
    if (outcome !== "sent") return;
    const order = await page.getByTestId("pay-result").locator(".sheet-actions .dash-button").evaluateAll((bs) => bs.map((b) => ({ id: (b as HTMLElement).dataset.testid, y: b.getBoundingClientRect().y })));
    expect(order.map((b) => b.id), "reading order").toEqual(["pay-result-view", "pay-result-close"]);
    expect(order[0].y).toBeLessThan(order[1].y);
  });

test("a refusal's Details open under its reason, never over it, inside the gutters; the code reads as a review row", async ({ page }, info) => {
  await result(page, info.project.name, "rejected");
  await page.getByTestId("pay-result-error-toggle").tap();
  await expect(page.getByTestId("pay-result-error-code")).toContainText("bad-txns-inputs-missingorspent");
  await settle(page);
  const said = await box(page.getByTestId("pay-result-text"));
  const panel = await box(page.getByTestId("pay-result-error"));
  expect(said.y + said.height, "the reason above its Details").toBeLessThanOrEqual(panel.y);
  await expect(page.getByTestId("pay-result-text")).toBeInViewport({ ratio: 1 });
  const width = page.viewportSize()!.width;
  expect(panel.x, "inside the start gutter").toBeGreaterThanOrEqual(16 - 0.5);
  expect(panel.x + panel.width, "inside the end gutter").toBeLessThanOrEqual(width - 16 + 0.5);
  const m = await reviewLayout(page.getByTestId("pay-result-error-panel"));
  expect(m.rows.map((r) => r.label)).toEqual(["Error code"]);
  for (const row of m.rows) {
    expect(Math.abs(row.labelStart - m.card.textStart), "label on the card's start").toBeLessThanOrEqual(0.5);
    expect(Math.abs(row.valueEnd - m.card.textEnd), "value on the card's end").toBeLessThanOrEqual(0.5);
    expect(Math.abs(row.valueCentre - row.labelCentre), `label on its value's centre ${JSON.stringify(row)}`).toBeLessThanOrEqual(1);
  }
});

test("B2-29: a result's facts read as the review's rows", async ({ page }, info) => {
  await result(page, info.project.name, "unknown");
  const m = await reviewLayout(page.locator(".result-facts"));
  expect(m.rows.map((r) => r.label)).toEqual(["Network fee", "Transaction ID"]);
  for (const row of m.rows) {
    expect(Math.abs(row.labelStart - m.card.textStart), `${row.label}: label on the card's start`).toBeLessThanOrEqual(0.5);
    expectRowReads(row, m);
    expect(row.overflow, `${row.label}: inside the card`).toBeLessThanOrEqual(0.5);
  }
});

for (const [width, scale] of [[360, "1"], [390, "1"], [360, "1.3"], [390, "1.3"]] as const)
  test(`Myself's suggestion row at ${width} wide, text size ${scale}: its words whole, never a broken word`, async ({ page }, info) => {
    await page.setViewportSize({ width, height: 800 });
    await openPhone(page, "fiat-testnet-dashpay", "light", `&textScale=${scale}`, os(info.project.name));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").tap();
    const row = page.getByTestId("pay-shortcut-myself");
    await expect(row).toHaveText("Move between my balances");
    await settle(page);
    const m = await row.evaluate((el) => {
      const text = [...el.childNodes].find((n) => n.nodeType === Node.TEXT_NODE && n.textContent!.trim())!;
      const range = document.createRange();
      range.selectNodeContents(text);
      const rects = [...range.getClientRects()].filter((r) => r.width > 0);
      // Each line's first and last characters: a line never ends or starts inside a word.
      const words = new Set<string>();
      const all = text.textContent!;
      let line = "";
      let top = -1;
      for (let i = 0; i < all.length; i++) {
        const r = document.createRange();
        r.setStart(text, i);
        r.setEnd(text, i + 1);
        const box = r.getBoundingClientRect();
        if (box.width === 0) continue;
        if (top >= 0 && Math.abs(box.top - top) > 2) { words.add(line); line = ""; }
        top = box.top;
        line += all[i];
      }
      words.add(line);
      return { lines: new Set(rects.map((r) => Math.round(r.top))).size, parts: [...words].map((w) => w.trim()), scroll: el.scrollWidth, client: el.clientWidth };
    });
    console.log(`MYSELF ${info.project.name} ${width} ${scale}: ${m.lines} line(s) ${JSON.stringify(m.parts)}`);
    expect(m.scroll, "nothing cut").toBeLessThanOrEqual(m.client + 0.5);
    for (const part of m.parts) expect(["Move", "between", "my", "balances"].join(" ").includes(part) && part.split(" ").every((w) => ["Move", "between", "my", "balances"].includes(w)), `"${part}" is whole words`).toBe(true);
    if (scale === "1") expect(m.lines, "one line at text size 1").toBe(1);
  });

test("B-75: right to left, the rows' chevrons point to the start", async ({ page }, info) => {
  await openPhone(page, "fiat-testnet-dashpay", "light", "&lang=ar", os(info.project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-from-fold").waitFor();
  await settle(page);
  for (const id of ["pay-from-fold", "pay-options-fold"]) {
    const transform = await page.getByTestId(id).locator(".ph-item-chevron, .fold-row-chevron").first().evaluate((e) => getComputedStyle(e).transform);
    expect(transform, id).toMatch(/^matrix\(-1,/);
  }
});

test("Send's amount is the shared amount row: in its track, one frame from empty to typed and to an error", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("amount-keypad").waitFor();
  await settle(page);
  const row = page.locator(".pay-amount-row");
  const empty = await amountRowBoxes(row);
  expectAmountInTrack(empty);
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await settle(page);
  const typed = await amountRowBoxes(row);
  expectAmountInTrack(typed);
  expectSameAmountFrame(empty, typed);
  // An amount past the balance: said in the other currency's line, the row's frame unchanged.
  for (let i = 0; i < 4; i++) await page.getByTestId("amount-key-delete").tap();
  for (const k of "9000") await page.getByTestId(`amount-key-${k}`).tap();
  await expect(row.locator(".field-error")).toBeVisible();
  await settle(page);
  expectSameAmountFrame(empty, await amountRowBoxes(row));
});

test("B-03: Send with Face ID → sending: the sheet and its button keep their boxes; the button says it with a spinner", async ({ page }, info) => {
  await openPhone(page, "fiat-testnet-dashpay", "light", "&hold=draft_broadcast", os(info.project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  const send = page.getByTestId("pay-confirm-send");
  await expect(send).toBeEnabled({ timeout: 15_000 });
  await settle(page);
  const sheet = await box(page.getByTestId("pay-confirm"));
  const button = await box(send);
  await send.tap();
  await expect(send).toHaveAttribute("aria-busy", "true");
  await settle(page);
  expectSameBox(sheet, await box(page.getByTestId("pay-confirm")), "the sheet");
  expectSameBox(button, await box(send), "the button");
  await expect(send).toBeDisabled();
  await expect(send.locator(".spinner")).toBeVisible();
  await expect(send).toContainText("Sending");
  await expect(page.getByTestId("pay-confirm").getByRole("status").filter({ hasText: "Sending…" })).toHaveCount(1);
  // B-04: the footer is the sheet's own surface, not a band of another colour.
  const colours = await page.getByTestId("pay-confirm").evaluate((s) => [getComputedStyle(s).backgroundColor, getComputedStyle(s.querySelector(".confirm .sheet-actions")!).backgroundColor]);
  expect(colours[1], "footer surface").toBe(colours[0]);
});

test("B-09: From alone on the Platform route keeps its four corners", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-fold-sheet").waitFor();
  await page.getByText("Platform balance", { exact: true }).first().tap();
  await expect(page.getByTestId("pay-options")).toHaveCount(0);
  await settle(page);
  const radii = await page.getByTestId("pay-from-fold").evaluate((e) => {
    const s = getComputedStyle(e);
    return [s.borderTopLeftRadius, s.borderTopRightRadius, s.borderBottomLeftRadius, s.borderBottomRightRadius].map(parseFloat);
  });
  for (const r of radii) expect(r, `corners ${radii}`).toBeGreaterThan(0);
});

// A routed payment's review and its pending sheet mark their one amount (`data-headline`),
// drawn as the row's other values.
async function expectHeadline(sheet: import("@playwright/test").Locator, amountTestId: string) {
  const headline = sheet.locator("[data-headline]");
  await expect(headline).toHaveCount(1);
  await expect(headline).toHaveText((await sheet.getByTestId(amountTestId).locator("bdi").first().innerText()).trim());
  const sizes = await sheet.getByTestId(amountTestId).evaluate((dd) => [getComputedStyle(dd).fontSize, getComputedStyle(dd.querySelector("[data-headline]")!).fontSize]);
  expect(sizes[1], "drawn as the row's values").toBe(sizes[0]);
}

test("a routed payment's review marks its headline amount", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.getByTestId("pay-from-fold").tap();
  await page.getByTestId("pay-from-fold-sheet").waitFor();
  await page.getByText("Shielded balance", { exact: true }).first().tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
  await page.getByTestId("pay-continue").tap();
  const sheet = page.getByTestId("pay-route-sheet");
  await expect(sheet.getByTestId("pay-route-confirm-amount")).toBeVisible();
  await expectHeadline(sheet, "pay-route-confirm-amount");
  // Its Total row is marked: label and figure, the amount and the fee summed.
  const total = sheet.locator(".detail-row.review-summary-total");
  await expect(total).toHaveCount(1);
  await expect(total.locator("dt.detail-label")).toHaveText("Total");
  const figure = async (id: string) => Number((await sheet.getByTestId(id).locator("bdi").first().innerText()).replace(/[^\d.]/g, ""));
  const sum = (await figure("pay-route-confirm-amount")) + (await figure("pay-route-fee"));
  expect(Math.abs(Number((await total.locator("dd.detail-value > bdi").innerText()).replace(/[^\d.]/g, "")) - sum), "Total = amount + fee").toBeLessThan(1e-9);
});

for (const scale of ["1", "1.3"])
  test(`the Shielded route's review at text size ${scale}: one review layout, who is paid whole, no Back under the ×`, async ({ page }, info) => {
    await openPhone(page, "fiat-testnet-dashpay", "light", `&textScale=${scale}`, os(info.project.name));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-from-fold").tap();
    await page.getByTestId("pay-from-fold-sheet").waitFor();
    await page.getByText("Shielded balance", { exact: true }).first().tap();
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("pay-amount").tap();
    for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
    await page.getByTestId("pay-continue").tap();
    const sheet = page.getByTestId("pay-route-sheet");
    await expect(sheet.getByTestId("pay-route-confirm-amount")).toBeVisible();
    await settle(page);
    await expectOneReviewLayout(sheet.locator(".review-rows"));
    const to = sheet.getByTestId("pay-route-confirm-to");
    await expect(to.locator(".address-line")).toHaveText(ADDRESS);
    await expect(to.locator(".address-line-head"), "no cut drawn over who is paid").not.toHaveAttribute("data-cut");
    await expect(sheet.getByTestId("pay-route-back"), "the × goes back").toHaveCount(0);
  });

test("a pending two-step payment's sheet marks its headline amount", async ({ page }, info) => {
  await openPhone(page, "two-step-ready", "light", "", os(info.project.name));
  await page.locator('[data-txid="route:route-1"]').tap();
  const sheet = page.getByTestId("route-sheet");
  await expect(sheet.getByTestId("route-sheet-amount")).toBeVisible();
  await expectHeadline(sheet, "route-sheet-amount");
  // Step 2's fee is an estimate Finish's grant caps: the one figure is that cap, exact and "up to",
  // with no fee row of its own.
  const v = await page.evaluate(() => Object.values(window.__dwFixture!.world.sendRoutes!)[0][0]);
  const cap = v.amountDuffs + Math.max(v.step2FeeDuffs * 10, 10_000);
  const duffs = async (id: string) => Math.round(Number((await sheet.getByTestId(id).locator("bdi").innerText()).replace(/[^\d.]/g, "")) * 1e8);
  const total = sheet.locator(".detail-row.review-summary-total");
  await expect(total).toHaveCount(1);
  await expect(total.locator("dt.detail-label")).toHaveText("Total, up to");
  expect(await duffs("route-sheet-total"), "Total = amount + the capped fee").toBe(cap);
  await expect(sheet.getByTestId("route-sheet-fee")).toHaveCount(0);
});

test("B2-24: an unfinished payment's sheet is a review card, Pending in history's chip", async ({ page }, info) => {
  await openPhone(page, "two-step-moving", "light", "", os(info.project.name));
  await page.locator('[data-txid="route:route-1"]').tap();
  const sheet = page.getByTestId("route-sheet");
  const chip = sheet.getByTestId("route-sheet-pending");
  await expect(chip).toBeVisible();
  await settle(page);
  const m = await reviewLayout(sheet.locator(".review-rows"));
  expect(m.rows.length).toBe(2);
  for (const row of m.rows) {
    expect(Math.abs(row.labelStart - m.card.textStart), `${row.label}: label on the card's start`).toBeLessThanOrEqual(0.5);
    expectRowReads(row, m);
  }
  const [card, pill] = await Promise.all([
    sheet.getByTestId("route-sheet-facts").evaluate((e) => getComputedStyle(e).backgroundColor),
    chip.evaluate((e) => { const s = getComputedStyle(e); return { bg: s.backgroundColor, size: s.fontSize }; }),
  ]);
  expect(card, "a card").not.toBe("rgba(0, 0, 0, 0)");
  expect(pill.bg, "a tinted chip").not.toBe("rgba(0, 0, 0, 0)");
});

for (const [width, height, keyboard] of [[375, 667, 260], [360, 640, 300]] as const)
  test(`an unfinished payment's passphrase on a ${width} × ${height} phone: Authorize and Cancel stay above the keyboard`, async ({ page }, info) => {
    await page.setViewportSize({ width, height });
    await openPhone(page, "two-step-ready", "light", "&unlock=passphrase", os(info.project.name));
    await page.locator('[data-txid="route:route-1"]').tap();
    const sheet = page.getByTestId("route-sheet");
    await sheet.getByTestId("route-sheet-finish").tap();
    const field = sheet.locator('input[type="password"]');
    await field.waitFor();
    await field.tap();
    await raiseKeyboard(page, os(info.project.name), keyboard, { width, height });
    await settle(page);
    const visible = await page.evaluate(() => window.innerHeight);
    for (const id of ["grant-sheet-submit", "grant-sheet-cancel"]) {
      const b = await box(sheet.getByTestId(id));
      expect(b.y + b.height, `${id} above the keyboard (visible height ${visible})`).toBeLessThanOrEqual(visible);
    }
  });

test("an armed two-step payment's sheet shows no Finish bound: the engine sends step 2 under its own grant", async ({ page }, info) => {
  await openPhone(page, "two-step-ready-armed", "light", "", os(info.project.name));
  await page.locator('[data-txid="route:route-1"]').tap();
  const sheet = page.getByTestId("route-sheet");
  await expect(sheet.getByTestId("route-sheet-amount")).toBeVisible();
  await expect(sheet.getByTestId("route-sheet-finish")).toHaveCount(0);
  await expect(sheet.locator(".review-summary-total")).toHaveCount(0);
  await expect(sheet.getByTestId("route-sheet-fee")).toHaveCount(0);
});

test("B-16, D-18: on a small phone with the keypad up, the form fades under the footer and Options scrolls clear of it", async ({ page }, info) => {
  await page.setViewportSize({ width: 375, height: 667 });
  await openSend(page, info.project.name);
  await page.getByTestId("pay-address").fill(ADDRESS);
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await settle(page);
  const footer = page.locator(".pay-panel > .pay-footer");
  const fade = await footer.evaluate((f) => {
    const s = getComputedStyle(f, "::before");
    return { content: s.content, image: s.backgroundImage, height: parseFloat(s.height) };
  });
  expect(fade.content, "a fade above the footer").not.toBe("none");
  expect(fade.image).toContain("gradient");
  expect(fade.height).toBeGreaterThanOrEqual(16);
  // Scrolled to its end, the form puts Options wholly above the footer.
  await page.locator(".app-page > main").evaluate((m) => void (m.scrollTop = m.scrollHeight));
  await settle(page);
  const options = await box(page.getByTestId("pay-options-fold"));
  const bar = await box(footer);
  expect(options.y + options.height, "Options above the footer's fade").toBeLessThanOrEqual(bar.y - fade.height + 0.5);
});

test("B-19, B-03: a PIN wallet's review keeps one height from opening to the PIN to sending", async ({ page }, info) => {
  await openPhone(page, "fiat", "light", "&unlock=pin-nobio&hold=draft_broadcast", os(info.project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill("XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  // Every frame from Review on, once the sheet's opening slide has ended and the amount's keypad has gone: the
  // review sheet's height.
  await page.evaluate(() => {
    const w = window as unknown as { __heights: number[] };
    w.__heights = [];
    const tick = () => {
      const s = document.querySelector<HTMLElement>('[data-testid="pay-confirm"]');
      const opening = s && [s, ...document.querySelectorAll(".sheet-scrim")].some((e) => e.getAnimations().some((a) => a.playState === "running"));
      if (s && !opening && !document.querySelector(".amount-keypad")) w.__heights.push(Math.round(s.getBoundingClientRect().height * 2) / 2);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  await page.getByTestId("pay-continue").tap();
  await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
  await settle(page);
  for (const d of "123456") await page.getByTestId(`pay-confirm-pin-key-${d}`).tap();
  await expect(page.getByTestId("pay-confirm-pin")).toContainText("Sending");
  await settle(page);
  const heights = await page.evaluate(() => (window as unknown as { __heights: number[] }).__heights);
  expect(heights.length).toBeGreaterThan(0);
  expect([...new Set(heights)], "the review sheet's heights").toHaveLength(1);
});

for (const height of [740, 640])
  test(`B2-07: on a 360 × ${height} phone the PIN step's bottom keys take their taps`, async ({ page }, info) => {
    await page.setViewportSize({ width: 360, height });
    await openPhone(page, "fiat", "light", "&unlock=pin-nobio", os(info.project.name));
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
    await page.getByTestId("pay-address").fill("XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap();
    for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").tap();
    await expect(page.getByTestId("pay-confirm-pin-key-1")).toBeEnabled({ timeout: 15_000 });
    await settle(page);
    for (const id of ["pay-confirm-pin-key-0", "pay-confirm-pin-delete"]) {
      const key = page.getByTestId(id);
      const hits = await key.evaluate((el) => {
        const r = el.getBoundingClientRect();
        return [r.top + r.height / 2, r.top + (r.height * 5) / 6].map((y) => {
          const at = document.elementFromPoint(r.left + r.width / 2, y);
          return at !== null && (at === el || el.contains(at));
        });
      });
      expect(hits, `${id}: its centre and its lower third take the tap`).toEqual([true, true]);
    }
  });

test("a watch-only wallet's Advanced shows Create unsigned transaction open, its only way to pay, as main", async ({ page }, info) => {
  await openPhone(page, "watch-only", "light", "", os(info.project.name));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await expect(page.getByTestId("pay-create-psbt")).toBeVisible();
  await expect(page.getByTestId("pay-psbt-note")).toBeVisible();
});

test("an unsigned transaction's review closed: focus comes back to what opened it", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.getByTestId("pay-address").fill(ADDRESS);
  for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-more-options-toggle").tap();
  await page.getByTestId("pay-advanced-psbt").tap();
  await page.getByTestId("pay-create-psbt").tap();
  const review = page.getByTestId("pay-confirm");
  await expect(review).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(review).toHaveCount(0);
  await expect
    .poll(() => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.testid ?? document.activeElement?.tagName))
    .toMatch(/^(pay-create-psbt|pay-advanced-psbt|pay-options-fold)$/);
});

test("B2-26: a phone's Send has no tokens row over the form; Tokens is one of its options", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await expect(page.getByTestId("pay-tokens")).toHaveCount(0);
  // The recipient is the first thing under the header.
  const header = await box(page.getByTestId("compact-topbar"));
  const field = await box(page.locator(".pay-recipient-control, [data-testid='pay-address']").first());
  expect(field.y - (header.y + header.height), "recipient under the header").toBeLessThan(32);
  await page.getByTestId("pay-options-fold").tap();
  await page.getByTestId("pay-options-tokens").tap();
  await expect(page.getByTestId("wallet-tokens")).toBeVisible();
});

for (const source of ["Dash wallet", "Shielded balance"] as const)
  test(`B2-20: Max from ${source} fills its figure and shows it is on until the amount is edited`, async ({ page }, info) => {
    await openSend(page, info.project.name);
    if (source !== "Dash wallet") {
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-fold-sheet").waitFor();
      await page.getByText(source, { exact: true }).first().tap();
    }
    await page.getByTestId("pay-address").fill(ADDRESS);
    const max = page.getByTestId("pay-max");
    const field = page.getByTestId("pay-amount");
    await expect(max).toBeEnabled({ timeout: 15_000 });
    await expect(max).not.toHaveAttribute("aria-pressed", "true");
    await max.tap();
    await expect(max).toHaveAttribute("aria-pressed", "true", { timeout: 15_000 });
    const most = await field.inputValue();
    expect(most).toMatch(/^\d+(\.\d+)?$/);
    // One edit turns it off; Max again fills the same figure.
    await field.tap().catch(() => undefined);
    await page.getByTestId("amount-key-delete").tap();
    await expect(max).not.toHaveAttribute("aria-pressed", "true");
    await max.tap();
    await expect(max).toHaveAttribute("aria-pressed", "true", { timeout: 15_000 });
    await expect(field).toHaveValue(most);
  });

for (const [width, height] of [[390, 844], [360, 740]] as const)
  test(`B2-04: ${width}×${height} with the keypad up, From and Options end above the footer's fade`, async ({ page }, info) => {
    await page.setViewportSize({ width, height });
    await openSend(page, info.project.name);
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("pay-amount").tap().catch(() => undefined);
    await page.getByTestId("amount-keypad").waitFor();
    for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    await page.getByTestId("pay-fee-line").waitFor();
    await settle(page);
    const footer = page.locator(".pay-panel > .pay-footer");
    const fade = await footer.evaluate((f) => parseFloat(getComputedStyle(f, "::before").height));
    const top = (await box(footer)).y - fade;
    const options = await box(page.getByTestId("pay-options-fold"));
    expect(options.y + options.height, "Options above the fade").toBeLessThanOrEqual(top + 0.5);
  });

// B2-04's rule for a short phone: at 760 high or less the amount takes no room of its own over the form, so From and
// Options stay above the footer's fade with the keypad up; a taller phone keeps the amount's room.
for (const [width, height, room] of [[360, 640, 0], [375, 667, 0], [360, 740, 0], [390, 844, 12]] as const)
  test(`B2-04: on a ${width} × ${height} phone the amount's own room above it is ${room} px, and Options ends above the footer's fade`, async ({ page }, info) => {
    await page.setViewportSize({ width, height });
    await openSend(page, info.project.name);
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("pay-amount").tap().catch(() => undefined);
    await page.getByTestId("amount-keypad").waitFor();
    for (const k of "0.25") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
    await page.getByTestId("pay-fee-line").waitFor();
    await settle(page);
    const padding = await page.locator(".pay-amount-main").evaluate((el) => parseFloat(getComputedStyle(el).paddingTop));
    expect(padding, "the amount's room above it").toBe(room);
    await page.locator(".app-page > main").evaluate((m) => void (m.scrollTop = m.scrollHeight));
    await settle(page);
    const footer = page.locator(".pay-panel > .pay-footer");
    const fade = await footer.evaluate((f) => parseFloat(getComputedStyle(f, "::before").height));
    const options = await box(page.getByTestId("pay-options-fold"));
    expect(options.y + options.height, "Options above the fade").toBeLessThanOrEqual((await box(footer)).y - fade + 0.5);
  });

test("a contact payment whose prepare fails inside the engine reads as a plain not-sent result; its message is under Details only", async ({ page }, info) => {
  await openSend(page, info.project.name, "dashpay-registered");
  await page.evaluate(() => window.__dwFixture!.fail("draft_prepare", "none"));
  await page.getByTestId("pay-address").tap();
  await page.getByRole("option").filter({ hasText: "Bob Builder" }).first().tap();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap().catch(() => undefined);
  for (const k of "0.1") await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
  await page.getByTestId("pay-fee-line").waitFor();
  await page.getByTestId("pay-continue").tap();
  const send = page.getByTestId("pay-confirm-send");
  await expect(send).toBeEnabled({ timeout: 15_000 });
  await send.tap();
  await expect(page.getByTestId("pay-result-failed")).toBeVisible();
  // Any failure of a contact payment's prepare sent nothing; the engine's words wait under Details.
  await expect(page.getByTestId("pay-result-text")).toHaveText("No money was sent. Try again.");
  await expect(page.getByTestId("pay-result").getByText(/fixture: an internal error/)).toBeHidden();
  await page.getByTestId("pay-result-error-toggle").tap();
  await expect(page.getByTestId("pay-result-error-code")).toContainText("internal: fixture: an internal error with no data");
});

test("B2-22: each From card's dot sits on the middle of its card", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.getByTestId("pay-from-fold").tap();
  const sheet = page.getByTestId("pay-from-fold-sheet");
  await sheet.waitFor();
  await settle(page);
  const rows = sheet.locator(".pay-from-row");
  expect(await rows.count()).toBeGreaterThan(1);
  for (const row of await rows.all()) {
    const card = (await row.boundingBox())!;
    const dot = (await row.locator('input[type="radio"]').boundingBox())!;
    expect(Math.abs(dot.y + dot.height / 2 - (card.y + card.height / 2)), (await row.getAttribute("data-testid")) ?? "").toBeLessThanOrEqual(1);
  }
});

test("a picked contact's name sits vertically centred in the recipient chip, with or without a subtitle", async ({ page }, info) => {
  await openSend(page, info.project.name);
  await page.evaluate(() => {
    for (const c of window.__dwFixture!.world.dashpay.contacts.values()) {
      if (c.summary.username === "dave") {
        c.summary = { ...c.summary, channel: "ready" };
        c.paymentLock = null;
      }
    }
  });
  const control = page.locator(".pay-recipient-control");
  const empty = await box(control);

  await page.getByTestId("pay-address").tap();
  await page.getByRole("option", { name: /^@dave$/ }).tap();
  const chip = page.getByTestId("pay-recipient-chip");
  await expect(page.getByTestId("pay-payee-name")).toHaveText("@dave");
  await expect(chip.locator(".contact-row-username")).toHaveCount(0);
  await settle(page);

  const singleChip = await box(chip);
  const singleAvatar = await box(chip.locator(".contact-avatar"));
  const singleName = await box(page.getByTestId("pay-payee-name"));
  const singleClear = await box(page.getByTestId("pay-payee-change"));
  expect(singleName.x, "single-line name beside avatar").toBeGreaterThanOrEqual(singleAvatar.x + singleAvatar.width);
  expect(Math.abs(singleName.y + singleName.height / 2 - (singleAvatar.y + singleAvatar.height / 2)), "single-line name centred with avatar").toBeLessThanOrEqual(1);
  expect(Math.abs(singleName.y + singleName.height / 2 - (singleChip.y + singleChip.height / 2)), "single-line name centred in chip").toBeLessThanOrEqual(1);
  expect(Math.abs(singleName.y + singleName.height / 2 - (singleClear.y + singleClear.height / 2)), "single-line name centred with clear button").toBeLessThanOrEqual(1);
  expect(Math.abs(singleChip.height - empty.height), "single-line chip keeps field height").toBeLessThanOrEqual(0.5);

  await page.getByTestId("pay-payee-change").tap();
  await page.getByTestId("pay-address").tap();
  await page.getByRole("option", { name: /Bob Builder/ }).first().tap();
  await expect(page.getByTestId("pay-payee-name")).toHaveText("Bob Builder");
  await expect(chip.locator(".contact-row-username")).toHaveText("@bob");
  await settle(page);

  const twoChip = await box(chip);
  const twoAvatar = await box(chip.locator(".contact-avatar"));
  const twoName = await box(page.getByTestId("pay-payee-name"));
  const twoSub = await box(chip.locator(".contact-row-username"));
  expect(twoName.y + twoName.height, "name above subtitle").toBeLessThanOrEqual(twoSub.y + 0.5);
  expect(Math.abs((twoName.y + twoSub.y + twoSub.height) / 2 - (twoAvatar.y + twoAvatar.height / 2)), "two-line block centred with avatar").toBeLessThanOrEqual(1);
  expect(Math.abs((twoName.y + twoSub.y + twoSub.height) / 2 - (twoChip.y + twoChip.height / 2)), "two-line block centred in chip").toBeLessThanOrEqual(1);
  expect(Math.abs(twoChip.height - empty.height), "two-line chip keeps field height").toBeLessThanOrEqual(0.5);
});
