import { expect, test, type Page } from "./base";
import { trackPageErrors, sendFromDash } from "../helpers";
import { openPhone } from "./phone";

// Each takes 20 to 30 s on a loaded runner: the slow budget, not the 30 s default.
test.slow();

// Send's Paste on a phone answers only for its own press while its field still takes it: a clipboard read
// answered after the address was typed by hand and Paste went away, or after Review opened, changes nothing,
// and Review and the form keep the recipient and amount typed.

const A = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const B = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const SIZES = [[360, 740, "1"], [360, 740, "1.3"], [390, 844, "1"], [390, 844, "1.3"]] as const;

type Reads = { __reads: ((text: string) => void)[] };
const reads = (page: Page) => page.evaluate(() => (window as unknown as Reads).__reads.length);
const answerRead = (page: Page, i: number, text: string) => page.evaluate(([k, t]) => (window as unknown as Reads).__reads[k](t), [i, text] as const);

/** Send with each clipboard read waiting for `answerRead`. */
async function openSend(page: Page, project: string, width: number, height: number, scale: string) {
  await page.setViewportSize({ width, height });
  await page.addInitScript(() => {
    const w = window as unknown as Reads;
    w.__reads = [];
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: () => new Promise<string>((resolve) => w.__reads.push(resolve)), writeText: async () => {} } });
  });
  const errors = trackPageErrors(page);
  await openPhone(page, "funded", "light", `&textScale=${scale}`, os(project));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-paste").tap();
  await expect.poll(() => reads(page)).toBe(1);
  return errors;
}

const keys = async (page: Page, text: string) => {
  for (const k of text) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
};

for (const [width, height, scale] of SIZES) {
  test(`on a ${width} × ${height} phone at text size ${scale}: a Paste answered after the address was typed and Paste went away changes nothing`, async ({ page }, info) => {
    const errors = await openSend(page, info.project.name, width, height, scale);
    await page.getByTestId("pay-address").fill(A);
    await expect(page.getByTestId("pay-paste")).toHaveCount(0);
    await answerRead(page, 0, `dash:${B}?amount=0.3`);
    await page.waitForTimeout(400);
    await expect(page.getByTestId("pay-address")).toHaveValue(A);
    await expect(page.getByTestId("pay-amount")).toHaveValue("");
    expect(errors).toEqual([]);
  });

  test(`on a ${width} × ${height} phone at text size ${scale}: a Paste answered after Review opened changes neither Review nor the form`, async ({ page }, info) => {
    const errors = await openSend(page, info.project.name, width, height, scale);
    await page.getByTestId("pay-address").fill(A);
    await page.getByTestId("compact-title").tap();
    await sendFromDash(page);
    await page.getByTestId("pay-amount").tap().catch(() => undefined);
    await keys(page, "0.1");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").tap();
    const address = page.getByTestId("pay-confirm-address");
    await expect(address).toContainText(A.slice(0, 10));
    await answerRead(page, 0, `dash:${B}?amount=0.3`);
    await page.waitForTimeout(400);
    await expect(address).toContainText(A.slice(0, 10));
    await expect(address).not.toContainText(B.slice(0, 10));
    await page.goBack();
    await expect(page.getByTestId("pay-confirm-address")).toHaveCount(0);
    const chip = page.getByTestId("pay-recipient-chip");
    await expect(chip).toContainText(A.slice(0, 10));
    await expect(chip).toContainText(A.slice(-6));
    await expect(page.getByTestId("pay-amount")).toHaveValue(/^0[.,]1$/);
    expect(errors).toEqual([]);
  });
}
