import { expect, test, type Page } from "@playwright/test";
import { authorize, fixtureUrl } from "./helpers";
import { toAdvanced } from "./identities";
import { IDENTITY } from "../src/fixture/dashpay";
import { CONNECT_LINKS } from "../src/fixture/connect";
import { SIGN_LINKS } from "../src/fixture/sign";
import { boxWithAndWithoutRule, connectLong, cutButton, fits, LONG_HOST, LONG_NAME, LONG_WALLET, longSelf, MAIN_HOSTS, MAIN_WALLETS, MARKET_LONG, nameWallet, ringShown, signLong } from "./sheetFits";

// In a window: a 63-character username, a 64-character wallet name and a long host stay inside every sheet that names
// them, outside the pay sheets (pay-sheet-long-names.spec.ts); a button that names a host or a wallet cuts it at its end,
// the whole name drawn above it.

async function open(page: Page, width: number, height: number, lang: string, scenario = "dashpay-registered") {
  await page.setViewportSize({ width, height });
  await page.goto(fixtureUrl(scenario, "light", lang === "en" ? "" : `&lang=${lang}`));
  await page.getByTestId("toolbar").waitFor();
}

async function marketName(page: Page, label: string) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "marketplace" }));
  await page.getByTestId("marketplace-view-all").click();
  await page.getByTestId(`marketplace-name-${label}`).click();
}

/** The marketplace with @alice holding the 63-character name, listed: Delist and Transfer offer it. */
async function ownLongName(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "marketplace" }));
  await page.getByTestId("marketplace-view-all").click();
  await page.evaluate(([label, owner]) => {
    const f = window.__dwFixture!;
    f.world.marketplace!.names.find((n) => n.label === label)!.ownerId = owner;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "names" } });
  }, [MARKET_LONG, IDENTITY.alice] as const);
  await page.getByTestId(`marketplace-name-${MARKET_LONG}`).click();
  await page.getByTestId("marketplace-delist").waitFor();
}

for (const lang of ["en", "ar"])
for (const [width, height] of [[920, 600], [1280, 820]] as const) {
  const at = `in a ${width} × ${height} window${lang === "ar" ? ", in Arabic" : ""}`;

  test(`App Connect from an app owned by a 63-character username, returning to a long host, ${at}: the review, the end and a failed return keep both inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await connectLong(page);
    await fits(page, "review", [LONG_NAME, LONG_HOST]);
    await expect(page.getByTestId("connect-approve")).toBeEnabled({ timeout: 20_000 });
    await authorize(page, page.getByTestId("connect-approve"));
    await page.getByTestId("connect-return").waitFor();
    await fits(page, "end", [LONG_NAME, LONG_HOST]);
    await cutButton(page, "connect-return", LONG_HOST, "connect-returns-to");
    await page.evaluate(() => window.__dwFixture!.fail("app_connect_return", "rpc"));
    await page.getByTestId("connect-return").click();
    await page.getByTestId("connect-return-failed").waitFor();
    await fits(page, "return failed", [LONG_HOST]);
    await cutButton(page, "connect-return", LONG_HOST, "connect-returns-to");
  });

  test(`App Connect through WalletConnect from a long host ${at}: its origin line keeps the host inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await connectLong(page, true);
    await expect(page.getByTestId("connect-walletconnect-origin")).toContainText(LONG_HOST);
    await fits(page, "review", [LONG_NAME, LONG_HOST]);
  });

  test(`App Sign from an app owned by a 63-character username, returning to a long host, ${at}: the review, the end and a failed return keep both inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await signLong(page, "ok");
    await fits(page, "review", [LONG_NAME, LONG_HOST]);
    await authorize(page, page.getByTestId("sign-approve"));
    await page.getByTestId("sign-done").waitFor();
    await fits(page, "end", [LONG_NAME, LONG_HOST]);
    await cutButton(page, "sign-return", LONG_HOST, "sign-returns-to");
    await page.evaluate(() => window.__dwFixture!.fail("app_sign_return", "rpc"));
    await page.getByTestId("sign-return").click();
    await page.getByTestId("sign-return-failed").waitFor();
    await fits(page, "return failed", [LONG_HOST]);
    await cutButton(page, "sign-return", LONG_HOST, "sign-returns-to");
  });

  test(`App Sign for another wallet with a 64-character name ${at}: the sentence names it whole, and Switch cuts it at its end`, async ({ page }) => {
    await open(page, width, height, lang, "two-wallets");
    await nameWallet(page, 1, LONG_WALLET);
    await signLong(page, "wrongWallet");
    await page.getByTestId("sign-switch-wallet").waitFor();
    await fits(page, "wrong wallet", [LONG_WALLET, LONG_HOST]);
    await cutButton(page, "sign-switch-wallet", LONG_WALLET, "sign-wrong-wallet");
  });

  test(`Tab onto Return or Switch when it names a long host or wallet ${at}: its focus ring shows, as Close's does`, async ({ page }) => {
    await open(page, width, height, lang);
    await signLong(page, "ok");
    await authorize(page, page.getByTestId("sign-approve"));
    await page.getByTestId("sign-done").waitFor();
    await ringShown(page, "sign-return");
    await ringShown(page, "sign-close");
    await open(page, width, height, lang);
    await connectLong(page);
    await expect(page.getByTestId("connect-approve")).toBeEnabled({ timeout: 20_000 });
    await authorize(page, page.getByTestId("connect-approve"));
    await page.getByTestId("connect-return").waitFor();
    await ringShown(page, "connect-return");
    await ringShown(page, "connect-close");
    await open(page, width, height, lang, "two-wallets");
    await nameWallet(page, 1, LONG_WALLET);
    await signLong(page, "wrongWallet");
    await page.getByTestId("sign-switch-wallet").waitFor();
    await ringShown(page, "sign-switch-wallet");
    await ringShown(page, "sign-deny");
  });

  test(`with a short or a 30-odd-character host or wallet name ${at}: Return and Switch keep main's box`, async ({ page }) => {
    for (const host of MAIN_HOSTS) {
      await open(page, width, height, lang);
      await page.evaluate(([l, h]) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId: l, returnsTo: h }]), [SIGN_LINKS.ok, host] as const);
      await page.locator("[data-testid=sign-body]:not([data-phase=loading])").waitFor();
      await authorize(page, page.getByTestId("sign-approve"));
      await page.getByTestId("sign-return").waitFor();
      const sign = await boxWithAndWithoutRule(page, "sign-return");
      expect(sign.on, host).toBe(sign.off);
      await open(page, width, height, lang);
      await page.evaluate(([l, h]) => window.__dwFixture!.deliverLinks([{ kind: "appConnect", linkId: l, returnsTo: h }]), [CONNECT_LINKS.ok, host] as const);
      await page.locator("[data-testid=connect-body]:not([data-phase=loading])").waitFor();
      await expect(page.getByTestId("connect-approve")).toBeEnabled({ timeout: 20_000 });
      await authorize(page, page.getByTestId("connect-approve"));
      await page.getByTestId("connect-return").waitFor();
      const connect = await boxWithAndWithoutRule(page, "connect-return");
      expect(connect.on, host).toBe(connect.off);
    }
    for (const wallet of MAIN_WALLETS) {
      await open(page, width, height, lang, "two-wallets");
      await nameWallet(page, 1, wallet);
      await page.evaluate((l) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId: l, returnsTo: "gov.dashhq.example" }]), SIGN_LINKS.wrongWallet);
      await expect(page.getByTestId("sign-switch-wallet")).toContainText(wallet);
      const sw = await boxWithAndWithoutRule(page, "sign-switch-wallet");
      expect(sw.on, wallet).toBe(sw.off);
    }
  });


  test(`Disconnect for an app that returns to a long host ${at}: the host stays inside`, async ({ page }) => {
    await open(page, width, height, lang, "dashpay-connected-apps");
    await page.evaluate((host) => void (window.__dwFixture!.world.connectedApps![0].returnsTo = host), LONG_HOST);
    await toAdvanced(page);
    await page.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").click();
    await page.getByTestId("disconnect-sheet").waitFor();
    await fits(page, "disconnect", [LONG_HOST]);
  });

  test(`buying a 63-character name in the marketplace ${at}: its sentence keeps the name inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await marketName(page, MARKET_LONG);
    await page.getByTestId("marketplace-buy").click();
    await page.getByTestId("marketplace-buy-sheet").waitFor();
    await fits(page, "buy", [MARKET_LONG]);
  });

  test(`delisting and giving away an own 63-character name ${at}: each sentence keeps the names inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await ownLongName(page);
    await page.getByTestId("marketplace-delist").click();
    await page.getByTestId("marketplace-delist-sheet").waitFor();
    await fits(page, "delist", [MARKET_LONG]);
    await page.getByTestId("marketplace-delist-sheet").locator(".sheet-close").click();
    await page.getByTestId("marketplace-transfer").click();
    await page.getByTestId("marketplace-transfer-recipient").fill(`@${LONG_NAME}`);
    await page.evaluate(([id, n]) => {
      const w = window.__dwFixture!.world;
      w.dashpay!.directory.push({ identity: id, username: n, displayName: null, avatarUrl: null, relation: "stranger", unverified: false });
      w.marketplace!.names.push({ ...w.marketplace!.names[0], label: n, normalizedLabel: n, ownerId: id, price: null });
    }, [IDENTITY.marta, LONG_NAME] as const);
    await page.getByTestId("marketplace-transfer-next").click();
    await page.locator("[data-testid=marketplace-transfer-sheet] p.sheet-text.verbatim").waitFor();
    await fits(page, "transfer", [MARKET_LONG, `@${LONG_NAME}`]);
  });

  test(`giving a name to someone found by their identity ${at}: the sentence is as on main, two lines inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await marketName(page, "alice-art");
    await page.getByTestId("marketplace-transfer").click();
    await page.getByTestId("marketplace-transfer-recipient").fill(IDENTITY.marta);
    await page.getByTestId("marketplace-transfer-next").click();
    const line = page.locator("[data-testid=marketplace-transfer-sheet] p.sheet-text.verbatim");
    await line.waitFor();
    await fits(page, "transfer to an identity", [IDENTITY.marta]);
    expect(await line.evaluate((e) => { const r = document.createRange(); r.selectNodeContents(e); return new Set([...r.getClientRects()].map((x) => Math.round(x.top))).size; })).toBe(2);
  });

  test(`a contact link to a 63-character username, still being checked, ${at}: the card keeps the name inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await page.evaluate(() => window.__dwFixture!.hold("dashpay_verify_scanned"));
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await page.getByTestId("page-contacts").waitFor();
    await page.evaluate(([id, n]) => window.__dwFixture!.deliverLinks([{ kind: "addContact", identity: id, username: n }]), [IDENTITY.mallory, LONG_NAME] as const);
    await page.getByTestId("add-contact-checking").waitFor();
    await fits(page, "checking", [LONG_NAME], '[data-testid="add-contact-link"]');
  });

  test(`a contact found by a link, shown by a display name over a 63-character username, ${at}: the card keeps both inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await page.evaluate(([id, n]) => { window.__dwFixture!.world.dashpay!.directory.find((u) => u.identity === id)!.username = n; }, [IDENTITY.mallory, LONG_NAME] as const);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await page.getByTestId("page-contacts").waitFor();
    await page.evaluate(([id, n]) => window.__dwFixture!.deliverLinks([{ kind: "addContact", identity: id, username: n }]), [IDENTITY.mallory, LONG_NAME] as const);
    await expect(page.getByTestId("add-contact-username")).toContainText(LONG_NAME);
    await fits(page, "candidate", [LONG_NAME], ".add-contact-candidate");
  });

  test(`removing a wallet with a 64-character name ${at}: the funded, the empty and the awaiting sheet keep it inside`, async ({ page }) => {
    await open(page, width, height, lang, "two-wallets");
    await nameWallet(page, 0, LONG_WALLET);
    await nameWallet(page, 1, LONG_WALLET);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "settings" }));
    await page.getByTestId("settings-tabs-wallets").click();
    const ids = await page.evaluate(() => window.__dwFixture!.world.wallets.map((w) => `settings-wallet-${w.summary.walletId.slice(0, 8)}`));
    await page.getByTestId(`${ids[0]}-remove`).click();
    await page.getByTestId("settings-remove-funded").waitFor();
    await fits(page, "funded", [LONG_WALLET]);
    await page.getByTestId("settings-remove-sheet").locator(".sheet-close").click();
    await page.getByTestId("settings-remove-sheet").waitFor({ state: "detached" });
    await page.getByTestId(`${ids[1]}-remove`).click();
    await page.getByTestId("settings-remove-passphrase-field").waitFor();
    await expect(page.getByTestId("settings-remove-sheet").locator(".sheet-warning")).toContainText(LONG_WALLET);
    await fits(page, "empty", [LONG_WALLET]);
    await page.evaluate(() => { const w = window.__dwFixture!.world.wallets[1].summary; w.balances = { ...w.balances!, heldUnfinished: 50_000_000, heldAwaiting: true }; });
    await page.getByTestId("settings-remove-passphrase-field").fill("demo");
    await page.getByTestId("settings-remove-passphrase-submit").click();
    await page.getByTestId("settings-remove-awaiting").waitFor();
    await fits(page, "awaiting", [LONG_WALLET]);
  });

  test(`a payment from Shielded to another wallet with a 64-character name ${at}: the confirm and its progress keep it inside`, async ({ page }) => {
    await open(page, width, height, lang, "dashpay-dpns-two-wallets");
    await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.shield = "proofWaiting"));
    await nameWallet(page, 1, LONG_WALLET);
    await page.getByTestId("sidebar-pay").click();
    await page.getByTestId("pay-wallets").click();
    await page.getByTestId("pay-wallet-row").click();
    await page.getByTestId("pay-from-shielded").click();
    await page.getByTestId("pay-amount").fill("0.2");
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).click();
    await page.getByTestId("pay-route-go").waitFor();
    await fits(page, "confirm", [LONG_WALLET]);
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-progress-text")).toContainText(LONG_WALLET);
    await fits(page, "progress", [LONG_WALLET]);
  });

  test(`a top-up from Shielded for a 63-character username ${at}: its confirm keeps the name inside`, async ({ page }) => {
    await open(page, width, height, lang);
    await longSelf(page);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "profile" }));
    await page.getByTestId("profile-top-up").click();
    await page.getByTestId("topup-source-shielded").click();
    await page.locator("[data-testid^=topup-preset-]").first().click();
    await page.getByTestId("topup-next").click();
    await expect(page.getByTestId("topup-shielded-message")).toContainText(LONG_NAME, { timeout: 20_000 });
    await fits(page, "confirm", [LONG_NAME]);
  });
}
