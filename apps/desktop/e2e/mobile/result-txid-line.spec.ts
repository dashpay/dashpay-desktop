import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// A payment's result on a phone reads its facts as review rows (B2-29), but its transaction id is not who is paid:
// it keeps main's one line, its middle elided past its room, with the whole id as its title and as what Copy copies.
// A sent payment's result on a phone shows no id: it is under View details, in Activity, as main.
test.slow();

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function result(page: Page, project: string, scale: number, broadcast: string) {
  await page.addInitScript(() => {
    const copies: string[] = [];
    (window as unknown as { __copies: string[] }).__copies = copies;
    Object.defineProperty(navigator, "clipboard", { value: { readText: async () => copies.at(-1) ?? "", writeText: async (text: string) => void copies.push(text) }, configurable: true });
  });
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "funded", "light", scale === 1 ? "" : `&textScale=${scale}`, os(project));
  await page.evaluate(`window.__dwFixture.world.send.broadcast=${JSON.stringify(broadcast)}`);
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
  await send.tap();
  await page.getByTestId("pay-result").waitFor();
  await settle(page);
}

for (const scale of [1, 1.3])
  test(`status unknown at 360 × text ${scale}: the transaction id on one line, whole in its title and its copy`, async ({ page }, info) => {
    await result(page, info.project.name, scale, "unknown");
    await expect(page.getByTestId("pay-result-unknown")).toBeVisible();
    const row = page.getByTestId("pay-result-txid");
    const line = row.locator(".address-line");
    await expect(line).toBeVisible();
    const whole = (await line.getAttribute("title"))!;
    expect(whole).toMatch(/^[0-9a-f]{64}$/);
    const m = await line.evaluate((el) => {
      const r = document.createRange();
      r.selectNodeContents(el);
      const half = parseFloat(getComputedStyle(el).fontSize) / 2;
      const bottoms: number[] = [];
      for (const b of r.getClientRects()) if (b.width > 0 && !bottoms.some((y) => Math.abs(y - b.bottom) < half)) bottoms.push(b.bottom);
      const own = el.getBoundingClientRect();
      const value = el.closest(".detail-value")!.getBoundingClientRect();
      return { lines: bottoms.length, text: el.textContent, inside: own.left >= value.left - 0.5 && own.right <= value.right + 0.5 };
    });
    expect(m.lines, "one line").toBe(1);
    // Main's amount of it: the line has the row's width, as many characters shown as main (31 at text 1, 24 at 1.3).
    const visible = await line.evaluate((el) => {
      const head = el.querySelector<HTMLElement>(".address-line-head")!;
      return ((head.dataset.cut ?? head.textContent!) + el.querySelector(".address-line-tail")!.textContent!).replace("…", "").length;
    });
    expect(visible, "characters shown").toBeGreaterThanOrEqual(scale === 1 ? 31 : 24);
    expect(m.inside, "within its value").toBe(true);
    expect(m.text, "the whole id is the line's text").toBe(whole);
    await row.locator(".copy-button").click();
    await expect.poll(() => page.evaluate(() => (window as unknown as { __copies: string[] }).__copies.at(-1))).toBe(whole);
  });
