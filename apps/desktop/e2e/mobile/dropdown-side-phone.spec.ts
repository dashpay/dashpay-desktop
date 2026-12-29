import { expect, test } from "./base";
import { openPhone, settle } from "./phone";

// A phone's lists hang where their callers put them (components/Dropdown.tsx): the window's side rule never
// changes `data-align` in the compact layout. Transfer gives its From list the start and its To list the end.
test("a phone's Transfer lists keep the side their caller gives", async ({ page }) => {
  await openPhone(page, "funded");
  await page.getByTestId("hero").waitFor();
  await page.getByTestId("shortcut-transfer").tap();
  await page.getByTestId("transfer-from").waitFor();
  await settle(page);
  for (const [end, given] of [["from", "start"], ["to", "end"]] as const) {
    await page.getByTestId(`transfer-${end}`).tap();
    await expect(page.getByTestId("transfer-picker")).toHaveAttribute("data-align", given);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("transfer-picker")).toHaveCount(0);
  }
});
