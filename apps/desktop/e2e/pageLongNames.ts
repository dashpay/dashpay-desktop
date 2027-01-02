import { expect, type Page } from "@playwright/test";
import { authorize, fixtureUrl } from "./helpers";
import { fromMore } from "./mobile/phone";
import { CONNECT_LINKS } from "../src/fixture/connect";
import { CLUB } from "../src/fixture/masternodes";
import { FIXTURE_BACKUP_DIR } from "../src/fixture/settings";
import { said } from "../src/i18n/testing";
import { ellipsisFits, LONG_NAME, LONG_WALLET, lineFits, nameWallet, sheetOverruns } from "./sheetFits";

// The pages and remaining sheets that name something, each driven to where it draws a 63-character username, a
// 64-character wallet or node name, a long host or a 25-character token name. Values the fixture cannot hold are
// put into the drawn text as the app would draw them (`drawAs`). The window and phone specs run these.

export type Where = { page: Page; phone: boolean; lang: string; extra?: string; tablet?: boolean };

/** A host of `n` characters in 63-character labels, as DNS allows at 253 and a deep link carries at 499. */
function host(n: number) {
  const parts: string[] = [];
  let length = 0;
  while (length < n) {
    const label = LONG_NAME.slice(0, Math.min(63, n - length - (parts.length ? 1 : 0)));
    parts.push(label);
    length += label.length + (parts.length > 1 ? 1 : 0);
  }
  return parts.join(".");
}
export const HOSTS = { 71: `${LONG_NAME}.example`, 253: host(253), 499: host(499) };
const TOKEN_25 = "Abcdefghjkmnpqrstuvwxyzab";

async function open(w: Where, scenario: string, more = "") {
  await w.page.goto(fixtureUrl(scenario, "light", `${w.phone || w.tablet ? (w.extra ?? "") + more : ""}${w.lang === "en" ? "" : `&lang=${w.lang}`}`));
  await w.page.locator(w.phone ? '[data-testid="compact-topbar"]' : '[data-testid="toolbar"]').waitFor();
}
const press = (w: Where, id: string) => (w.phone ? w.page.getByTestId(id).first().tap() : w.page.getByTestId(id).first().click());
const navigate = (w: Where, route: string) => w.page.evaluate((route) => window.__dwFixture!.shellCommand({ kind: "navigate", route } as never), route);

/** Puts `to` where the app draws `from` under `scope`: a value the fixture cannot hold, drawn as the app would. */
async function drawAs(page: Page, scope: string, from: string, to: string) {
  const n = await page.evaluate(([scope, from, to]) => {
    let n = 0;
    for (const root of document.querySelectorAll(scope)) {
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      for (let t = walker.nextNode(); t; t = walker.nextNode())
        if (t.nodeValue?.includes(from)) {
          t.nodeValue = t.nodeValue.split(from).join(to);
          n++;
        }
    }
    return n;
  }, [scope, from, to] as const);
  expect(n, `${from} drawn under ${scope}`).toBeGreaterThan(0);
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

async function sheetFits(page: Page, where: string) {
  expect(await sheetOverruns(page), where).toEqual([]);
}

export const CASES: Record<string, (w: Where) => Promise<void>> = {
  "Backups: a 64-character wallet name in a failed backup's sentence and in the list of backups": async (w) => {
    // A phone lists backup files for a passphrase wallet only.
    await open(w, "funded", "&unlock=passphrase");
    await w.page.evaluate((n) => {
      const f = window.__dwFixture!;
      const wallet = f.world.wallets[0].summary;
      f.world.wallets[0].summary = { ...wallet, name: n, customName: n };
      f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: wallet.walletId });
      f.world.settings.backupFailures.push({ walletId: wallet.walletId, failedAt: f.world.settings.backups[0].createdAt + 60 });
    }, LONG_WALLET);
    if (w.phone) await fromMore(w.page, "settings-backups");
    else {
      await navigate(w, "settings");
      await w.page.getByTestId("settings-tabs-backups").click();
    }
    await w.page.getByTestId("settings-backup-list").waitFor();
    await lineFits(w.page, "backup list", `[data-testid="settings-backup-list"] ${w.phone ? ".ph-item-value" : "li"}`, LONG_WALLET);
    await lineFits(w.page, "failed backup", '[data-testid="settings-backup-failed"] p', LONG_WALLET);
  },

  "Accounts: a 64-character wallet and account in the switcher, Settings ▸ Wallets and its sheets": async (w) => {
    const account = LONG_WALLET.split("").reverse().join("");
    await open(w, "accounts");
    await w.page.evaluate(([wallet, account]) => {
      const f = window.__dwFixture!;
      const all = f.world.wallets;
      const first = all[0].summary;
      all.forEach((x) => {
        const of = x.summary.account;
        if (x.summary.walletId === first.walletId) x.summary = { ...first, name: wallet, customName: wallet };
        else if (of) x.summary = { ...x.summary, account: { ...of, walletName: wallet }, ...(of.index === 1 ? { name: account, customName: account } : {}) };
      });
      f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: first.walletId });
    }, [LONG_WALLET, account] as const);
    await press(w, "toolbar-wallet-picker");
    await w.page.getByTestId("toolbar-wallet-menu").waitFor();
    await ellipsisFits(w.page, "menu, wallet", ".wallet-menu-group-name");
    await ellipsisFits(w.page, "menu, account", ".wallet-menu-group > .wallet-menu-item:nth-child(3) .wallet-menu-name");
    await press(w, "toolbar-menu-manage-wallets");
    await w.page.getByTestId("settings-add-account").waitFor();
    if (w.phone) await ellipsisFits(w.page, "settings", ':is([data-testid="settings-group-a1a1a1a1"], [data-testid="settings-wallet-01aca1a1"]) .settings-wallet-name');
    else for (const name of [LONG_WALLET, account]) await lineFits(w.page, "settings", ".settings-wallet-name", name);
    await press(w, "settings-group-a1a1a1a1-remove");
    await w.page.getByTestId("settings-remove-accounts").waitFor();
    await lineFits(w.page, "remove sheet", '[data-testid="settings-remove-accounts"] li', account);
    await sheetFits(w.page, "remove sheet");
    await w.page.keyboard.press("Escape");
    await press(w, "settings-wallet-01aca1a1-remove");
    await w.page.getByTestId("settings-remove-funded").waitFor();
    await sheetFits(w.page, "remove an account");
    await w.page.keyboard.press("Escape");
    await press(w, "settings-add-account");
    await w.page.getByRole("dialog").waitFor();
    await sheetFits(w.page, "add account");
  },

  "Settings ▸ Advanced: a 63-character own username in an identity's row and in Connected apps' intro": async (w) => {
    await open(w, "dashpay-identities");
    await w.page.evaluate((n) => {
      const f = window.__dwFixture!;
      const own = f.world.dashpay!.identities.find((i) => i.isMain)!;
      own.names = [n, ...own.names];
      own.mainName = n;
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "identities" } });
    }, LONG_NAME);
    if (w.phone) await fromMore(w.page, "settings-advanced");
    else {
      await navigate(w, "settings");
      await w.page.getByTestId("settings-tabs-advanced").click();
    }
    await expect(w.page.getByTestId("identity-username").filter({ hasText: LONG_NAME })).toBeVisible();
    await lineFits(w.page, "identity row", ".identity-row-title", LONG_NAME);
    await lineFits(w.page, "connected apps intro", '[data-testid="connected-apps-intro"]', LONG_NAME);
  },

  "Tools ▸ Repair: a stuck registration of a 63-character name": async (w) => {
    await open(w, "tools-stuck-funding");
    await w.page.evaluate((n) => void (window.__dwFixture!.world.dashpay!.registrations[0].label = n), LONG_NAME);
    if (w.phone) await fromMore(w.page, "tools-repair");
    else {
      await navigate(w, "tools");
      await w.page.getByTestId("tools-tabs-repair").click();
    }
    await w.page.getByTestId("repair-stuck").waitFor();
    await lineFits(w.page, "stuck registration", '[data-testid="repair-stuck"] li > span', LONG_NAME);
  },

  "Pay page: a payment request from a host of 71, 253 and 499 characters, loading and opened": async (w) => {
    for (const long of Object.values(HOSTS)) {
      await open(w, "funded");
      await w.page.evaluate(() => void ((window as unknown as { release: () => void }).release = window.__dwFixture!.hold("bip70_open")));
      await w.page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
      await w.page.getByTestId("open-uri-input").fill("dash:?r=https://unsigned.example/invoice/19");
      await press(w, "open-uri-open");
      await w.page.getByTestId("pay-request-loading").waitFor();
      await drawAs(w.page, '[data-testid="pay-request"]', "unsigned.example", long);
      await lineFits(w.page, `loading, ${long.length}-character host`, '[data-testid="pay-request-loading"]', long);
      await w.page.evaluate(() => (window as unknown as { release: () => void }).release());
      await w.page.getByTestId("pay-request-unverified-note").waitFor();
      await drawAs(w.page, '[data-testid="pay-request"]', "unsigned.example", long);
      await lineFits(w.page, `merchant, ${long.length}-character host`, '[data-testid="pay-request-merchant"] .detail-value', long);
      await lineFits(w.page, `note, ${long.length}-character host`, '[data-testid="pay-request-unverified-note"]', long);
    }
  },

  "Connected apps: an app that returns to a long host": async (w) => {
    await open(w, "dashpay-connected-apps");
    await w.page.evaluate((h) => void (window.__dwFixture!.world.connectedApps![0].returnsTo = h), HOSTS[71]);
    if (w.phone) await fromMore(w.page, "settings-advanced");
    else {
      await navigate(w, "settings");
      await w.page.getByTestId("settings-tabs-advanced").click();
    }
    await w.page.getByTestId("connected-app-row").first().waitFor();
    await lineFits(w.page, "returns to", '[data-testid="connected-app-returns-to"]', HOSTS[71]);
  },

  "App Connect: an app's 63-character document type, its 25-character token, its own long name when connected": async (w) => {
    await open(w, "dashpay-registered");
    await w.page.evaluate((l) => window.__dwFixture!.deliverLinks([{ kind: "appConnect", linkId: l, returnsTo: "gov.dashhq.example" }]), CONNECT_LINKS.tokenCost);
    await expect(w.page.getByTestId("connect-approve")).toBeEnabled({ timeout: 20_000 });
    await drawAs(w.page, '[data-testid="connect-sheet"] .check-row', "post", LONG_NAME);
    await drawAs(w.page, '[data-testid="connect-token-cost"]', "Yappr Points", TOKEN_25);
    await lineFits(w.page, "document type", '[data-testid="connect-sheet"] .check-row > span', LONG_NAME);
    await lineFits(w.page, "token cost", '[data-testid="connect-token-cost"]', TOKEN_25);
    await sheetFits(w.page, "review");
    await authorize(w.page, w.page.getByTestId("connect-approve"));
    await w.page.getByTestId("connect-done").waitFor({ timeout: 20_000 });
    await drawAs(w.page, '[data-testid="connect-done"]', "Yappr", LONG_NAME);
    await lineFits(w.page, "connected", '[data-testid="connect-done"]', LONG_NAME);
    await sheetFits(w.page, "connected");
  },

  "App Connect: a group's 64-character document type": async (w) => {
    await open(w, "dashpay-registered");
    await w.page.evaluate((l) => window.__dwFixture!.deliverLinks([{ kind: "appConnect", linkId: l, returnsTo: "gov.dashhq.example" }]), CONNECT_LINKS.groupTokens);
    await w.page.locator(".connect-group-name").first().waitFor();
    await drawAs(w.page, ".connect-group-name", "like", LONG_WALLET);
    await lineFits(w.page, "group document type", ".connect-group-name", LONG_WALLET);
    await sheetFits(w.page, "review");
  },

  "Token send: a 25-character token name, sending and sent": async (w) => {
    await open(w, "dashpay-tokens");
    if (w.phone) await fromMore(w.page, "profile");
    else await navigate(w, "pay");
    await press(w, w.phone ? "profile-tokens-row" : "pay-tokens");
    const row = w.page.locator('[data-testid=tokens-row][data-token="GEMtokenFixture1111111111111111111111111111"]');
    await row.getByTestId("tokens-shielded-balance").waitFor();
    if (w.phone) await row.tap();
    else await row.click();
    await press(w, "token-send");
    await w.page.getByTestId("token-send-sheet").waitFor();
    await w.page.getByTestId("token-send-recipient").fill(`tdash1${"q9".repeat(36)}`);
    await w.page.getByTestId("token-send-amount").fill("100");
    await press(w, "token-send-review");
    await authorize(w.page, w.page.getByTestId("token-send-confirm"));
    await w.page.getByTestId("token-send-success").waitFor({ timeout: 20_000 });
    await drawAs(w.page, '[data-testid="token-send-sheet"]', "Gem", TOKEN_25);
    await lineFits(w.page, "sent", '[data-testid="token-send-success"]', TOKEN_25);
    await sheetFits(w.page, "sent");
  },

  "Marketplace Transfer: a 63-character name that isn't found": async (w) => {
    await open(w, "dashpay-registered");
    await navigate(w, "marketplace");
    await press(w, "marketplace-view-all");
    await press(w, "marketplace-name-alice-art");
    await press(w, "marketplace-transfer");
    await w.page.getByTestId("marketplace-transfer-recipient").fill(`@${LONG_NAME}`);
    await press(w, "marketplace-transfer-next");
    await w.page.getByTestId("marketplace-transfer-not-found").waitFor();
    await lineFits(w.page, "not found", '[data-testid="marketplace-transfer-not-found"]', LONG_NAME);
    await sheetFits(w.page, "not found");
  },

  "Saved links: a 63-character title": async (w) => {
    await open(w, "saved-links");
    const title = w.page.getByTestId("saved-links").locator(".saved-link-title").first();
    await title.waitFor();
    await drawAs(w.page, '[data-testid="saved-links"] .saved-link-title', (await title.textContent()) ?? "", LONG_NAME);
    await lineFits(w.page, "title", ".saved-link-title", LONG_NAME);
    await sheetFits(w.page, "saved links");
  },

  "Source detail: cancelling a payment to a contact with a 63-character username": async (w) => {
    await open(w, "platform-payout-failed-may-land");
    await navigate(w, "activity");
    await w.page.getByTestId("tx-list").waitFor();
    await w.page.locator('button[data-txid="platform:contactPayment:cp-held:mayland"]').click();
    await w.page.getByTestId("source-detail").waitFor();
    await press(w, "source-detail-cancel");
    await w.page.getByTestId("platform-cancel-body").waitFor();
    await drawAs(w.page, '[data-testid="platform-cancel-body"]', "Bob Builder", `@${LONG_NAME}`);
    await lineFits(w.page, "cancel", '[data-testid="platform-cancel-body"]', LONG_NAME);
    await sheetFits(w.page, "cancel");
  },

  "Masternodes: tracking one named with 64 characters, adding its key and untracking it": async (w) => {
    await w.page.clock.setFixedTime(new Date("2026-09-18T12:00:00Z"));
    await open(w, "mn-track");
    if (w.phone) await fromMore(w.page, "masternodes");
    else await w.page.getByTestId("sidebar-masternodes").click();
    await w.page.getByTestId("page-masternodes").waitFor();
    await press(w, "mn-page-more");
    await press(w, "mn-page-more-track");
    const track = w.page.getByTestId("mn-track-sheet");
    await track.getByTestId("mn-track-query").fill("198.51.100.42");
    await track.getByTestId("mn-track-find").click();
    await track.getByTestId("mn-track-label").fill(LONG_WALLET);
    await track.getByTestId("mn-track-submit").click();
    await w.page.getByTestId("mn-add-key-sheet").waitFor();
    await lineFits(w.page, "add key", '[data-testid="mn-add-key-sheet"] .mg-sheet-body > p.mg-flush:first-child', LONG_WALLET);
    await sheetFits(w.page, "add key");
    await w.page.getByTestId("mn-add-key-sheet").getByRole("button", { name: said(w.lang, "common.cancel") }).click();
    await press(w, "mn-more");
    await press(w, "mn-more-untrack");
    await w.page.getByTestId("mn-untrack-sheet").waitFor();
    await lineFits(w.page, "untrack", '[data-testid="mn-untrack-sheet"] .mg-sheet-body > p.mg-flush:first-child', LONG_WALLET);
    await sheetFits(w.page, "untrack");
  },

  "Masternodes: withdrawing from a node named with 64 characters": async (w) => {
    await w.page.clock.setFixedTime(new Date("2026-09-18T12:00:00Z"));
    await open(w, "mn-locked");
    if (w.phone) await fromMore(w.page, "masternodes");
    else await w.page.getByTestId("sidebar-masternodes").click();
    await press(w, `mn-row-${CLUB}`);
    await press(w, "mn-withdraw-open");
    await w.page.getByTestId("mn-withdraw").waitFor();
    const name = w.page.locator('[data-testid="mn-withdraw"] .mg-sheet-body > p.mg-flush:first-child');
    await drawAs(w.page, '[data-testid="mn-withdraw"] .mg-sheet-body > p.mg-flush:first-child', (await name.textContent()) ?? "", LONG_WALLET);
    await lineFits(w.page, "withdraw", '[data-testid="mn-withdraw"] .mg-sheet-body > p.mg-flush:first-child', LONG_WALLET);
    await sheetFits(w.page, "withdraw");
  },

  "Shared masternode: a participant named with 64 characters": async (w) => {
    await w.page.clock.setFixedTime(new Date("2026-09-18T12:00:00Z"));
    await open(w, "sh-participant-approve");
    if (w.phone) {
      await fromMore(w.page, "masternodes");
      await press(w, "mn-page-more");
      await press(w, "mn-page-more-shared");
    } else {
      await w.page.getByTestId("sidebar-masternodes").click();
      await press(w, "mn-shared");
    }
    await w.page.getByTestId("sh-in-progress").getByRole("button").first().click();
    const cell = w.page.locator('[data-testid^="sh-row-"] td').first();
    await cell.waitFor();
    await drawAs(w.page, '[data-testid^="sh-row-"] td', (await cell.evaluate((e) => e.firstChild?.nodeValue ?? "")).trim(), LONG_WALLET);
    await lineFits(w.page, "participant", '[data-testid^="sh-row-"] td:first-child', LONG_WALLET);
  },
};

/** The backups in the app's own folder, on a phone or a tablet. */
export const LISTED_CASES: Record<string, (w: Where) => Promise<void>> = {
  "Backups in the app: a 64-character wallet name in its row, its sheet, and once it is restored": async (w) => {
    await open(w, "two-wallets", "&unlock=passphrase");
    await w.page.evaluate((n) => {
      const { world } = window.__dwFixture!;
      const { settings, wallets } = world;
      wallets[0].summary = { ...wallets[0].summary, watchOnly: true };
      const { walletId } = wallets[0].summary;
      const backup = settings.backups.find((b) => b.walletId === walletId)!;
      settings.files[backup.path] = {
        info: { kind: "dwBackup", network: world.launch.network, walletCount: 1, createdAt: backup.createdAt, formatVersion: 2 } as never,
        passphrase: "from then",
        wallets: [{ walletId, name: n, phrase: "the keys of a file", hasMnemonic: false }],
      };
    }, LONG_WALLET);
    await nameWallet(w.page, 0, LONG_WALLET);
    if (w.phone) await fromMore(w.page, "settings-backups");
    else {
      await navigate(w, "settings");
      await w.page.getByTestId("settings-tabs-backups").click();
    }
    const row = w.page.getByTestId("listed-backup").filter({ hasText: LONG_WALLET }).first();
    await row.waitFor();
    await lineFits(w.page, "row", `[data-testid="listed-backup"] ${w.phone ? ".ph-item-value" : "bdi"}`, LONG_WALLET);
    await row.tap();
    await w.page.getByTestId("listed-backup-restore").waitFor();
    await lineFits(w.page, "sheet's title", '[data-testid="listed-backup-sheet"] .sheet-title', LONG_WALLET);
    await sheetFits(w.page, "a backup's sheet");
    await press(w, "listed-backup-restore");
    await w.page.getByTestId("settings-import-passphrase").fill("from then");
    await sheetFits(w.page, "restore");
    await press(w, "settings-import-run");
    await w.page.getByTestId("settings-import-done-0").waitFor();
    await sheetFits(w.page, "restored");
  },

  "Restore from a file on the first screen: a 64-character wallet name in the list and over its details": async (w) => {
    await w.page.goto(fixtureUrl("no-wallet", "light", `${w.extra ?? ""}${w.lang === "en" ? "" : `&lang=${w.lang}`}`));
    await w.page.getByTestId("onboarding-advanced").waitFor();
    await w.page.evaluate((dir) => {
      const { world, now } = window.__dwFixture!;
      const walletId = "9f3c61d2".repeat(8);
      const path = `${dir}/${walletId}.2026-10-04-09-00.dwbackup`;
      const createdAt = Math.floor(now.getTime() / 1000) - 2 * 86_400;
      world.settings.backups.push({ path, walletId, createdAt, sizeBytes: 3_190, automatic: true, shared: null });
      world.settings.files[path] = {
        info: { kind: "dwBackup", network: world.launch.network, walletCount: 1, createdAt, formatVersion: 2 } as never,
        passphrase: "from then",
        wallets: [{ walletId, name: "Savings", phrase: "the keys of a file", hasMnemonic: false }],
      };
    }, FIXTURE_BACKUP_DIR);
    await press(w, "onboarding-advanced");
    await press(w, "onboarding-restore-file");
    const name = w.page.getByTestId("listed-backup").locator("bdi");
    await name.waitFor();
    const removed = (await name.textContent())!;
    await drawAs(w.page, '[data-testid="listed-backup"]', removed, LONG_WALLET);
    await lineFits(w.page, "row", `[data-testid="listed-backup"] ${w.phone ? ".ph-item-value" : "bdi"}`, LONG_WALLET);
    await press(w, "listed-backup");
    await w.page.getByTestId("restore-file-made").waitFor();
    await drawAs(w.page, '[data-testid="restore-file-kind"]', removed, LONG_WALLET);
    await lineFits(w.page, "over the details", '[data-testid="restore-file-kind"]', LONG_WALLET);
  },
};

/** A phone only: App Connect's "Sign in as" list and a choice list, each with a 63-character option. */
export const PHONE_CASES: Record<string, (w: Where) => Promise<void>> = {
  "Backups: a 64-character name of the wallet chosen to back up": async (w) => {
    await open(w, "two-wallets", "&unlock=passphrase");
    await nameWallet(w.page, 0, LONG_WALLET);
    await fromMore(w.page, "settings-backups");
    await w.page.getByTestId("settings-backup-wallet").filter({ hasText: LONG_WALLET }).waitFor();
    await lineFits(w.page, "chosen wallet", '[data-testid="settings-backup-wallet"] > .ph-item-value', LONG_WALLET);
  },

  "App Connect: the Sign in as list with a 63-character own username": async (w) => {
    await open(w, "dashpay-registered");
    await w.page.evaluate((n) => {
      const f = window.__dwFixture!;
      const own = f.world.dashpay!.identities.find((i) => i.isMain)!;
      own.names = [n, ...own.names];
      own.mainName = n;
      f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "identities" } });
    }, LONG_NAME);
    await w.page.evaluate((l) => window.__dwFixture!.deliverLinks([{ kind: "appConnect", linkId: l, returnsTo: "gov.dashhq.example" }]), CONNECT_LINKS.ok);
    await expect(w.page.getByTestId("connect-approve")).toBeEnabled({ timeout: 20_000 });
    await press(w, "connect-identity");
    await w.page.getByTestId("connect-identity-menu").waitFor();
    await lineFits(w.page, "option", '[data-testid="connect-identity-menu"] .dropdown-option-body', LONG_NAME);
    const edges = await w.page.evaluate(() => {
      const menu = document.querySelector('[data-testid="connect-identity-menu"]')!.getBoundingClientRect();
      const sheet = document.querySelector('[data-testid="connect-sheet"]')!.getBoundingClientRect();
      return { menu: [menu.left, menu.right], sheet: [sheet.left, sheet.right] };
    });
    expect(edges.menu[0], "menu inside the sheet").toBeGreaterThanOrEqual(edges.sheet[0] - 1);
    expect(edges.menu[1], "menu inside the sheet").toBeLessThanOrEqual(edges.sheet[1] + 1);
  },

  "A choice list with a 64-character option": async (w) => {
    await open(w, "funded");
    await fromMore(w.page, "settings-general");
    await w.page.getByTestId("settings-language-row").tap();
    const second = w.page.locator(".choice-option-label").nth(1);
    await second.waitFor();
    await drawAs(w.page, ".choice-list", (await second.textContent()) ?? "", LONG_WALLET);
    await lineFits(w.page, "option", ".choice-option-label", LONG_WALLET);
  },
};
