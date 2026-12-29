import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl } from "./helpers";
import { deliverConnect, quoted } from "./connect";
import { toAdvanced } from "./identities";

const calls = (page: Page, command: string) =>
  page.evaluate((name) => window.__dwFixture!.calls.filter((call) => call === name).length, command);

async function open(page: Page, scenario: string, route: "profile" | "contacts") {
  await page.goto(fixtureUrl(scenario, "light"));
  await page.getByTestId("toolbar").waitFor();
  await page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route }), route);
}

async function topUp(page: Page, original: string, amount: string) {
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "confirm");
  await expect(page.getByTestId("topup-quote")).toContainText(amount);
  expect(await calls(page, "credits_top_up")).toBe(0);
  await authorize(page, page.getByTestId("topup-pay"));
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-outcome", "applied");
  expect(await calls(page, original)).toBe(1);
  await page.getByTestId("topup-done").click();
  expect(await calls(page, original)).toBe(1);
}

for (const { label, outcome, amount } of [
  { label: "alice-77", outcome: "done", amount: "0.02046 tDASH" },
  { label: "dashpal", outcome: "voting", amount: "0.22046 tDASH" },
]) {
  test(`tops up before retrying username registration for ${label}`, async ({ page }) => {
    await open(page, "dashpay-no-username-short", "profile");
    await page.getByTestId("profile-choose-name").click();
    await page.getByTestId("registration-name-field").fill(label);
    await page.getByTestId("registration-next").click();
    const confirm = page.getByTestId("registration-pay");
    await authorize(page, confirm);
    await topUp(page, "register_name", amount);
    await authorize(page, confirm);
    await expect(page.getByTestId("registration-screen")).toHaveAttribute("data-kind", outcome);
    expect(await calls(page, "credits_top_up")).toBe(1);
  });
}

test("tops up before retrying a contact request", async ({ page }) => {
  await open(page, "dashpay-low-credits", "contacts");
  await page.getByTestId("contacts-add").click();
  await page.getByRole("searchbox", { name: "Search username" }).fill("mal");
  await page.getByTestId("add-contact-hit").filter({ hasText: "Mallory" }).click();
  const send = page.getByTestId("add-contact-send");
  await authorize(page, send);
  await topUp(page, "dashpay_send_request", "0.01 tDASH");
  await authorize(page, send);
  await expect(page.getByTestId("add-contact-line")).toHaveText("Contact request sent.");
});

test("tops up before accepting a contact request from the bell", async ({ page }) => {
  await open(page, "dashpay-low-credits", "contacts");
  await page.getByTestId("toolbar-bell").click();
  const accept = page.getByTestId("bell-accept").first();
  await authorize(page, accept);
  await expect(page.getByTestId("topup-sheet")).toBeVisible();
  await expect(page.getByTestId("bell-popover")).toHaveCount(0);
  await topUp(page, "dashpay_accept_request", "0.01 tDASH");
  await authorize(page, accept);
  await expect(page.locator(".toast-host")).toContainText("are now contacts.");
});

test("tops up before retrying a profile update", async ({ page }) => {
  await open(page, "dashpay-low-credits", "profile");
  await page.getByTestId("profile-edit").click();
  const name = page.getByTestId("edit-profile-name");
  const save = page.getByTestId("edit-profile-save");
  await name.fill("Alice L.");
  await authorize(page, save);
  await topUp(page, "dashpay_update_profile", "0.01 tDASH");
  await expect(name).toHaveValue("Alice L.");
  await authorize(page, save);
  await expect(page.getByTestId("profile-name")).toHaveText("Alice L.");
});

test("tops up before approving App Connect keys", async ({ page }) => {
  await open(page, "dashpay-low-credits", "profile");
  await deliverConnect(page, "ok");
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-step", "confirm");
  await authorize(page, page.getByTestId("topup-pay"));
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-outcome", "applied");
  expect(await calls(page, "app_connect_approve")).toBe(0);
  await page.getByTestId("topup-done").click();
  await quoted(page);
  expect(await calls(page, "app_connect_approve")).toBe(0);
  await authorize(page, page.getByTestId("connect-approve"));
  await expect(page.getByTestId("connect-done")).toBeVisible();
});

test("tops up before disconnecting an app", async ({ page }) => {
  await open(page, "dashpay-disconnect-short", "profile");
  await toAdvanced(page);
  await page.getByTestId("connected-app-disconnect").first().click();
  await expect(page.getByTestId("topup-quote")).toBeVisible();
  await authorize(page, page.getByTestId("topup-pay"));
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-outcome", "applied");
  await page.getByTestId("topup-done").click();
  await expect(page.getByTestId("disconnect-fee")).toContainText("DASH");
  expect(await calls(page, "app_connect_disconnect")).toBe(0);
  await authorize(page, page.getByTestId("disconnect-confirm"));
  await expect(page.getByTestId("connected-apps-done")).toBeVisible();
});

test("a pending top-up finishes the same payment before the profile update can continue", async ({ page }) => {
  await open(page, "dashpay-short-pending", "profile");
  await page.getByTestId("profile-edit").click();
  await page.getByTestId("edit-profile-name").fill("Alice L.");
  await authorize(page, page.getByTestId("edit-profile-save"));
  await authorize(page, page.getByTestId("topup-pay"));
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-outcome", "proofWaiting");
  expect(await calls(page, "dashpay_update_profile")).toBe(1);
  await authorize(page, page.getByTestId("topup-finish"));
  await expect(page.getByTestId("topup-body")).toHaveAttribute("data-outcome", "applied");
  expect(await calls(page, "credits_top_up")).toBe(1);
  expect(await calls(page, "credits_resume_top_up")).toBe(1);
  await page.getByTestId("topup-done").click();
  await authorize(page, page.getByTestId("edit-profile-save"));
  await expect(page.getByTestId("profile-name")).toHaveText("Alice L.");
});

test("insufficient Dash offers Receive and preserves the profile edits", async ({ page }) => {
  await open(page, "dashpay-short-unfunded", "profile");
  await page.getByTestId("profile-edit").click();
  await page.getByTestId("edit-profile-name").fill("Alice L.");
  await authorize(page, page.getByTestId("edit-profile-save"));
  await expect(page.getByTestId("topup-quote-error")).toContainText("Not enough Dash");
  expect(await calls(page, "credits_top_up")).toBe(0);
  await page.getByTestId("topup-receive").click();
  await expect(page.getByTestId("page-receive")).toBeVisible();
  await expect(page.getByTestId("edit-profile-discard")).toHaveCount(0);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
  await expect(page.getByTestId("edit-profile-name")).toHaveValue("Alice L.");
});
