import { expect, test } from "./base";
import { asksAgain, EARLIER, earlierStep, LOOK, SHIELDED_ADDRESS, went, type Earlier } from "../earlierStep";
import { armed, authorize } from "../helpers";
import { RECIPIENTS, stepThenPayment } from "../stepAndPayment";
import { horizontalOverflow, openPhone, settle } from "./phone";

// The same on a phone: an earlier step into Shielded is named as such, and the sentence goes once it is settled.

/** A phone calls the app DashPay. */
const SAID = { ...EARLIER, sending: EARLIER.sending.replace("DashPay Desktop", "DashPay") };

for (const is of ["unknown", "sending"] as Earlier[])
  test(`an earlier step into Shielded that turns up at Send is named as such, and goes once it is settled (${is})`, async ({ page }, info) => {
    await page.clock.install();
    await openPhone(page, "shielded-empty", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
    await page.getByTestId("hero").waitFor();
    await page.getByTestId("shortcut-send").tap();
    await page.getByTestId("pay-address").fill(SHIELDED_ADDRESS);
    await page.getByTestId("compact-title").tap();
    await page.getByTestId("pay-amount").tap();
    for (const k of ["0", "point", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
    await page.getByTestId("pay-from-fold").tap();
    await page.getByTestId("pay-from-core").tap();
    await expect(page.getByTestId("pay-from-fold-sheet")).toHaveCount(0);
    await page.getByTestId("compact-title").tap();
    const review = page.getByTestId("pay-continue");
    await review.and(page.locator(":enabled")).tap();
    const go = page.getByTestId("pay-route-go");
    await armed(go);
    const before = await went(page);
    await earlierStep(page, is);
    await authorize(page, go);
    const refused = page.getByTestId("pay-route-refused");
    await expect(refused).toHaveText(SAID[is]);
    await settle(page);
    await expect(refused).toBeInViewport({ ratio: 1 });
    expect(await horizontalOverflow(page)).toEqual([]);
    expect(await went(page)).toEqual({ asked: 1, payments: before.payments });

    await page.goBack();
    await expect(page.getByTestId("pay-route-sheet")).toHaveCount(0);
    const problem = page.getByTestId("pay-problem");
    await expect(problem).toHaveText(SAID[is]);
    await expect(page.getByTestId("pay-amount")).toHaveValue("0.1");
    await expect(review).toBeDisabled();
    await earlierStep(page, null);
    await asksAgain(page, () => expect(problem).toHaveCount(0, LOOK));
    await review.and(page.locator(":enabled")).tap();
    await authorize(page, go);
    await expect.poll(() => went(page)).toEqual({ asked: 2, payments: before.payments + 1 });
  });

for (const to of RECIPIENTS)
  test(`beside a payment to ${to} without an answer, the earlier step is said first and alone, then Review asks`, async ({ page }, info) => {
    await page.clock.install();
    await openPhone(page, "dashpay-registered", "light", "", info.project.name.startsWith("android") ? "android" : "ios");
    await page.getByTestId("hero").waitFor();
    await stepThenPayment(page, to, (id) => page.getByTestId(id).tap(), () => page.goBack());
  });
