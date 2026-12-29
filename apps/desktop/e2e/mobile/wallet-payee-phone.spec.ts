import { expect, test, type Locator, type Page } from "./base";
import { openPhone, settle } from "./phone";

// Another open wallet as Send's recipient on a phone, at 360 wide and text size 1 and 1.3: the placeholder is
// never cut, "Watch-only" never breaks at its hyphen, the picked wallet keeps its picture beside its name and the
// field's height, and the review says the wallet with its address on one line, its label on the value's centre.
test.slow();

const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const LONG = "Household savings account";

async function open(page: Page, project: string, scale: number, name: string, watchOnly = true) {
  await page.setViewportSize({ width: 360, height: 740 });
  await openPhone(page, "two-wallets", "light", scale === 1 ? "" : `&textScale=${scale}`, os(project));
  await page.evaluate(([n, w]) => {
    const f = window.__dwFixture!;
    f.world.wallets[1].summary = { ...f.world.wallets[1].summary, name: n, customName: n, watchOnly: w, hasMnemonic: !w };
    f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: f.world.wallets[1].summary.walletId });
  }, [name, watchOnly] as const);
  await page.getByTestId("tab-money").click();
  await page.getByTestId("money-send").click();
  await page.getByTestId("pay-address").waitFor();
}

/** Each text-bearing element under `root`: how many lines its text takes, and whether a box clips it. */
async function lines(root: Locator) {
  return root.evaluateAll((tops: HTMLElement[]) =>
    tops.flatMap((top) => [top, ...top.querySelectorAll<HTMLElement>("*")])
      .filter((el) => [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent!.trim() !== ""))
      .map((el) => {
        const half = parseFloat(getComputedStyle(el).fontSize) / 2;
        const bottoms: number[] = [];
        for (const n of el.childNodes) {
          if (n.nodeType !== 3 || !n.textContent!.trim()) continue;
          const r = document.createRange();
          r.selectNodeContents(n);
          for (const b of r.getClientRects()) if (b.width > 0 && !bottoms.some((y) => Math.abs(y - b.bottom) < half)) bottoms.push(b.bottom);
        }
        return { text: el.textContent!.trim(), lines: bottoms.length, clipped: el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX !== "visible" };
      }),
  );
}

const box = async (l: Locator) => (await l.boundingBox())!;

for (const scale of [1, 1.3]) {
  test(`the placeholder is whole at 360 × text ${scale}, with and without another wallet`, async ({ page }, info) => {
    for (const scenario of ["two-wallets", "funded"]) {
      await page.setViewportSize({ width: 360, height: 740 });
      await openPhone(page, scenario, "light", scale === 1 ? "" : `&textScale=${scale}`, os(info.project.name));
      await page.getByTestId("tab-money").click();
      await page.getByTestId("money-send").click();
      const field = page.getByTestId("pay-address");
      await expect(field).toHaveAttribute("placeholder", scenario === "two-wallets" ? "Name or any address" : "Username, any address");
      await settle(page);
      const fit = await field.evaluate((el: HTMLInputElement) => {
        const s = getComputedStyle(el, "::placeholder");
        const box = getComputedStyle(el);
        const ruler = document.createElement("span");
        Object.assign(ruler.style, { position: "fixed", visibility: "hidden", whiteSpace: "pre", font: s.font, fontFamily: s.fontFamily, fontSize: s.fontSize, fontWeight: s.fontWeight, letterSpacing: s.letterSpacing });
        ruler.textContent = el.placeholder;
        document.body.append(ruler);
        const text = ruler.getBoundingClientRect().width;
        ruler.remove();
        return { text, room: el.clientWidth - parseFloat(box.paddingLeft) - parseFloat(box.paddingRight), size: parseFloat(s.fontSize), input: parseFloat(box.fontSize) };
      });
      expect(fit.room, scenario).toBeGreaterThan(0);
      expect(fit.text, `${scenario}: the placeholder within its room`).toBeLessThanOrEqual(fit.room + 0.5);
      // Its type gives way only past its room.
      if (fit.size < fit.input) expect(fit.text, `${scenario}: no smaller than it must be`).toBeGreaterThan(fit.room * 0.96);
    }
  });

  for (const name of ["Savings", LONG]) {
    test(`a watch-only wallet named "${name}" at 360 × text ${scale}: its row, chip and review`, async ({ page }, info) => {
      await open(page, info.project.name, scale, name);
      const control = page.locator(".pay-recipient-control");
      await settle(page);
      const empty = await box(control);
      const amountTop = (await box(page.getByTestId("pay-amount"))).y;

      // The suggestion: "Watch-only" whole on one line; the name on one line, cut at its end if it must be.
      await page.getByTestId("pay-address").click();
      const row = page.getByRole("group", { name: "My wallets" }).getByTestId("pay-wallet-row");
      await expect(row).toContainText("Watch-only");
      await settle(page);
      for (const l of await lines(row)) {
        expect(l.lines, `row: ${l.text}`).toBe(1);
        if (l.text === "Watch-only") expect(l.clipped, "Watch-only is never cut").toBe(false);
      }
      await expect(row.locator(".pay-wallet-option-text")).toHaveAttribute("title", name);

      // The chip: the picture beside the name, one line each part, and the field's height.
      await row.click();
      const chip = page.getByTestId("pay-recipient-chip");
      await expect(chip).toContainText("My wallet · Watch-only");
      await settle(page);
      const avatar = await box(chip.locator(".contact-avatar"));
      const nameBox = await box(page.getByTestId("pay-wallet-payee-name"));
      expect(nameBox.x, "the name beside the picture").toBeGreaterThanOrEqual(avatar.x + avatar.width);
      expect(nameBox.y, "the name beside the picture").toBeLessThan(avatar.y + avatar.height);
      await expect(page.getByTestId("pay-wallet-payee-name")).toHaveAttribute("title", name);
      for (const l of await lines(chip)) expect(l.lines, `chip: ${l.text}`).toBe(1);
      for (const l of await lines(chip.locator(".pay-payee-sub-part"))) expect(l.clipped, `chip: ${l.text}`).toBe(false);
      const picked = await box(control);
      expect(Math.abs(picked.height - empty.height), "the chip keeps the field's height").toBeLessThanOrEqual(0.5);

      // The review: the subtitle's parts whole, the address on one line, the label on the value's centre.
      for (const k of ["0", "point", "1"]) await page.getByTestId(`amount-key-${k}`).click();
      await page.getByTestId("pay-fee-line").waitFor();
      expect(Math.abs((await box(page.getByTestId("pay-amount"))).y - amountTop), "nothing below moves").toBeLessThanOrEqual(0.5);
      await page.getByTestId("pay-continue").click();
      const reviewed = page.getByTestId("pay-confirm-wallet");
      await expect(reviewed).toContainText("My wallet · Watch-only");
      await settle(page);
      for (const part of await lines(reviewed.locator(".pay-payee-sub-part"))) expect(part.lines, `review: ${part.text}`).toBe(1);
      const address = page.getByTestId("pay-confirm-wallet-address");
      const whole = (await address.getAttribute("title"))!;
      expect(whole).toMatch(/^[1-9A-HJ-NP-Za-km-z]{26,35}$/);
      const one = await address.evaluate((el) => {
        const r = document.createRange();
        r.selectNodeContents(el);
        const half = parseFloat(getComputedStyle(el).fontSize) / 2;
        const bottoms: number[] = [];
        for (const b of r.getClientRects()) if (b.width > 0 && !bottoms.some((y) => Math.abs(y - b.bottom) < half)) bottoms.push(b.bottom);
        const names = el.closest(".pay-payee-names")!.getBoundingClientRect();
        const own = el.getBoundingClientRect();
        return { lines: bottoms.length, inside: own.right <= names.right + 0.5 && own.left >= names.left - 0.5 };
      });
      expect(one.lines, "the address on one line").toBe(1);
      expect(one.inside, "the address within its column").toBe(true);
      // At least main's amount of the address: its line as wide as main's (154 px at 360), ten characters or more
      // before the ellipsis, and the ellipsis drawn whole.
      const shown = await address.evaluate((el) => {
        const head = el.querySelector<HTMLElement>(".address-line-head")!;
        const cut = head.dataset.cut ?? null;
        const style = getComputedStyle(head);
        const ruler = document.createElement("span");
        Object.assign(ruler.style, { position: "fixed", visibility: "hidden", whiteSpace: "pre", fontFamily: style.fontFamily, fontSize: style.fontSize, fontWeight: style.fontWeight, letterSpacing: style.letterSpacing });
        ruler.textContent = cut ?? "";
        document.body.append(ruler);
        const drawn = ruler.getBoundingClientRect().width;
        ruler.remove();
        return { lead: cut ? cut.indexOf("…") : head.textContent!.length, drawn, head: head.getBoundingClientRect().width, width: el.getBoundingClientRect().width };
      });
      expect(shown.lead, "ten characters or more before the ellipsis").toBeGreaterThanOrEqual(10);
      expect(shown.drawn, "the ellipsis drawn whole").toBeLessThanOrEqual(shown.head + 0.5);
      expect(shown.width, "as wide as main's line").toBeGreaterThanOrEqual(154);
      const picture = await box(reviewed.locator(".contact-avatar"));
      expect(Math.abs(picture.width - picture.height), "the picture keeps its circle").toBeLessThanOrEqual(0.5);
      const label = await box(reviewed.locator(".detail-label"));
      const value = await box(reviewed.locator(".detail-value"));
      expect(Math.abs(label.y + label.height / 2 - (value.y + value.height / 2)), "the label on the value's centre").toBeLessThanOrEqual(1);

      // Cleared, the field is back at its height.
      await page.getByTestId("pay-confirm").locator(".sheet-close").click();
      await expect(reviewed).toBeHidden();
      await page.getByTestId("pay-wallet-change").click();
      await expect(page.getByTestId("pay-address")).toBeVisible();
      await settle(page);
      expect(Math.abs((await box(control)).height - empty.height), "cleared, the field's height").toBeLessThanOrEqual(0.5);
    });
  }

  test(`to another wallet at 360 × text ${scale}: a refused amount's line and Max`, async ({ page }, info) => {
    await open(page, info.project.name, scale, LONG, false);
    await page.getByTestId("pay-address").click();
    await page.getByRole("group", { name: "My wallets" }).getByTestId("pay-wallet-row").click();
    await expect(page.getByTestId("pay-wallet-payee-name")).toHaveText(LONG);
    for (const k of ["9", "9", "9"]) await page.getByTestId(`amount-key-${k}`).click();
    const line = page.locator(".ph-amount-row .field-error").first();
    await expect(line).toHaveText("More than you can send");
    await settle(page);
    const [said] = await lines(line);
    expect(said.lines, "the refusal on one line").toBe(1);
    expect(said.clipped, "the refusal whole").toBe(false);
    const max = page.getByTestId("pay-max");
    await max.click();
    await expect(max).toHaveAttribute("aria-pressed", "true", { timeout: 15_000 });
    await expect(line).toBeHidden();
    await page.getByTestId("pay-fee-line").waitFor();
    await expect(page.getByTestId("pay-continue")).toBeEnabled();
  });
}
