import { LANGS } from "../languageFit";
import { MAX_HELD_REASONS, MAX_LEAVES } from "../max-held-reasons-cases";
import { artifactPath, fontsReady, openTransfer, THEMES } from "../helpers";
import { expect, test } from "./base";
import { openPhone, settle } from "./phone";

const os = (name: string) => (name.startsWith("android") ? "android" : "ios") as "android" | "ios";

const themes = process.env.DW_SCREENSHOT_THEMES === "1" ? THEMES : (["light"] as const);

for (const theme of themes) {
  for (const [name, scenario, message] of MAX_HELD_REASONS) {
    test(`held reason ${name} ${theme}`, async ({ page }, info) => {
      await openPhone(page, scenario, theme, "", os(info.project.name));
      await openTransfer(page, "coreToPlatform");
      await page.getByTestId("transfer-max").tap();
      await settle(page);
      await expect(page.getByTestId("transfer-fee")).toHaveText(message);
      if (process.env.DW_WRITE_SCREENSHOTS === "1") {
        await fontsReady(page);
        await page.screenshot({ path: artifactPath(info, `max-held-${name}-${theme}.png`), animations: "disabled", caret: "hide" });
      }
    });
  }
  for (const [name, scenario, notes] of MAX_LEAVES) {
    test(`what Max leaves ${name} ${theme}`, async ({ page }, info) => {
      await openPhone(page, scenario, theme, "", os(info.project.name));
      await openTransfer(page, "coreToPlatform");
      // A coin that dust protection keeps out is named nowhere.
      if (name === "dust") await expect(page.getByTestId("transfer-sheet").getByText(/lock/i)).toHaveCount(0);
      await page.getByTestId("transfer-max").tap();
      await expect(page.getByTestId("transfer-amount")).not.toHaveValue("");
      await page.getByTestId("transfer-continue").tap();
      await expect(page.getByTestId("platform-fund-go")).toBeEnabled();
      await expect(page.getByTestId("core-max-note")).toHaveText([...notes]);
      await settle(page);
      if (process.env.DW_WRITE_SCREENSHOTS === "1") {
        await fontsReady(page);
        await page.screenshot({ path: artifactPath(info, `max-leaves-${name}-${theme}.png`), animations: "disabled", caret: "hide" });
      }
    });
  }
}

for (const [width, height, scale] of [[360, 740, "1"], [360, 780, "1.3"]] as const)
  test(`with nothing free, what is locked is said whole in every language, ${width}×${height} at text size ${scale}`, async ({ page }, info) => {
    test.slow();
    await page.setViewportSize({ width, height });
    await openPhone(page, "transfer-max-locked-only", "light", `&textScale=${scale}`, os(info.project.name));
    const hint = page.getByTestId("transfer-fee");
    for (const lang of ["en", ...LANGS]) {
      await page.evaluate((tag) => window.__dwFixture!.setLanguage(tag), lang);
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await openTransfer(page, "coreToPlatform");
      await settle(page);
      await expect(page.getByTestId("transfer-max")).toBeDisabled();
      await expect(hint).toContainText("0.002");
      await hint.scrollIntoViewIfNeeded();
      await expect(hint, lang).toBeInViewport({ ratio: 1 });
      const [cut, over] = await hint.evaluate((el) => {
        const box = el.getBoundingClientRect();
        const at = document.elementFromPoint(box.left + box.width / 2, box.bottom - 3);
        return [el.scrollHeight - el.clientHeight, !el.contains(at)];
      });
      expect(cut, `${lang}: cut`).toBeLessThanOrEqual(1);
      expect(over, `${lang}: covered`).toBe(false);
      await page.getByTestId("transfer-sheet").locator(".sheet-close").tap();
      await expect(page.getByTestId("transfer-sheet")).toHaveCount(0);
    }
  });
