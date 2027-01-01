import { expect, test } from "@playwright/test";
import { MAX_HELD_REASONS, MAX_LEAVES } from "./max-held-reasons-cases";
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
  for (const [name, scenario, notes] of MAX_LEAVES) {
    test(`what Max leaves ${name} ${theme}`, async ({ page }, info) => {
      await page.goto(fixtureUrl(scenario, theme));
      await page.getByTestId("hero").waitFor();
      await openTransfer(page, "coreToPlatform");
      // A coin that dust protection keeps out is named nowhere.
      if (name === "dust") await expect(page.getByTestId("transfer-sheet").getByText(/lock/i)).toHaveCount(0);
      await page.getByTestId("transfer-max").click();
      await expect(page.getByTestId("transfer-amount")).not.toHaveValue("");
      await page.getByTestId("transfer-continue").click();
      await expect(page.getByTestId("platform-fund-go")).toBeEnabled();
      await expect(page.getByTestId("core-max-note")).toHaveText([...notes]);
      if (process.env.DW_WRITE_SCREENSHOTS === "1") {
        await fontsReady(page);
        await page.screenshot({ path: artifactPath(info, `max-leaves-${name}-${theme}.png`), animations: "disabled", caret: "hide" });
      }
    });
  }
}
