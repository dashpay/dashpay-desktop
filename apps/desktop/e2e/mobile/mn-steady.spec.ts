import { expect, test, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone, settle } from "./phone";
import { boxOf } from "./reach";

// Masternodes on a phone hold their controls still (audit C-03, C-04, C-25): the tab control stays
// where it was tapped on every tab, and a wizard sheet keeps one box from its first step to its last,
// its footer naming no step its step list already shows.

async function masternodes(page: Page, scenario: string, extra = "") {
  await page.clock.setFixedTime(FIXTURE_NOW);
  await openPhone(page, scenario, "light", extra);
  await fromMore(page, "masternodes");
  await page.getByTestId("page-masternodes").waitFor();
}

for (const scale of [1, 1.3])
  test.describe(`text ×${scale}`, () => {
    const extra = scale === 1 ? "" : `&textScale=${scale}`;

    test("the tab control is at one place on every tab (C-04)", async ({ page }) => {
      await masternodes(page, "governance", extra);
      const tabs = page.getByTestId("masternodes-tabs");
      const boxes = [];
      for (const id of ["myMasternodes", "governance", "names", "governance", "myMasternodes"]) {
        await page.getByTestId(`masternodes-tabs-${id}`).tap();
        await expect(page.getByTestId(`masternodes-tabs-${id}`)).toHaveAttribute("aria-selected", "true");
        await settle(page);
        // In the page's own coordinates: a page left scrolled is not the control moving.
        const b = await boxOf(tabs);
        const scrolled = await page.evaluate(() => Math.round(document.querySelector(".app-page:not([hidden]) > main")?.scrollTop ?? 0));
        boxes.push({ id, ...b, y: b.y + scrolled });
      }
      for (const { id, ...b } of boxes) expect(b, id).toEqual((({ id: _, ...first }) => first)(boxes[0]));
    });

    test("the registration wizard keeps one box through its steps (C-03, C-25)", async ({ page }) => {
      await masternodes(page, "reg", extra);
      await page.getByTestId("mn-set-up").tap();
      const sheet = page.getByTestId("reg-sheet");
      const boxes = [];
      const footers: string[] = [];
      for (const step of ["type", "collateral", "operator", "keys"]) {
        if (step === "keys") {
          await page.getByTestId("reg-operator-key").fill("ab".repeat(48));
          await page.getByTestId("reg-service").fill("1.2.3.20:19999");
        }
        if (step !== "type") await page.getByTestId("reg-continue").tap();
        await page.getByTestId(`reg-step-${step}`).waitFor();
        await settle(page);
        boxes.push({ sheet: await boxOf(sheet), next: await boxOf(page.getByTestId("reg-continue")) });
        footers.push(await sheet.locator(".mg-sheet-footer").innerText());
      }
      // The box first: it is what the step-to-step jump was (C-03), whatever the footer says.
      for (const b of boxes) expect(b).toEqual(boxes[0]);
      for (const f of footers) expect(f).not.toMatch(/Step \d+ of \d+/);
    });

    test("Create a proposal keeps one box through its steps (C-03, C-25)", async ({ page }) => {
      await masternodes(page, "governance", extra);
      await page.getByTestId("masternodes-tabs-governance").tap();
      await page.getByTestId("governance-create").tap();
      const sheet = page.getByTestId("create-sheet");
      await page.getByTestId("create-step-1").waitFor();
      await settle(page);
      const first = await boxOf(sheet);
      const footer = await sheet.locator(".mg-sheet-footer").innerText();
      await page.getByTestId("create-name").fill("steady-sheet");
      await page.getByTestId("create-url").fill("https://www.dashcentral.org/p/steady-sheet");
      await page.getByTestId("create-continue").tap();
      await page.getByTestId("create-step-2").waitFor();
      await settle(page);
      // The box first: it is what the step-to-step jump was (C-03), whatever the footer says.
      expect(await boxOf(sheet)).toEqual(first);
      expect(footer).not.toMatch(/Step \d+ of \d+/);
    });
  });
