import { expect, type Page } from "@playwright/test";
import { test } from "./base";
import { authorize } from "../helpers";
import { fromMore, openPhone } from "./phone";
import { IDENTITY } from "../../src/fixture/dashpay";
import { CONNECT_LINKS } from "../../src/fixture/connect";
import { SIGN_LINKS } from "../../src/fixture/sign";
import { boxWithAndWithoutRule, connectLong, cutButton, fits, LONG_HOST, LONG_NAME, LONG_WALLET, longSelf, MAIN_HOSTS, MAIN_WALLETS, MARKET_LONG, nameWallet, ringShown, signLong, withoutClip } from "../sheetFits";

// On a phone: a 63-character username, a 64-character wallet name and a long host stay inside every sheet that names
// them, outside the pay sheets (pay-sheet-long-names.spec.ts); a button that names a host or a wallet cuts it at its end,
// the whole name drawn above it.

const os = (project: string) => (project.startsWith("android") ? "android" : "ios");

async function open(page: Page, project: string, width: number, height: number, scale: string, lang: string, scenario = "dashpay-registered") {
  await page.setViewportSize({ width, height });
  await openPhone(page, scenario, "light", `${scale === "1" ? "" : `&textScale=${scale}`}${lang === "en" ? "" : `&lang=${lang}`}`, os(project));
}

const key = (k: string) => `amount-key-${k === "." ? "point" : k}`;
async function keypad(page: Page, v: string) {
  for (const k of v) await page.getByTestId(key(k)).tap();
}

async function marketName(page: Page, label: string) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "marketplace" }));
  await page.getByTestId("marketplace-view-all").tap();
  await page.getByTestId(`marketplace-name-${label}`).tap();
}

async function ownLongName(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "marketplace" }));
  await page.getByTestId("marketplace-view-all").tap();
  await page.evaluate(([label, owner]) => {
    const f = window.__dwFixture!;
    f.world.marketplace!.names.find((n) => n.label === label)!.ownerId = owner;
    f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "names" } });
  }, [MARKET_LONG, IDENTITY.alice] as const);
  await page.getByTestId(`marketplace-name-${MARKET_LONG}`).tap();
  await page.getByTestId("marketplace-delist").waitFor();
}

for (const lang of ["en", "ar"])
for (const [width, height, scale] of [[360, 640, "1.3"], [390, 844, "1"]] as const) {
  const at = `at ${width} × ${height}, text ${scale}${lang === "ar" ? ", in Arabic" : ""}`;

  test(`App Connect from an app owned by a 63-character username, returning to a long host, ${at}: the review, the end and a failed return keep both inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await connectLong(page);
    await fits(page, "review", [LONG_NAME, LONG_HOST]);
    await expect(page.getByTestId("connect-approve")).toBeEnabled({ timeout: 20_000 });
    await authorize(page, page.getByTestId("connect-approve"));
    await page.getByTestId("connect-return").waitFor();
    await fits(page, "end", [LONG_NAME, LONG_HOST]);
    await cutButton(page, "connect-return", LONG_HOST, "connect-returns-to");
    await page.evaluate(() => window.__dwFixture!.fail("app_connect_return", "rpc"));
    await page.getByTestId("connect-return").tap();
    await page.getByTestId("connect-return-failed").waitFor();
    await fits(page, "return failed", [LONG_HOST]);
    await cutButton(page, "connect-return", LONG_HOST, "connect-returns-to");
  });

  test(`App Connect through WalletConnect from a long host ${at}: its origin line keeps the host inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await connectLong(page, true);
    await expect(page.getByTestId("connect-walletconnect-origin")).toContainText(LONG_HOST);
    await fits(page, "review", [LONG_NAME, LONG_HOST]);
  });

  test(`App Sign from an app owned by a 63-character username, returning to a long host, ${at}: the review, the end and a failed return keep both inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await signLong(page, "ok");
    await fits(page, "review", [LONG_NAME, LONG_HOST]);
    await authorize(page, page.getByTestId("sign-approve"));
    await page.getByTestId("sign-done").waitFor();
    await fits(page, "end", [LONG_NAME, LONG_HOST]);
    await cutButton(page, "sign-return", LONG_HOST, "sign-returns-to");
    await page.evaluate(() => window.__dwFixture!.fail("app_sign_return", "rpc"));
    await page.getByTestId("sign-return").tap();
    await page.getByTestId("sign-return-failed").waitFor();
    await fits(page, "return failed", [LONG_HOST]);
    await cutButton(page, "sign-return", LONG_HOST, "sign-returns-to");
  });

  test(`App Sign for another wallet with a 64-character name ${at}: the sentence names it whole, and Switch cuts it at its end`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang, "two-wallets");
    await nameWallet(page, 1, LONG_WALLET);
    await signLong(page, "wrongWallet");
    await page.getByTestId("sign-switch-wallet").waitFor();
    await fits(page, "wrong wallet", [LONG_WALLET, LONG_HOST]);
    await cutButton(page, "sign-switch-wallet", LONG_WALLET, "sign-wrong-wallet");
  });

  for (const host of MAIN_HOSTS)
  test(`with the ${host.length}-character host ${host} ${at}: Return keeps main's box`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await page.evaluate(([l, h]) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId: l, returnsTo: h }]), [SIGN_LINKS.ok, host] as const);
    await page.locator("[data-testid=sign-body]:not([data-phase=loading])").waitFor();
    await authorize(page, page.getByTestId("sign-approve"));
    await page.getByTestId("sign-return").waitFor();
    const sign = await boxWithAndWithoutRule(page, "sign-return");
    expect(sign.on, host).toBe(sign.off);
    await open(page, info.project.name, width, height, scale, lang);
    await page.evaluate(([l, h]) => window.__dwFixture!.deliverLinks([{ kind: "appConnect", linkId: l, returnsTo: h }]), [CONNECT_LINKS.ok, host] as const);
    await page.locator("[data-testid=connect-body]:not([data-phase=loading])").waitFor();
    await expect(page.getByTestId("connect-approve")).toBeEnabled({ timeout: 20_000 });
    await authorize(page, page.getByTestId("connect-approve"));
    await page.getByTestId("connect-return").waitFor();
    const connect = await boxWithAndWithoutRule(page, "connect-return");
    expect(connect.on, host).toBe(connect.off);
  });

  test(`with a short or a 30-odd-character wallet name ${at}: Switch keeps main's box`, async ({ page }, info) => {
    for (const wallet of MAIN_WALLETS) {
      await open(page, info.project.name, width, height, scale, lang, "two-wallets");
      await nameWallet(page, 1, wallet);
      await page.evaluate((l) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId: l, returnsTo: "gov.dashhq.example" }]), SIGN_LINKS.wrongWallet);
      await expect(page.getByTestId("sign-switch-wallet")).toContainText(wallet);
      const sw = await boxWithAndWithoutRule(page, "sign-switch-wallet");
      expect(sw.on, wallet).toBe(sw.off);
    }
  });


  test(`on an engine without overflow: clip (iOS 15) ${at}: a long host still ends in the button with its focus ring`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await signLong(page, "ok");
    await authorize(page, page.getByTestId("sign-approve"));
    await page.getByTestId("sign-done").waitFor();
    await withoutClip(page);
    await fits(page, "end", [LONG_HOST]);
    await cutButton(page, "sign-return", LONG_HOST, "sign-returns-to");
    await ringShown(page, "sign-return");
  });

  test(`on an engine without overflow: clip (iOS 15) ${at}: a long wallet name still ends in the button with its focus ring`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang, "two-wallets");
    await nameWallet(page, 1, LONG_WALLET);
    await signLong(page, "wrongWallet");
    await page.getByTestId("sign-switch-wallet").waitFor();
    await withoutClip(page);
    await fits(page, "wrong wallet", [LONG_WALLET]);
    await cutButton(page, "sign-switch-wallet", LONG_WALLET, "sign-wrong-wallet");
    await ringShown(page, "sign-switch-wallet");
  });

  for (const host of MAIN_HOSTS)
  test(`on an engine without overflow: clip (iOS 15) ${at}: the ${host.length}-character host ${host} keeps main's box`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await page.evaluate(([l, h]) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId: l, returnsTo: h }]), [SIGN_LINKS.ok, host] as const);
    await page.locator("[data-testid=sign-body]:not([data-phase=loading])").waitFor();
    await authorize(page, page.getByTestId("sign-approve"));
    await page.getByTestId("sign-return").waitFor();
    await withoutClip(page);
    const sign = await boxWithAndWithoutRule(page, "sign-return");
    expect(sign.on, host).toBe(sign.off);
  });

  test(`Disconnect for an app that returns to a long host ${at}: the host stays inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang, "dashpay-connected-apps");
    await page.evaluate((host) => void (window.__dwFixture!.world.connectedApps![0].returnsTo = host), LONG_HOST);
    await fromMore(page, "settings-advanced");
    await page.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").tap();
    await page.getByTestId("disconnect-sheet").waitFor();
    await fits(page, "disconnect", [LONG_HOST]);
  });

  test(`buying a 63-character name in the marketplace ${at}: its sentence keeps the name inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await marketName(page, MARKET_LONG);
    await page.getByTestId("marketplace-buy").tap();
    await page.getByTestId("marketplace-buy-sheet").waitFor();
    await fits(page, "buy", [MARKET_LONG]);
  });

  test(`delisting and giving away an own 63-character name ${at}: each sentence keeps the names inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await ownLongName(page);
    await page.getByTestId("marketplace-delist").tap();
    await page.getByTestId("marketplace-delist-sheet").waitFor();
    await fits(page, "delist", [MARKET_LONG]);
    await page.getByTestId("marketplace-delist-sheet").locator(".sheet-close").tap();
    await page.getByTestId("marketplace-delist-sheet").waitFor({ state: "detached" });
    await page.getByTestId("marketplace-transfer").tap();
    await page.getByTestId("marketplace-transfer-recipient").fill(`@${LONG_NAME}`);
    await page.evaluate(([id, n]) => {
      const w = window.__dwFixture!.world;
      w.dashpay!.directory.push({ identity: id, username: n, displayName: null, avatarUrl: null, relation: "stranger", unverified: false });
      w.marketplace!.names.push({ ...w.marketplace!.names[0], label: n, normalizedLabel: n, ownerId: id, price: null });
    }, [IDENTITY.marta, LONG_NAME] as const);
    await page.getByTestId("marketplace-transfer-next").tap();
    await page.locator("[data-testid=marketplace-transfer-sheet] p.sheet-text.verbatim").waitFor();
    await fits(page, "transfer", [MARKET_LONG, `@${LONG_NAME}`]);
  });

  test(`giving a name to someone found by their identity ${at}: the identity wraps inside the sentence`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await marketName(page, "alice-art");
    await page.getByTestId("marketplace-transfer").tap();
    await page.getByTestId("marketplace-transfer-recipient").fill(IDENTITY.marta);
    await page.getByTestId("marketplace-transfer-next").tap();
    await page.locator("[data-testid=marketplace-transfer-sheet] p.sheet-text.verbatim").waitFor();
    await fits(page, "transfer to an identity", [IDENTITY.marta]);
  });

  test(`a contact link to a 63-character username, still being checked, ${at}: the card keeps the name inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await page.evaluate(() => window.__dwFixture!.hold("dashpay_verify_scanned"));
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await page.getByTestId("page-contacts").waitFor();
    await page.evaluate(([id, n]) => window.__dwFixture!.deliverLinks([{ kind: "addContact", identity: id, username: n }]), [IDENTITY.mallory, LONG_NAME] as const);
    await page.getByTestId("add-contact-checking").waitFor();
    await fits(page, "checking", [LONG_NAME], '[data-testid="add-contact-link"]');
  });

  test(`a contact found by a link, shown by a display name over a 63-character username, ${at}: its sheet keeps both inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await page.evaluate(([id, n]) => { window.__dwFixture!.world.dashpay!.directory.find((u) => u.identity === id)!.username = n; }, [IDENTITY.mallory, LONG_NAME] as const);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
    await page.getByTestId("page-contacts").waitFor();
    await page.evaluate(([id, n]) => window.__dwFixture!.deliverLinks([{ kind: "addContact", identity: id, username: n }]), [IDENTITY.mallory, LONG_NAME] as const);
    await page.getByTestId("add-contact-candidate-sheet").waitFor();
    await expect(page.getByTestId("add-contact-username")).toContainText(LONG_NAME);
    await fits(page, "candidate", [LONG_NAME]);
  });

  test(`removing a wallet with a 64-character name ${at}: the funded, the empty and the awaiting sheet keep it inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang, "two-wallets");
    await nameWallet(page, 0, LONG_WALLET);
    await nameWallet(page, 1, LONG_WALLET);
    await fromMore(page, "settings-wallets");
    const ids = await page.evaluate(() => window.__dwFixture!.world.wallets.map((w) => `settings-wallet-${w.summary.walletId.slice(0, 8)}`));
    await page.getByTestId(`${ids[0]}-remove`).tap();
    await page.getByTestId("settings-remove-funded").waitFor();
    await fits(page, "funded", [LONG_WALLET]);
    await page.getByTestId("settings-remove-sheet").locator(".sheet-close").tap();
    await page.getByTestId("settings-remove-sheet").waitFor({ state: "detached" });
    await page.getByTestId(`${ids[1]}-remove`).tap();
    await page.locator("[data-testid=settings-remove-sheet] .pin-key").first().waitFor();
    await expect(page.getByTestId("settings-remove-sheet").locator(".sheet-warning")).toContainText(LONG_WALLET);
    await fits(page, "empty", [LONG_WALLET]);
    await page.evaluate(() => { const w = window.__dwFixture!.world.wallets[1].summary; w.balances = { ...w.balances!, heldUnfinished: 50_000_000, heldAwaiting: true }; });
    for (const d of "123456") await page.locator("[data-testid=settings-remove-sheet] .pin-key").filter({ hasText: d }).first().tap();
    await page.getByTestId("settings-remove-awaiting").waitFor();
    await fits(page, "awaiting", [LONG_WALLET]);
  });

  test(`a payment from Shielded to another wallet with a 64-character name ${at}: the confirm and its progress keep it inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang, "dashpay-dpns-two-wallets");
    await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.shield = "proofWaiting"));
    await nameWallet(page, 1, LONG_WALLET);
    await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "pay" }));
    await page.getByTestId("pay-address").click();
    await page.locator("[data-testid=pay-wallet-row]").first().click();
    await page.getByTestId("pay-from-fold").tap();
    await page.getByTestId("pay-from-shielded").tap();
    const list = page.getByTestId("pay-from-fold-sheet");
    if (!(await list.waitFor({ state: "detached", timeout: 2_000 }).then(() => true, () => false))) await list.locator(".sheet-close").tap();
    await page.getByTestId("pay-amount").tap().catch(() => undefined);
    await keypad(page, "0.2");
    await page.getByTestId("pay-continue").and(page.locator(":enabled")).tap();
    await page.getByTestId("pay-route-go").waitFor();
    await fits(page, "confirm", [LONG_WALLET]);
    await authorize(page, page.getByTestId("pay-route-go"));
    await expect(page.getByTestId("pay-route-progress-text")).toContainText(LONG_WALLET);
    await fits(page, "progress", [LONG_WALLET]);
  });

  test(`a top-up from Shielded for a 63-character username ${at}: its confirm keeps the name inside`, async ({ page }, info) => {
    await open(page, info.project.name, width, height, scale, lang);
    await longSelf(page);
    await fromMore(page, "profile");
    await page.getByTestId("profile-balance-row").tap();
    await page.getByTestId("profile-top-up").tap();
    await page.getByTestId("topup-source-shielded").tap();
    const preset = page.locator("[data-testid^=topup-preset-]").first();
    if (await preset.waitFor({ timeout: 3_000 }).then(() => true, () => false)) await preset.tap();
    else await keypad(page, "0.05");
    await page.getByTestId("topup-next").tap();
    await expect(page.getByTestId("topup-shielded-message")).toContainText(LONG_NAME, { timeout: 20_000 });
    await fits(page, "confirm", [LONG_NAME]);
  });

  for (const bare of [false, true])
    test(`My QR for a 63-character username${bare ? " with no profile, so the name heads it" : " under a display name"} ${at}: its name lines stay inside`, async ({ page }, info) => {
      await open(page, info.project.name, width, height, scale, lang);
      await longSelf(page, bare);
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "navigate", route: "contacts" }));
      await page.getByTestId("page-contacts").waitFor();
      await page.getByTestId("contacts-add").tap();
      await page.getByTestId("add-contact-my-code").tap();
      await page.getByTestId("add-contact-my-code-sheet").waitFor();
      await expect(page.getByTestId("add-contact-my-code-sheet").locator(bare ? ".my-code-name" : ".my-code-username")).toContainText(LONG_NAME);
      await fits(page, "my code", [LONG_NAME]);
    });
}
