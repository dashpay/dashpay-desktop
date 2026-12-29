import { expect, test, type Page } from "./base";
import { armed, openTransfer, pressAsItShows, type TransferRoute } from "../helpers";
import { fromMore, openPhone, settle, tab } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";

// One rule for every outgoing movement: the review's own Confirm is the authorisation. Where a
// credential is needed, Face ID asks at once and, cancelled, leaves the PIN pad in the same sheet;
// never a second "Authorize" sheet asking the question again.

const AMOUNT = { coreToShielded: "0.01", coreToPlatform: "0.5", platformToShielded: "0.1" } as const;
const GO = { coreToShielded: "shielded-go", coreToPlatform: "platform-fund-go", platformToCore: "platform-move-go", platformToShielded: "platform-shield-go" } as const;
const BODY = { coreToShielded: "shielded-body", coreToPlatform: "platform-fund-body", platformToCore: "platform-move-body", platformToShielded: "platform-shield-body" } as const;
type Route = keyof typeof GO;

const prompts = (page: Page) => page.evaluate(() => window.__dwFixture!.world.phone!.prompts);

async function toConfirm(page: Page, route: Route) {
  await openTransfer(page, route as TransferRoute);
  if (route !== "platformToCore") await page.getByTestId("transfer-amount").fill(AMOUNT[route]);
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId(BODY[route])).toHaveAttribute("data-step", "confirm");
  await expect(page.getByTestId(GO[route])).toBeEnabled();
}

/** Only the transfer's own sheet is open, and the credential step is inside it. */
async function inPlace(page: Page) {
  await expect(page.getByTestId("transfer-sheet").getByTestId("grant-sheet")).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(1);
}

for (const route of Object.keys(GO) as Route[]) {
  test(`${route}: Confirm asks Face ID at once in the same sheet`, async ({ page }) => {
    await openPhone(page, "funded", "light", "&prompt=hold");
    await toConfirm(page, route);
    const before = await prompts(page);
    await page.getByTestId(GO[route]).tap();
    await page.getByTestId("fixture-system-prompt").waitFor();
    expect(await prompts(page)).toBe(before + 1);
    await inPlace(page);
    await page.evaluate(() => window.__dwFixture!.answerPrompt("ok"));
    await expect(page.getByTestId("grant-sheet")).toHaveCount(0, { timeout: 15_000 });
    await expect(page.getByTestId(BODY[route])).not.toHaveAttribute("data-step", "confirm", { timeout: 15_000 });
    await expect(page.getByRole("dialog", { name: "Authorize" })).toHaveCount(0);
  });
}

test("a cancelled Face ID leaves the PIN pad in the same sheet; the PIN goes on", async ({ page }) => {
  await openPhone(page, "funded", "light", "&prompt=cancel");
  await toConfirm(page, "coreToShielded");
  await page.getByTestId(GO.coreToShielded).tap();
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
  await inPlace(page);
  // The review's own buttons give way to the step: one way on, and Back. The rest of the review
  // takes no press while it shows.
  await expect(page.getByTestId(GO.coreToShielded)).toBeHidden();
  await expect(page.getByTestId("transfer-body")).toHaveAttribute("inert", "");
  await enterPin(page, "grant-sheet-pin", PIN);
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0, { timeout: 15_000 });
  await expect(page.getByTestId(BODY.coreToShielded)).not.toHaveAttribute("data-step", "confirm", { timeout: 15_000 });
});

test("Back in the step returns to the review; closing the sheet ends the request", async ({ page }) => {
  await openPhone(page, "funded", "light", "&prompt=cancel");
  await toConfirm(page, "coreToShielded");
  await page.getByTestId(GO.coreToShielded).tap();
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
  // A phone's PIN step leaves by Back, as a masternode's does: the sheet stays open.
  await expect(page.getByTestId("grant-sheet-cancel")).toHaveText("Back");
  await page.getByTestId("grant-sheet-cancel").tap();
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await expect(page.getByTestId(GO.coreToShielded)).toBeVisible();
  await expect(page.getByTestId("transfer-body")).not.toHaveAttribute("inert");
  // Confirm again is a new tap: Face ID asks once more, by itself.
  const before = await prompts(page);
  await page.getByTestId(GO.coreToShielded).tap();
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
  expect(await prompts(page)).toBe(before + 1);
  await page.getByTestId("transfer-sheet").getByRole("button", { name: "Close" }).tap();
  await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("a withdrawal: Withdraw asks Face ID at once inside the withdraw sheet", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&prompt=hold");
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId("profile-withdraw").tap();
  await page.getByTestId("withdraw-next").tap();
  await expect(page.getByTestId("withdraw-quote")).toBeVisible();
  const before = await prompts(page);
  await page.getByTestId("withdraw-go").tap();
  await page.getByTestId("fixture-system-prompt").waitFor();
  expect(await prompts(page)).toBe(before + 1);
  await expect(page.getByTestId("withdraw-sheet").getByTestId("grant-sheet")).toBeVisible();
  await expect(page.getByRole("dialog", { name: "Authorize" })).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.answerPrompt("ok"));
  await expect(page.getByTestId("withdraw-body")).toHaveAttribute("data-step", "done", { timeout: 15_000 });
});

test("a registration: Pay asks Face ID at once on its own page, and cancelled leaves the pad there", async ({ page }) => {
  await openPhone(page, "dashpay-no-identity", "light", "&prompt=cancel");
  await tab(page, "contacts");
  await page.getByTestId("join-create").tap();
  await page.getByTestId("registration-name-field").fill("satoshi-fan");
  await expect(page.getByTestId("registration-availability")).toHaveAttribute("data-tone", "vote");
  await page.getByTestId("registration-next").tap();
  const decline = page.getByTestId("instant-offer-decline");
  await expect(decline.or(page.getByTestId("registration-fee"))).toBeVisible();
  if (await decline.isVisible()) await decline.tap();
  const before = await prompts(page);
  await page.getByTestId("registration-pay").tap();
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
  expect(await prompts(page)).toBe(before + 1);
  await expect(page.getByTestId("registration-confirm").getByTestId("grant-sheet")).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByTestId("registration-pay")).toBeHidden();
  await enterPin(page, "grant-sheet-pin", PIN);
  await expect(page.getByTestId("registration-stepper")).toBeVisible({ timeout: 15_000 });
});

test("closing the withdraw sheet during its step ends the request and asks nothing more", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&prompt=cancel");
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId("profile-withdraw").tap();
  await page.getByTestId("withdraw-next").tap();
  await expect(page.getByTestId("withdraw-quote")).toBeVisible();
  await page.getByTestId("withdraw-go").tap();
  await expect(page.getByTestId("withdraw-sheet").getByTestId("grant-sheet-pin-keys")).toBeVisible();
  const asked = await prompts(page);
  await page.getByTestId("withdraw-sheet").getByRole("button", { name: "Close" }).tap();
  await expect(page.getByTestId("withdraw-sheet")).toHaveCount(0);
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await expect(page.getByRole("dialog", { name: "Authorize" })).toHaveCount(0);
  expect(await prompts(page)).toBe(asked);
});

test("a grant asked after its question closed keeps a sheet of its own, which does not ask by itself", async ({ page }) => {
  await openPhone(page, "recovery-one", "light", "&prompt=hold");
  await page.getByTestId("breakdown-shielded").tap();
  await settle(page);
  await page.getByTestId("balance-info-sheet").getByTestId("unfinished-finish").tap();
  const before = await prompts(page);
  await page.getByTestId("restore-to-self").tap();
  // The balance's sheet does not host the recovery's step: the request is a sheet of its own.
  await expect(page.getByRole("dialog", { name: "Authorize" }).getByTestId("grant-sheet-biometric")).toBeVisible();
  await expect(page.getByTestId("balance-info-sheet").getByTestId("grant-sheet")).toHaveCount(0);
  expect(await prompts(page)).toBe(before);
});

test("a tap landing on Confirm as it shows does nothing: no prompt, the review stays (QT-059)", async ({ page }) => {
  await openPhone(page, "funded", "light", "&prompt=hold");
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-amount").fill(AMOUNT.coreToShielded);
  const before = await prompts(page);
  const after = await pressAsItShows(page, GO.coreToShielded, () => page.getByTestId("transfer-continue").tap(), (go) => go.tap({ force: true }));
  expect(after).toBeLessThan(600);
  const go = page.getByTestId(GO.coreToShielded);
  await armed(go);
  expect(await prompts(page)).toBe(before);
  await expect(page.getByTestId("grant-sheet")).toHaveCount(0);
  await expect(page.getByTestId(BODY.coreToShielded)).toHaveAttribute("data-step", "confirm");
  // Armed, a tap is the authorisation as before.
  await go.tap();
  await page.getByTestId("fixture-system-prompt").waitFor();
  expect(await prompts(page)).toBe(before + 1);
});
