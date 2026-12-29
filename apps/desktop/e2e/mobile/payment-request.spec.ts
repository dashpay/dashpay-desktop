import { expect, test, type Page } from "./base";
import { openPhone, settle } from "./phone";

// A merchant's payment request on a phone (B2-10): who is paid, the amount once, on one edge; no
// status chip and no certificate sentence. A request nobody vouches for keeps its warning line.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");

async function openRequest(page: Page, project: string, uri: string) {
  await openPhone(page, "funded", "light", "", os(project));
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill(uri);
  await page.getByTestId("open-uri-open").tap();
  await page.getByTestId("pay-request").waitFor();
  await settle(page);
}

test("a checked request: Send to is the certificate's name, the amount once, no chip, one edge", async ({ page }, info) => {
  await openRequest(page, info.project.name, `dash:${ADDRESS}?amount=9&r=https://shop.example/pr/1042`);
  const panel = page.getByTestId("pay-request");
  await expect(page.getByTestId("pay-request-merchant")).toContainText("Send to");
  await expect(page.getByTestId("pay-request-name")).toHaveText("Example Shop Ltd");
  await expect(panel).not.toContainText(/verified/i);
  await expect(page.getByTestId("pay-request-verified-note")).toHaveCount(0);
  await expect(page.getByTestId("pay-request-host")).toHaveCount(0);
  await expect(page.getByTestId("pay-request-total")).toHaveCount(0);
  await expect(page.getByTestId("pay-request-output-0")).toHaveCount(0);
  await expect(page.getByTestId("pay-request-memo")).toContainText("Order #A-1042");
  await expect(panel.locator(".amount-number")).toHaveCount(1);
  await expect(page.getByTestId("pay-request-back")).toHaveCount(0);
  // One left edge: the title and every row's label start where the card's content starts.
  const edges = await panel.evaluate((p) => [p.querySelector("h2")!, ...p.querySelectorAll(".detail-label")].map((e) => Math.round(e.getBoundingClientRect().left)));
  expect(new Set(edges).size, `edges ${edges}`).toBe(1);
  // The review still shows every address the request pays, before the PIN.
  await page.getByTestId("pay-request-review").tap();
  await expect(page.getByTestId("pay-confirm")).toBeVisible();
  await expect(page.getByTestId("pay-confirm")).toContainText(ADDRESS.slice(0, 8));
  await expect(page.getByTestId("pay-confirm")).not.toContainText(/verified/i);
});

test("an unchecked request: Send to is the host, its warning line kept, never the word unverified", async ({ page }, info) => {
  await openRequest(page, info.project.name, "dash:?r=https://unsigned.example/invoice/19");
  const panel = page.getByTestId("pay-request");
  await expect(page.getByTestId("pay-request-merchant")).toContainText("unsigned.example");
  await expect(page.getByTestId("pay-request-unverified-note")).toHaveText("Nobody confirms who sent this request. Send only if you trust unsigned.example.");
  await expect(panel).not.toContainText(/verified/i);
  await page.getByTestId("pay-request-review").tap();
  await expect(page.getByTestId("pay-confirm-request-unverified")).toBeVisible();
  await expect(page.getByTestId("pay-confirm-request-merchant")).not.toContainText(/verified/i);
});

const duffs = (text: string) => Math.round(Number(text.replace(/[^\d.]/g, "")) * 1e8);
const figure = async (page: Page, testId: string) => duffs(await page.getByTestId(testId).locator(".amount").first().innerText());

test("a request with several outputs: the hero is their sum; the review lists each address and exact amount, Fee and Total, before the PIN", async ({ page }, info) => {
  const outputs = [
    ["yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV", 10_000_000],
    ["yeRZBWYfeNE4yVUHV4ZLs83Ppn9aMRH57A", 2_500_000],
    [ADDRESS, 500_000],
  ] as const;
  const sum = outputs.reduce((s, [, a]) => s + a, 0);
  await openRequest(page, info.project.name, "dash:?r=https://split.example/basket/77");
  const panel = page.getByTestId("pay-request");
  expect(duffs(await panel.locator(".confirm-amount").first().innerText())).toBe(sum);
  await expect(page.getByTestId("pay-request-name")).toHaveText("Example Market");
  await page.getByTestId("pay-request-review").tap();
  const review = page.getByTestId("pay-confirm");
  await expect(review).toBeVisible();
  await settle(page);
  expect(await figure(page, "pay-confirm-amount")).toBe(sum);
  for (const [i, [address, amount]] of outputs.entries()) {
    const row = page.getByTestId(`pay-confirm-recipient-${i}`);
    await expect(row).toBeVisible();
    const text = (await row.locator(".address-full").innerText()).replace(/\s/g, "");
    expect(text, `output ${i} address`).toBe(address);
    expect(duffs(await row.locator(".amount").last().innerText()), `output ${i} amount`).toBe(amount);
  }
  await expect(page.getByTestId("pay-confirm-recipient-3")).toHaveCount(0);
  const fee = await figure(page, "pay-confirm-fee");
  expect(fee).toBeGreaterThan(0);
  expect(await figure(page, "pay-confirm-total")).toBe(sum + fee);
  // Every row comes before the credential (the PIN) in the review.
  const order = await review.evaluate((sheet) => {
    const credential = sheet.querySelector('[data-testid="pay-confirm-credential"]');
    const ids = ["pay-confirm-recipient-0", "pay-confirm-recipient-1", "pay-confirm-recipient-2", "pay-confirm-fee", "pay-confirm-total"];
    return credential === null ? ["no credential"] : ids.filter((id) => !(sheet.querySelector(`[data-testid="${id}"]`)!.compareDocumentPosition(credential) & Node.DOCUMENT_POSITION_FOLLOWING));
  });
  expect(order, "rows after the PIN").toEqual([]);
});

test("an unchecked request at 360 × 740: its warning shows above the footer with Review, and on the review above the PIN", async ({ page }, info) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openRequest(page, info.project.name, "dash:?r=https://unsigned.example/invoice/19");
  const warning = page.getByTestId("pay-request-unverified-note");
  const reviewButton = page.getByTestId("pay-request-review");
  await expect(warning).toBeVisible();
  await expect(reviewButton).toBeVisible();
  const footerTop = (await reviewButton.locator("xpath=..").boundingBox())!.y;
  const w = (await warning.boundingBox())!;
  expect(w.y, "warning below the top").toBeGreaterThanOrEqual(0);
  expect(w.y + w.height, "warning above the footer").toBeLessThanOrEqual(footerTop);
  expect((await reviewButton.boundingBox())!.y + (await reviewButton.boundingBox())!.height).toBeLessThanOrEqual(740);
  await reviewButton.tap();
  const onReview = page.getByTestId("pay-confirm-request-unverified");
  await expect(onReview).toBeVisible();
  await settle(page);
  await expect(onReview).toHaveText("Nobody confirms who sent this request. Send only if you trust unsigned.example.");
  await expect(onReview).toHaveClass(/\bfee-warning\b/);
  const r = (await onReview.boundingBox())!;
  expect(r.y, "warning below the top").toBeGreaterThanOrEqual(0);
  expect(r.y + r.height, "warning inside the viewport").toBeLessThanOrEqual(740);
  const credential = page.getByTestId("pay-confirm-credential");
  if (await credential.count()) {
    const c = (await credential.boundingBox())!;
    expect(r.y + r.height, "warning above the PIN").toBeLessThanOrEqual(c.y);
  }
});
