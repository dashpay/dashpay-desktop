import type { Page } from "@playwright/test";
import { expect, test } from "./base";
import { LANGS } from "../languageFit";
import { enterHeld, openPending, PENDING, prepared, rowsSeen, shielded, watchRows } from "../sendAnyPlace";
import { openPhone, settle } from "./phone";

// "Any balance" has its place in the phone's From sheet too while Shielded is still being prepared (#3244).
for (const state of PENDING)
  test(`the balances in From's sheet keep their place as the username is found: Shielded ${state}`, async ({ page }, info) => {
    await openPending(page, state, "", async () => {
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-send").tap();
    }, async (options) => openPhone(page, "dashpay-registered", "light", options, info.project.name.startsWith("android") ? "android" : "ios"));
    const find = await enterHeld(page);
    await page.getByTestId("pay-from-fold").tap();
    const any = page.getByTestId("pay-from-auto");
    if (state === "isn't read yet" || state === "isn't bound yet") await expect(any.getByRole("radio")).toBeChecked();
    else {
      await expect(any).toContainText("Syncing…");
      await expect(any.getByRole("radio")).toBeDisabled();
    }
    const core = page.getByTestId("pay-from-core");
    await settle(page);
    await watchRows(page);
    await find();
    await expect(page.getByTestId("pay-payee-name")).toContainText("Mallory");
    // A scan is not waited for: their Dash address is paid meanwhile.
    if (state.includes("scan")) await expect(any.getByRole("radio")).toBeDisabled();
    else await expect(any.getByRole("radio")).toBeChecked();
    await page.waitForTimeout(500);
    expect(await rowsSeen(page)).toHaveLength(1);
    await core.tap();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "core");
  });

test("From's sheet says why Any balance is off once Shielded turned out to be empty", async ({ page }, info) => {
  await openPending(page, "isn't bound yet", "", async () => {
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
  }, async (options) => openPhone(page, "dashpay-registered", "light", options, info.project.name.startsWith("android") ? "android" : "ios"));
  await page.getByTestId("pay-from-fold").tap();
  await settle(page);
  await watchRows(page);
  await prepared(page, "isn't bound yet", false);
  const any = page.getByTestId("pay-from-auto");
  await expect(any).toContainText("Your Shielded balance is empty.");
  await expect(any.getByRole("radio")).toBeDisabled();
  await page.waitForTimeout(500);
  expect(await rowsSeen(page)).toHaveLength(1);
});

// What the row can turn into while the sheet is open, and what it says then.
const HELD = { balance: "0", held: [{ activityId: "h", transition: "1".repeat(64), credits: "30000000000" }], heldCredits: "30000000000" };
const SCANNED = { account: "bound", ready: true, scanning: false };
const TURNS = [
  ["held by an earlier payment", { ...SCANNED, ...HELD }, /part of your Shielded balance/i],
  ["empty", { ...SCANNED, balance: "0" }, "Your Shielded balance is empty."],
  ["not available", { active: false }, "Shielded is not available."],
  ["ready", SCANNED, null],
] as const;
const openFrom = async (page: Page, os: "ios" | "android", extra = "") => {
  await openPending(page, "is in its first scan", extra, async () => {
    await page.getByTestId("tab-money").tap();
    await page.getByTestId("money-send").tap();
  }, async (options) => openPhone(page, "dashpay-registered", "light", options, os));
  await page.getByTestId("pay-from-fold").tap();
  await settle(page);
};

for (const [turns, set, says] of TURNS)
  test(`a balance pressed in From's sheet while Any balance syncs is chosen though Shielded turns out ${turns} before the release`, async ({ page }, info) => {
    await page.setViewportSize({ width: 360, height: 800 });
    await openFrom(page, info.project.name.startsWith("android") ? "android" : "ios");
    const any = page.getByTestId("pay-from-auto");
    await expect(any).toContainText("Syncing…");
    await watchRows(page);
    // Near its upper edge: a list that grows upwards or downwards takes the row away from there.
    const box = (await page.getByTestId("pay-from-platform").boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + 4);
    await page.mouse.down();
    await shielded(page, set);
    await expect(any).not.toContainText("Syncing…");
    if (says) await expect(any).toContainText(says);
    await page.waitForTimeout(300);
    await page.mouse.up();
    await expect(page.getByTestId("pay-from")).toHaveAttribute("data-source", "platform");
    expect(new Set((await rowsSeen(page)).filter(Boolean))).toHaveProperty("size", 1);
  });

for (const scale of [1, 1.3, 1.5])
  test(`Any balance keeps one height in From's sheet in every language on a 360 px phone, text size ${scale}`, async ({ page }, info) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width: 360, height: 800 });
    await openFrom(page, info.project.name.startsWith("android") ? "android" : "ios", `&textScale=${scale}`);
    const row = page.getByTestId("pay-from-auto");
    const line = row.locator(".pay-from-balance");
    const seen: Record<string, number> = {};
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await shielded(page, { active: true, ready: false, scanning: true, held: [], heldCredits: "0", balance: "125000000000" });
      await expect(row.getByRole("radio")).toBeDisabled();
      seen[`${lang}, syncing`] = Math.round((await row.boundingBox())!.height * 10) / 10;
      let before = await line.innerText();
      for (const [turns, set] of TURNS) {
        await shielded(page, { active: true, held: [], heldCredits: "0", balance: "125000000000", ...set });
        if (turns === "ready") await expect(row.getByRole("radio")).toBeEnabled();
        else await expect(line).not.toHaveText(before);
        before = await line.innerText();
        const at = await row.evaluate((r) => {
          const text = r.querySelector(".pay-from-balance")!;
          return { height: r.getBoundingClientRect().height, whole: text.scrollHeight <= text.clientHeight + 1 && text.scrollWidth <= text.clientWidth + 1 };
        });
        expect(at.whole, `${lang}, ${turns}: ${before}`).toBe(true);
        seen[`${lang}, ${turns}`] = Math.round(at.height * 10) / 10;
      }
    }
    expect([...new Set(Object.values(seen))], JSON.stringify(seen)).toHaveLength(1);
  });

for (const scale of [1, 1.3, 1.5])
  test(`on Accept and pay, Any balance is as high as while it syncs, in every language on a 360 px phone, text size ${scale}`, async ({ page }, info) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width: 360, height: 800 });
    await openFrom(page, info.project.name.startsWith("android") ? "android" : "ios", `&textScale=${scale}`);
    const row = page.getByTestId("pay-from-auto");
    const heights = [(await row.boundingBox())!.height];
    await page.keyboard.press("Escape");
    await page.getByTestId("pay-address").fill("Grace");
    await page.getByTestId("pay-picker-row").filter({ hasText: "Grace Hopper" }).tap();
    await page.getByTestId("pay-banner").waitFor();
    await page.getByTestId("pay-from-fold").tap();
    await settle(page);
    await expect(row).toContainText("Accept and pay can only use your Dash wallet balance.");
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      const text = await row.locator(".pay-from-balance").evaluate((e) => e.scrollHeight <= e.clientHeight + 1 && e.scrollWidth <= e.clientWidth + 1);
      expect(text, `${lang}: nothing of it is cut`).toBe(true);
      heights.push((await row.boundingBox())!.height);
    }
    expect(new Set(heights.map(Math.round))).toHaveProperty("size", 1);
  });
