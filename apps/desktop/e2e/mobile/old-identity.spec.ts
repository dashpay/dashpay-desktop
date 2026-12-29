import { expect, test } from "./base";
import { fromMore, horizontalOverflow, openPhone, settle } from "./phone";

// #2095 on a phone: My profile ▸ Usernames ▸ Use a private key.

for (const extra of ["", "&lang=de", "&lang=ar"]) {
  test(`a username moves here from the Usernames sheet, and every step fits${extra}`, async ({ page }) => {
    await openPhone(page, "dashpay-one-username", "light", extra);
    await fromMore(page, "profile");
    await page.getByTestId("profile-usernames-row").tap();
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("old-identity-open").tap();
    const sheet = page.getByTestId("old-identity-sheet");
    await page.getByTestId("old-identity-key").fill("fixture-key-master");
    await page.getByTestId("old-identity-find").tap();
    await expect(page.getByTestId("old-identity-problem")).not.toBeEmpty();
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("old-identity-key").fill("fixture-key-dave");
    await page.getByTestId("old-identity-find").tap();
    await page.getByTestId("old-identity-name").first().tap();
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("old-identity-move").tap();
    await expect(page.getByTestId("old-identity-done")).toBeVisible();
    expect(await horizontalOverflow(page)).toEqual([]);
    await page.getByTestId("old-identity-finish").tap();
    await expect(sheet).toHaveCount(0);
    await expect(page.getByTestId("profile-usernames-row-sheet").getByTestId("profile-name-row")).toHaveCount(2);
  });
}

test("the button stays above the keyboard while the key is looked up, and the key can't change meanwhile", async ({ page }) => {
  await openPhone(page, "dashpay-one-username");
  await fromMore(page, "profile");
  await page.getByTestId("profile-usernames-row").tap();
  await page.getByTestId("old-identity-open").tap();
  const key = page.getByTestId("old-identity-key");
  const find = page.getByTestId("old-identity-find");
  await expect(page.getByTestId("old-identity-sheet").getByRole("button", { name: "Cancel" })).toHaveCount(0);
  await page.evaluate(() => document.documentElement.style.setProperty("--keyboard-inset", "300px"));
  await key.fill("fixture-key-master");
  await settle(page);
  const pinned = () => find.evaluate((el) => ({ position: getComputedStyle(el.parentElement!).position, top: Math.round(el.getBoundingClientRect().top) }));
  const before = await pinned();
  expect(before.position).toBe("sticky");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("old_identity_check"));
  await find.tap();
  await expect(find).toBeDisabled();
  expect(await pinned()).toEqual(before);
  await key.fill("fixture-key-dave");
  await expect(key).toHaveValue("fixture-key-master");
  await release.evaluate((go) => go());
  await expect(page.getByTestId("old-identity-problem")).not.toBeEmpty();
});
