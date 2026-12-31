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
