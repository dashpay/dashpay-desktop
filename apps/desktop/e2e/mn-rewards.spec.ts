import { expect, test, type Page } from "@playwright/test";
import { CLUB, KEY_OTHER, KEY_OWNER, KEY_PAYOUT } from "../src/fixture/masternodes";
import { FIXTURE_PASSPHRASE } from "../src/fixture/scenarios";
import { FIXTURE_NOW } from "../src/fixture/wallet";
import { seriousAxeViolations } from "./axe";
import { fixtureUrl, fontsReady, FUNCTIONAL_THEMES, trackPageErrors } from "./helpers";

const shots = process.env.DW_ROUTE_SHOTS;
const THEMES = shots ? (["light", "dark"] as const) : FUNCTIONAL_THEMES;

async function open(page: Page, theme: "light" | "dark", scenario = "mn-track", ticking = false) {
  const errors = trackPageErrors(page);
  if (ticking) await page.clock.install({ time: FIXTURE_NOW });
  else await page.clock.setFixedTime(FIXTURE_NOW);
  await page.goto(fixtureUrl(scenario, theme));
  await page.getByTestId("sidebar-masternodes").click();
  await expect(page.getByTestId("mn-rewards")).toContainText("0.42");
  return errors;
}

async function shot(page: Page, name: string, theme: string) {
  if (!shots || test.info().project.name !== "chromium") return;
  await fontsReady(page);
  await page.screenshot({ path: `${shots}/${name}-${theme}.png`, animations: "disabled" });
}

async function add(page: Page, role: "owner" | "payout", theme?: string) {
  const secret = role === "owner" ? KEY_OWNER : KEY_PAYOUT;
  await page.getByTestId(`mn-add-${role}`).click();
  if (theme) await shot(page, `add-${role}`, theme);
  await page.getByTestId("mn-add-key-input").fill(secret);
  await page.getByTestId("mn-add-key-submit").click();
  await expect(page.getByTestId("mn-add-key-result")).toContainText("Platform identity");
  if (theme) await shot(page, `saved-${role}`, theme);
  await page.getByTestId("mn-add-key-done").click();
  await expect(page.getByTestId(`mn-key-added-${role}`)).toBeVisible();
  expect(await page.evaluate(() => window.__dwCachedText!())).not.toContain(secret);
}

for (const theme of THEMES) {
  test(`regular nodes offer an owner key for registration but no rewards ${theme}`, async ({ page }) => {
    await open(page, theme);
    await page.getByTestId("mn-page-more").click();
    await page.getByTestId("mn-page-more-track").click();
    await page.getByTestId("mn-track-query").fill("192.0.2.55");
    await page.getByTestId("mn-track-find").click();
    await page.getByTestId("mn-track-submit").click();
    await page.getByTestId("mn-add-owner").click();
    await expect(page.getByTestId("mn-add-payout")).toHaveCount(0);
    await expect(page.getByTestId("mn-add-key-role")).toContainText("registration");
    await shot(page, "regular", theme);
    await page.getByTestId("mn-add-key-input").fill(KEY_OWNER);
    await page.getByTestId("mn-add-key-submit").click();
    await expect(page.getByTestId("mn-add-key-result")).toContainText("registration");
    await shot(page, "regular-saved", theme);
    await page.getByTestId("mn-add-key-done").click();
    await expect(page.getByTestId("mn-key-added-owner")).toBeVisible();
    await expect(page.getByTestId("mn-withdraw-open")).toHaveCount(0);
  });

  test(`a locked vault cannot import a reward key or start a payment ${theme}`, async ({ page }) => {
    await page.clock.setFixedTime(FIXTURE_NOW);
    await page.goto(fixtureUrl("mn-locked", theme));
    await page.getByTestId("sidebar-masternodes").click();
    await page.getByTestId(`mn-row-${CLUB}`).click();
    await page.getByTestId("mn-withdraw-open").click();
    await expect(page.getByTestId("mn-withdraw")).toContainText("Unlock to check");
    await expect(page.getByTestId("mn-withdraw-add")).toHaveCount(0);
    await expect(page.getByTestId("mn-withdraw-next")).toHaveCount(0);
    await shot(page, "unlock", theme);
  });

  test(`owner key alone: sweep to the registered payout, recover pending result ${theme}`, async ({ page }) => {
    const errors = await open(page, theme);
    await shot(page, "pane", theme);
    await page.getByTestId("mn-more").click();
    await page.getByTestId("mn-more-add-keys").click();
    await page.getByTestId("mn-add-key-input").waitFor();
    await shot(page, "add", theme);
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.getByTestId("mn-withdraw-open").click();
    await expect(page.getByTestId("mn-withdraw-missing")).toBeVisible();
    await shot(page, "missing", theme);
    await page.getByTestId("mn-withdraw-add").click();
    await page.getByTestId("mn-add-key-input").waitFor();
    await expect(page.getByTestId("mn-add-voting")).toHaveCount(0);
    await add(page, "owner", theme);
    await page.getByTestId("mn-withdraw-max").click();
    await expect(page.getByTestId("mn-withdraw-to")).toHaveCount(0);
    await expect(page.getByTestId("mn-withdraw-p2sh-blocked")).toHaveCount(0);
    await expect(page.getByTestId("mn-withdraw-next")).toBeEnabled();
    await shot(page, "owner", theme);
    await page.getByTestId("mn-withdraw-next").click();
    const review = page.getByTestId("mn-withdraw-review");
    await expect(review).toContainText("0.42");
    await expect(review).toContainText("Added owner key");
    await expect(review).toContainText("yPay");
    await page.getByTestId("mn-withdraw-passphrase").waitFor();
    await shot(page, "owner-review", theme);
    expect(await seriousAxeViolations(page)).toEqual([]);
    await page.getByTestId("mn-withdraw-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("mn-withdraw-send").click();
    await expect(page.getByTestId("mn-withdraw-sent").first()).toBeVisible();
    await expect(page.getByRole("button", { name: "Check again" })).toBeEnabled();
    await shot(page, "pending", theme);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("mn-withdraw")).toHaveCount(0);
    await page.getByTestId("mn-withdraw-open").click();
    await expect(page.getByTestId("mn-withdraw-next")).toHaveCount(0);
    await page.getByRole("button", { name: "Check again" }).click();
    await expect(page.getByTestId("mn-withdraw-done").first()).toContainText("Queued");
    await shot(page, "queued", theme);
    await page.getByRole("button", { name: "Check again" }).click();
    await expect(page.getByTestId("mn-withdraw-done").first()).toContainText("Payment complete");
    await expect(page.getByRole("button", { name: "Check again" })).toHaveCount(0);
    await shot(page, "complete", theme);
    expect(await page.evaluate(() => window.__dwFixture!.world.masternodes.withdrawals)).toMatchObject([{ key: "owner", credits: "42000000000" }]);
    expect(errors).toEqual([]);
  });

  test(`payout key: partial withdrawal to this wallet ${theme}`, async ({ page }) => {
    const errors = await open(page, theme, "mn-track-voting");
    await page.getByTestId("mn-more").click();
    await shot(page, "menu", theme);
    await page.getByTestId("mn-more-add-keys").click();
    await add(page, "payout", theme);
    await page.getByTestId("mn-withdraw-open").click();
    await page.getByTestId("mn-withdraw-amount").fill("0.15");
    await page.getByTestId("mn-withdraw-to").fill("invalid");
    await page.getByTestId("mn-withdraw-next").click();
    await expect(page.getByTestId("mn-withdraw")).toContainText("valid Dash address");
    await shot(page, "invalid", theme);
    await page.getByTestId("mn-withdraw-wallet").click();
    const destination = await page.getByTestId("mn-withdraw-to").inputValue();
    expect(destination).not.toMatch(/^yPay/);
    await shot(page, "payout", theme);
    await page.getByTestId("mn-withdraw-next").click();
    const review = page.getByTestId("mn-withdraw-review");
    await expect(review).toContainText(destination);
    await expect(review).toContainText("0.15");
    await expect(review).toContainText("Added payout key");
    await page.getByTestId("mn-withdraw-passphrase").waitFor();
    await shot(page, "payout-review", theme);
    await page.getByTestId("mn-withdraw-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.getByTestId("mn-withdraw-send").click();
    await expect(page.getByTestId("mn-withdraw-sent").first()).toContainText(destination);
    expect(await page.evaluate(() => window.__dwFixture!.world.masternodes.withdrawals)).toMatchObject([{ key: "payout", credits: "15000000000", destination }]);
    expect(errors).toEqual([]);
  });
  test(`owner key alone: known P2SH payout blocks withdrawal with a clear warning ${theme}`, async ({ page }) => {
    const errors = await open(page, theme);
    await page.evaluate((hash) => { window.__dwFixture!.world.masternodes.p2shPayouts = [hash]; }, CLUB);
    await page.getByTestId("mn-more").click();
    await page.getByTestId("mn-more-add-keys").click();
    await add(page, "owner");
    await page.getByTestId("mn-withdraw-open").click();
    const blocked = page.getByTestId("mn-withdraw-p2sh-blocked");
    await expect(blocked).toContainText("Withdrawal blocked: P2SH payout address");
    await expect(blocked).toContainText("Your rewards are safe on Platform.");
    await expect(page.getByTestId("mn-withdraw-next")).toHaveCount(0);
    await expect(page.getByTestId("mn-withdraw-amount")).toHaveCount(0);
    await shot(page, "owner-p2sh-blocked", theme);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });

  test(`owner key alone on a newer Platform: the sheet asks for an update ${theme}`, async ({ page }) => {
    const errors = await open(page, theme);
    await page.evaluate(() => { window.__dwFixture!.world.masternodes.newerPlatform = true; });
    await page.getByTestId("mn-more").click();
    await page.getByTestId("mn-more-add-keys").click();
    await add(page, "owner");
    await page.getByTestId("mn-withdraw-open").click();
    await expect(page.getByTestId("mn-withdraw")).toContainText("Update DashPay Desktop to withdraw with the owner key.");
    await expect(page.getByTestId("mn-withdraw-next")).toHaveCount(0);
    await shot(page, "owner-newer-platform", theme);
    expect(await seriousAxeViolations(page)).toEqual([]);
    expect(errors).toEqual([]);
  });
}

test("a payout changed during review discards consent without submitting", async ({ page }) => {
  await open(page, "light");
  await page.getByTestId("mn-more").click();
  await page.getByTestId("mn-more-add-keys").click();
  await add(page, "owner");
  await page.getByTestId("mn-withdraw-open").click();
  await page.getByTestId("mn-withdraw-max").click();
  await page.getByTestId("mn-withdraw-next").click();
  await page.getByTestId("mn-withdraw-passphrase").fill(FIXTURE_PASSPHRASE);
  await page.evaluate(() => { window.__dwFixture!.world.masternodes.rewardAddress = "yNewPayoutMn7qR2vWx9KfT4Mn7qR2vWx9"; });
  await page.getByTestId("mn-withdraw-send").click();
  await expect(page.getByTestId("mn-withdraw")).toContainText("Review them again");
  await expect(page.getByTestId("mn-withdraw-review")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("mn_withdraw_credits");
  expect(await page.evaluate((hash) => window.__dwFixture!.world.masternodes.credits[hash], CLUB)).toBe("42000000000");
});

test("an unchecked owner key that Platform does not accept never enables signing", async ({ page }) => {
  await open(page, "light");
  await page.getByTestId("mn-withdraw-open").click();
  await page.getByTestId("mn-withdraw-add").click();
  await page.getByTestId("mn-add-key-input").fill(KEY_OTHER);
  await page.getByTestId("mn-add-key-submit").click();
  await page.getByTestId("mn-add-key-done").click();
  await expect(page.getByTestId("mn-withdraw-missing")).toBeVisible();
  await expect(page.getByTestId("mn-withdraw-next")).toHaveCount(0);
  expect(await page.evaluate(() => window.__dwCachedText!())).not.toContain(KEY_OTHER);
});

async function pending(page: Page, state: "refused" | "couldnt_confirm" | "sent") {
  await page.evaluate(({ hash, state }) => {
    const nodes = window.__dwFixture!.world.masternodes;
    nodes.attached[hash] = [{ role: "payout", keyId: nodes.expected[hash].payout!, check: "unchecked" }];
    nodes.withdrawals.push({ id: "fa".repeat(16), proTxHash: hash, credits: "15000000000", expectedDuffs: 14999000,
      key: "payout", destination: nodes.rewardAddress, paidTo: null, state, stateReason: null, documentStatus: null, lateProofLink: null });
  }, { hash: CLUB, state });
  await page.getByTestId("mn-withdraw-open").click();
  await expect(page.getByTestId(`mn-withdraw-${state}`).first()).toBeVisible();
}

test("a recheck completing after lock cannot restore the withdrawal cache", async ({ page }) => {
  await open(page, "light");
  await pending(page, "sent");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("mn_recheck_withdrawal"));
  await page.getByRole("button", { name: "Check again" }).click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("mn_recheck_withdrawal"))).toBe(true);
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await expect(page.getByTestId("lock-field")).toBeVisible();
  const reads = () => page.evaluate(() => window.__dwFixture!.calls.filter((name) => name === "mn_withdrawals" || name === "mn_withdrawal_quote").length);
  const before = await reads();
  await release.evaluate((resume) => resume());
  await page.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
  expect(await reads()).toBe(before);
  expect(await page.evaluate(() => window.__dwCachedText!())).not.toContain("fa".repeat(16));
});

test("going offline during recheck never traps the sheet behind a paused refetch", async ({ page }) => {
  await open(page, "light");
  await pending(page, "sent");
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("mn_recheck_withdrawal"));
  await page.getByRole("button", { name: "Check again" }).click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("mn_recheck_withdrawal"))).toBe(true);
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await release.evaluate((resume) => resume());
  await expect(page.getByRole("button", { name: "Check again" })).toBeEnabled();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("mn-withdraw")).toHaveCount(0);
});

test("offline consent cannot submit a stale quote and still revokes the grant", async ({ page }) => {
  await open(page, "light");
  await pending(page, "refused");
  await page.getByRole("button", { name: "Try again" }).click();
  await page.getByTestId("mn-withdraw-max").click();
  await page.getByTestId("mn-withdraw-next").click();
  await page.getByTestId("mn-withdraw-passphrase").fill(FIXTURE_PASSPHRASE);
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await page.getByTestId("mn-withdraw-send").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("revoke_grant"))).toBe(true);
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("mn_withdraw_credits");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("mn-withdraw")).toHaveCount(0);
});

test("going offline while the consent recheck is held never submits a withdrawal", async ({ page }) => {
  await open(page, "light");
  await pending(page, "refused");
  await page.getByRole("button", { name: "Try again" }).click();
  await page.getByTestId("mn-withdraw-max").click();
  await page.getByTestId("mn-withdraw-next").click();
  await page.getByTestId("mn-withdraw-passphrase").fill(FIXTURE_PASSPHRASE);
  const release = await page.evaluateHandle(() => window.__dwFixture!.hold("mn_withdrawal_quote"));
  await page.getByTestId("mn-withdraw-send").click();
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.includes("mn_withdrawal_quote"))).toBe(true);
  await page.evaluate(() => window.dispatchEvent(new Event("offline")));
  await release.evaluate((resume) => resume());
  await expect(page.getByTestId("mn-withdraw")).toContainText("Review them again");
  expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("mn_withdraw_credits");
});

for (const theme of FUNCTIONAL_THEMES) {
  test(`a held registration can verify an imported payout key ${theme}`, async ({ page }) => {
    await open(page, theme, "mn-track-voting");
    await page.evaluate((hash) => window.__dwFixture!.world.masternodes.registrations.push(hash), CLUB);
    await page.getByTestId("mn-more").click();
    await page.getByTestId("mn-more-add-keys").click();
    await page.getByTestId("mn-add-payout").click();
    await page.getByTestId("mn-add-key-input").fill(KEY_PAYOUT);
    await page.getByTestId("mn-add-key-submit").click();
    await expect(page.getByTestId("mn-add-key-result")).toContainText("Matches this masternode's payout address");
    await shot(page, "matched-payout", theme);
  });

  test(`a session without Platform needs a restart, not a retry ${theme}`, async ({ page }) => {
    await open(page, theme);
    await page.evaluate(() => {
      const fixture = window.__dwFixture!;
      const world = fixture.world;
      world.noPlatform = true;
      world.restoreStatus = { waiting: ["platformPass"], historyWallets: [], clearFailed: false, platformOnly: true, platformOff: true };
      fixture.emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: world.wallets[0].summary.walletId, loaded: true });
    });
    await expect.poll(() => page.evaluate(() => window.__dwCachedText!())).toContain('"platformOff":true');
    await page.getByTestId("mn-withdraw-open").click();
    await expect(page.getByTestId("mn-withdraw")).toContainText("Platform is off until you next start");
    await expect(page.getByRole("button", { name: "Try again" })).toHaveCount(0);
    await shot(page, "platform-off", theme);
  });

  test(`a reopened pending payment remains visible after background confirmation ${theme}`, async ({ page }) => {
    await open(page, theme, "mn-track", true);
    await pending(page, "sent");
    await page.evaluate(() => {
      Object.assign(window.__dwFixture!.world.masternodes.withdrawals[0], { state: "done", documentStatus: "queued" });
    });
    await page.clock.fastForward(61_000);
    await expect.poll(() => page.evaluate(() => window.__dwCachedText!())).toContain('"open":null');
    await expect(page.getByTestId("mn-withdraw-done").first()).toBeVisible();
    await expect(page.getByTestId("mn-withdraw-max")).toHaveCount(0);
    await shot(page, "background-confirmed", theme);
    await page.evaluate(() => { window.__dwFixture!.world.masternodes.platformDown = true; });
    await page.getByRole("button", { name: "Check again" }).click();
    await expect(page.getByRole("alert")).toContainText("last known status");
    await expect(page.getByTestId("mn-withdraw-done").first()).toContainText("Queued");
    await shot(page, "unverified-payment", theme);
  });

  test(`a failed history refresh keeps the refused attempt pinned ${theme}`, async ({ page }) => {
    await open(page, theme);
    await pending(page, "refused");
    await page.evaluate(() => window.__dwFixture!.fail("mn_withdrawals", "rpc"));
    await page.getByRole("button", { name: "Try again" }).click();
    await expect(page.getByTestId("mn-withdraw").getByRole("alert")).toBeVisible();
    await page.evaluate(() => {
      const fixture = window.__dwFixture!;
      fixture.world.masternodes.withdrawals[0].state = "done";
      fixture.fail("mn_withdrawals", null);
    });
    await page.getByRole("button", { name: "Try again" }).click();
    await expect(page.getByTestId("mn-withdraw-done").first()).toBeVisible();
    await expect(page.getByTestId("mn-withdraw-next")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("mn_withdraw_credits");
  });

  test(`history identifies the earlier winning attempt and refreshes its payout ${theme}`, async ({ page }) => {
    await open(page, theme);
    await page.evaluate((hash) => {
      const nodes = window.__dwFixture!.world.masternodes;
      const winner = { id: "ab".repeat(16), proTxHash: hash, credits: "15000000000", expectedDuffs: 14999000,
        key: "payout" as const, destination: nodes.rewardAddress, paidTo: nodes.rewardAddress, stateReason: null, lateProofLink: "ab".repeat(16) };
      nodes.withdrawals.push({ ...winner, state: "done", documentStatus: "expired" },
        { ...winner, id: "cd".repeat(16), credits: "10000000000", expectedDuffs: 9999000, state: "sibling_paid", documentStatus: null, paidTo: null });
    }, CLUB);
    await page.getByTestId("mn-withdraw-open").click();
    await page.getByText("Withdrawal history").click();
    await expect(page.getByTestId("mn-withdraw-sibling_paid")).toContainText("confirmed a different attempt: 0.14999");
    await expect(page.getByTestId("mn-withdraw-done")).toContainText("confirmed this withdrawal");
    await expect(page.getByTestId("mn-withdraw-done")).toContainText("waiting for Platform to sign again");
    await shot(page, "history", theme);
    await page.getByRole("button", { name: "Check again" }).click();
    await expect(page.getByTestId("mn-withdraw-done")).toContainText("Payment complete");
    await expect(page.getByTestId("mn-withdraw-missing")).toBeVisible();
  });

  test(`retry never turns into another payment when a late proof arrives ${theme}`, async ({ page }) => {
    await open(page, theme);
    await pending(page, "refused");
    await shot(page, "refused", theme);
    await page.getByRole("button", { name: "Try again" }).click();
    await page.getByTestId("mn-withdraw-max").click();
    await page.getByTestId("mn-withdraw-next").click();
    await page.getByTestId("mn-withdraw-passphrase").fill(FIXTURE_PASSPHRASE);
    await page.evaluate(() => { window.__dwFixture!.world.masternodes.withdrawals[0].state = "done"; });
    await page.getByTestId("mn-withdraw-send").click();
    await expect(page.getByTestId("mn-withdraw-done").first()).toBeVisible();
    await expect(page.getByTestId("mn-withdraw-next")).toHaveCount(0);
    await expect(page.getByTestId("mn-withdraw-send")).toHaveCount(0);
    expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("mn_withdraw_credits");
  });

  test(`unconfirmed payments require a second decision before releasing the guard ${theme}`, async ({ page }) => {
    await open(page, theme);
    await pending(page, "couldnt_confirm");
    await shot(page, "uncertain", theme);
    await page.getByRole("button", { name: "It didn’t arrive" }).click();
    await shot(page, "release", theme);
    expect(await page.evaluate(() => window.__dwFixture!.calls)).not.toContain("mn_mark_withdrawal");
    await page.getByRole("button", { name: "Mark as not received" }).click();
    await expect(page.getByTestId("mn-withdraw-marked_not_received").first()).toBeVisible();
    await shot(page, "marked", theme);
  });
}
