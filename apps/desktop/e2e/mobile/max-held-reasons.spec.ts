import { MAX_HELD_REASONS } from "../max-held-reasons-cases";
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
}
