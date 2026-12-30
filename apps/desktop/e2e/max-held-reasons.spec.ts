import { expect, test } from "@playwright/test";
import { MAX_HELD_REASONS } from "./max-held-reasons-cases";
import { artifactPath, fixtureUrl, fontsReady, FUNCTIONAL_THEMES, openTransfer } from "./helpers";

for (const theme of FUNCTIONAL_THEMES) {
  for (const [name, scenario, message] of MAX_HELD_REASONS) {
    test(`held reason ${name} ${theme}`, async ({ page }, info) => {
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("hero").waitFor();
      await openTransfer(page, "coreToPlatform");
      await page.getByTestId("transfer-max").click();
      await expect(page.getByTestId("transfer-fee")).toHaveText(message);
      if (process.env.DW_WRITE_SCREENSHOTS === "1") {
        await fontsReady(page);
        await page.screenshot({ path: artifactPath(info, `max-held-${name}-${theme}.png`), animations: "disabled", caret: "hide" });
      }
    });
  }
}
