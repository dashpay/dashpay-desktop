import { expect, test, type Page } from "./base";
import { common } from "../../src/i18n/catalog/common";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone } from "./phone";

// Create a proposal on a phone, its first read of the figures past the bound: Pay says Try again, in
// the middle of the slot the longer Pay label sizes, not at its top.

const timesOut = (page: Page, command: string) =>
  page.evaluate((command) => {
    const ipc = (window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a?: unknown, o?: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = ipc.invoke.bind(ipc);
    let done = false;
    ipc.invoke = (c, a, o) => {
      if (c !== command || done) return invoke(c, a, o);
      done = true;
      return Promise.reject({ code: "platform.timeout", message: "e2e: no answer within the bound", data: null });
    };
  }, command);

test("a phone's Try again sits in the middle of Pay's slot", async ({ page }) => {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, "governance");
  await fromMore(page, "masternodes");
  await page.getByTestId("page-masternodes").waitFor();
  await page.getByTestId("masternodes-tabs-governance").tap();
  await page.getByTestId("governance-create").tap();
  await page.getByTestId("create-name").fill("desktop-translations");
  await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/desktop-translations");
  await page.getByTestId("create-continue").tap();
  await page.getByTestId("create-amount").fill("10");
  await timesOut(page, "governance_preview_proposal");
  await page.getByTestId("create-continue").tap();
  await expect(page.getByTestId("create-sheet").getByText(common.tookTooLong)).toBeVisible();
  const pay = page.getByTestId("create-pay");
  await expect(pay).toHaveText("Try again");
  // Where the words are drawn, not the box they sit in.
  const [text, slot] = await pay.evaluate((button) => {
    const span = button.querySelector(".dash-button-slot > span")!;
    const range = document.createRange();
    range.selectNodeContents(span);
    const middle = (r: DOMRect) => r.top + r.height / 2;
    return [middle(range.getBoundingClientRect()), middle(button.querySelector(".dash-button-slot")!.getBoundingClientRect())];
  });
  expect(Math.abs(text - slot)).toBeLessThanOrEqual(1);
});
