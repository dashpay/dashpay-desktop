import { expect, test } from "./base";
import { run } from "../transfer";
import { openPhone } from "./phone";

const shots = process.env.DW_ROUTE_SHOTS;

test("protocol 16 refusal fits the phone transfer sheet", async ({ page }, info) => {
  await openPhone(page, "protocol16-refusals");
  await run(page, "platformToCore");
  await expect(page.getByTestId("platform-move-refusal")).toHaveText(/Dash Platform's rules changed\. Nothing was sent\. Update DashPay(?: Desktop)?, then try again\./);
  if (shots && info.project.name === "iphone-webkit") {
    await page.screenshot({ path: `${shots}/after-phone-protocol16-move-refusal.png`, fullPage: true });
  }
});
