import { expect, test } from "./base";
import { fromMore, openPhone } from "./phone";

// A wallet's first passphrase that may be in force although setting it failed: the phone says so until the app is
// opened again, whatever takes the page away.

const UNCLEAR = "Keep the new passphrase. Close and reopen the app. If it asks for a passphrase, use the new one.";

test("one that may be in force says so once the page is back, and again when its sheet is opened again", async ({ page }) => {
  await openPhone(page, "unencrypted");
  await fromMore(page, "settings-security");
  await page.evaluate(() => void (window.__dwFixture!.world.changeUnclear = true));
  await page.getByTestId("settings-encrypt").tap();
  await page.getByTestId("settings-encrypt-new").fill("a long passphrase");
  await page.getByTestId("settings-encrypt-repeat").fill("a long passphrase");
  await page.getByTestId("settings-encrypt-submit").tap();
  const said = page.getByTestId("settings-encrypt-unclear");
  await expect(said).toContainText(UNCLEAR);
  const release = await page.evaluateHandle(() => {
    const f = window.__dwFixture!;
    const release = f.hold("lock_status", undefined, true);
    f.emit({ kind: "eventsOverflowed" });
    return release;
  });
  await expect(page.getByTestId("lock-screen")).toBeVisible();
  await expect(said).toHaveCount(0);
  await release.evaluate((r) => r());
  await expect(said).toContainText(UNCLEAR);
  await page.getByTestId("settings-encrypt-unclear-close").tap();
  await expect(said).toHaveCount(0);
  await page.getByTestId("settings-encrypt").tap();
  await expect(said).toContainText(UNCLEAR);
});
