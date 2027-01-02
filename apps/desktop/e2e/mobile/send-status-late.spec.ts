import { expect, test, type Page } from "./base";
import { IDENTITY } from "../../src/fixture/dashpay";
import { PAYEE } from "../wallet";
import { openPhone, settle } from "./phone";

// A phone's Send while a restored wallet's first scan holds back what the app knows of its Shielded balance
// (send-status-late.spec.ts, for a window).
const user = (name: "bob" | "mallory") => `dashpay://user?id=${IDENTITY[name]}&username=${name}`;
const WHO = { "an address": PAYEE, "a contact": user("bob"), "a username": user("mallory"), "a Shielded address": "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2" };
type Who = keyof typeof WHO;
const AMOUNT = "0.0125";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const review = (page: Page) => page.getByTestId("pay-continue");
const from = (page: Page) => page.getByTestId("pay-from");
const answer = (page: Page) => page.evaluate(() => window.__dwFixture!.release("shielded_status"));
const pass = (page: Page, ms: number) => page.clock.runFor(ms);

async function enter(page: Page, who: Who, project: string) {
  await page.clock.install();
  await openPhone(page, "dashpay-registered", "light", "&hold=shielded_status", os(project));
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  const field = page.getByTestId("pay-address");
  await field.waitFor();
  await page.getByTestId("compact-back").tap();
  await field.waitFor({ state: "detached" });
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").waitFor();
  await settle(page);
  await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 1_000);
  await page.getByTestId("money-send").tap();
  await pass(page, 50);
  await field.fill(WHO[who]);
}
async function type(page: Page) {
  if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
  for (const key of AMOUNT) await page.getByTestId(`amount-key-${key === "." ? "point" : key}`).tap();
}
async function pays(page: Page, source: "auto" | "core") {
  await expect(review(page)).toBeEnabled();
  await expect(from(page)).toHaveAttribute("data-source", source);
  await expect(page.getByTestId("pay-amount")).toHaveValue(AMOUNT);
}

for (const who of ["an address", "a contact", "a username"] as const) {
  const steps = who !== "a username";

  test(`${who}, an answer after one second: Shielded pays first`, async ({ page }, info) => {
    await enter(page, who, info.project.name);
    await pass(page, 1_000);
    await answer(page);
    await page.clock.resume();
    await type(page);
    await pays(page, "auto");
  });

  test(`${who}, no answer, and one after five seconds with an amount typed: ${steps ? "the Dash wallet pays until then" : "it is waited for"}`, async ({ page }, info) => {
    await enter(page, who, info.project.name);
    await pass(page, 5_000);
    await page.clock.resume();
    await type(page);
    await expect(page.getByTestId("pay-address-form").or(page.getByTestId("pay-contact-form"))).toContainText("Syncing Shielded…");
    if (steps) await pays(page, "core");
    else await expect(review(page)).toBeDisabled();
    await answer(page);
    await expect(page.getByText("Syncing Shielded…")).toHaveCount(0);
    await pays(page, "auto");
  });

  test(`${who}, Shielded picked: it is waited for, and the form says so`, async ({ page }, info) => {
    await enter(page, who, info.project.name);
    await page.clock.resume();
    await type(page);
    await page.getByTestId("compact-title").tap();
    await page.getByTestId("pay-from-fold").tap();
    await settle(page);
    await page.getByTestId("pay-from-shielded").tap();
    await pass(page, 5_000);
    await expect(from(page)).toHaveAttribute("data-source", "shielded");
    await expect(page.getByText("Syncing Shielded…").first()).toBeVisible();
    await expect(review(page)).toBeDisabled();
    await answer(page);
    await expect(review(page)).toBeEnabled();
    await expect(from(page)).toHaveAttribute("data-source", "shielded");
    await expect(page.getByTestId("pay-amount")).toHaveValue(AMOUNT);
  });
}

for (const source of ["core", "shielded"] as const)
  test(`a Shielded address, ${source === "core" ? "the Dash wallet" : "Shielded"} picked: it is waited for, and the form says so`, async ({ page }, info) => {
    await enter(page, "a Shielded address", info.project.name);
    await page.clock.resume();
    await type(page);
    await page.getByTestId("compact-title").tap();
    await page.getByTestId("pay-from-fold").tap();
    await page.getByTestId(`pay-from-${source}`).tap();
    await pass(page, 5_000);
    await expect(page.getByText("Syncing Shielded…").first()).toBeVisible();
    await expect(review(page)).toBeDisabled();
    await answer(page);
    await expect(review(page)).toBeEnabled();
    await expect(from(page)).toHaveAttribute("data-source", source);
  });
