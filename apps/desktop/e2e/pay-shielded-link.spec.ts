import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl, trackPageErrors } from "./helpers";

// A `dash:` link to a Shielded address (a fundraiser's "Open in my wallet") opens Pay filled in:
// the address, the amount, the Shielded balance and the memo. Nothing is sent until the user
// reviews and confirms. Typed, dropped, opened from File ▸ Open URI or delivered by the OS, it is
// the same form. The router's own rules are tested in Rust (api/send/uri.rs, shell/links.rs).

const SHIELDED = "tdash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s9zx9et";
const MAINNET_SHIELDED = "dash1zrlpvqcgyx2rag5d5rkhq0wy69hz3q37xe54xlrreqgp8htpv3gmm2l52gznxha0fd3kq9s4l67rj";
const MEMO = "Für Ana ❤";
const LINK = `dash:${SHIELDED}?amount=0.2&memo=F%C3%BCr%20Ana%20%E2%9D%A4`;

async function open(page: Page, scenario = "funded") {
  const errors = trackPageErrors(page);
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  return errors;
}

async function openUri(page: Page, uri: string) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
  await page.getByTestId("open-uri-input").fill(uri);
  await page.getByTestId("open-uri-open").click();
}

/** `from`: the start, left to the wallet where Shielded holds something. */
async function expectFilled(page: Page, amount = "0.20", memo = MEMO, from: "auto" | "shielded" = "auto") {
  await expect(page.getByTestId("pay-address")).toHaveValue(SHIELDED);
  await expect(page.getByTestId("pay-amount")).toHaveValue(amount);
  await expect(page.getByTestId(`pay-from-${from}`).getByRole("radio")).toBeChecked();
  await expect(page.getByTestId("pay-shielded-memo")).toHaveValue(memo);
}

const sends = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "shielded_send").length);

/** The text that describes `testId` (a disabled button's reason). */
async function reasonOf(page: Page, testId: string) {
  const button = page.getByTestId(testId);
  await expect(button).toBeDisabled();
  const id = await button.getAttribute("aria-describedby");
  return (await page.locator(`[id="${id}"]`).textContent())!.trim();
}

test("a link opened from Open URI fills Pay from Shielded with its memo, and sends only after Review and Confirm", async ({ page }) => {
  const errors = await open(page);
  await openUri(page, LINK);
  await expectFilled(page);
  expect(await sends(page)).toBe(0);
  await page.getByTestId("pay-continue").click();
  await expect(page.getByTestId("shielded-quote-to")).toHaveText(SHIELDED);
  await expect(page.getByTestId("shielded-quote-memo")).toHaveText(MEMO);
  expect(await sends(page)).toBe(0);
  await authorize(page, page.getByTestId("shielded-go"));
  await expect(page.getByTestId("shielded-outcome-title")).toHaveText("Sent");
  await expect
    .poll(() => page.evaluate(() => window.__dwFixture!.world.pending.shielded!.activity[0]))
    .toMatchObject({ kind: "sent", counterparty: SHIELDED, memo: MEMO });
  expect(errors).toEqual([]);
});

test("a link the OS delivers, one typed into Pay to and one dropped on the window fill the same form", async ({ page }) => {
  await open(page);
  // The OS hands the shell the link; dw-app routes it (tested in Rust) and the window opens Pay.
  await page.evaluate(
    ([address, memo]) => window.__dwFixture!.deliverLinks([{ kind: "pay", uri: { address, amount: 20_000_000, label: null, message: null, memo }, username: null }]),
    [SHIELDED, MEMO],
  );
  await expectFilled(page);

  await page.getByTestId("sidebar-home").click();
  await page.getByTestId("sidebar-pay").click();
  await page.getByTestId("pay-address").fill(LINK);
  await expectFilled(page);

  await page.getByTestId("sidebar-home").click();
  const data = await page.evaluateHandle((t) => {
    const d = new DataTransfer();
    d.setData("text/uri-list", t);
    d.setData("text/plain", t);
    return d;
  }, LINK);
  await page.dispatchEvent('[data-testid="hero"]', "dragover", { dataTransfer: data });
  await page.dispatchEvent('[data-testid="hero"]', "drop", { dataTransfer: data });
  await expectFilled(page);
});

test("a memo longer than a memo holds is shown whole, and Review says it is too long", async ({ page }) => {
  await open(page);
  const long = "Thank you for organising this, from all of us";
  await openUri(page, `dash:${SHIELDED}?amount=0.2&memo=${encodeURIComponent(long)}`);
  await expectFilled(page, "0.20", long);
  await expect(page.getByTestId("pay-shielded-memo")).toHaveAttribute("aria-invalid", "true");
  await expect.poll(() => reasonOf(page, "pay-continue")).toBe("The memo is too long.");
  await page.getByTestId("pay-shielded-memo").fill("Thank you");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();
});

test("without a Shielded balance, or with Shielded off, the link lands on the form's own explanation", async ({ page }) => {
  await open(page, "shielded-empty");
  await openUri(page, LINK);
  await expectFilled(page, "0.20", MEMO, "shielded");
  await expect(page.getByTestId("pay-continue")).toBeDisabled();
  await page.getByTestId("pay-from-core").getByRole("radio").check();
  await expect(page.getByTestId("pay-shielded-memo")).toHaveValue(MEMO);
  await expect.poll(() => reasonOf(page, "pay-continue")).toContain("clear the memo");
  await page.getByTestId("pay-shielded-memo").fill("");
  await expect(page.getByTestId("pay-continue")).toBeEnabled();

  await open(page, "shielded-inactive");
  await openUri(page, LINK);
  await expect(page.getByTestId("pay-address")).toHaveValue(SHIELDED);
  const field = page.getByTestId("pay-address-form").locator(".form-field").first();
  await expect(field.locator(".field-error")).toHaveText("This is a shielded address. This wallet cannot send to shielded addresses yet.");
});

test("a mainnet Shielded address on testnet, or a memo that does not decode, is refused with a reason", async ({ page }) => {
  await open(page);
  await openUri(page, `dash:${MAINNET_SHIELDED}?amount=0.2`);
  await expect(page.getByTestId("open-uri-problem")).toHaveText("The address in this payment link is not valid on this network");
  await page.getByTestId("open-uri-input").fill(`dash:${SHIELDED}?memo=%FF`);
  await page.getByTestId("open-uri-open").click();
  await expect(page.getByTestId("open-uri-problem")).toHaveText("This payment link could not be read");
  await expect(page.getByTestId("pay-shielded-memo")).toHaveCount(0);
  expect(await sends(page)).toBe(0);
});
