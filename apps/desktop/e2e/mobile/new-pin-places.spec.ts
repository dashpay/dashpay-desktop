import { expect, test, type Page } from "./base";
import type { CredentialPlace } from "./credentialPlaces";
import { SIGN_LINKS } from "../../src/fixture/sign";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { deliverConnect, quoted } from "../connect";
import { armed, openTransfer, trackPageErrors, sendFromDash } from "../helpers";
import { fromMore, openPhone, settle, tab } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS } from "./pin";

// The phone lost the key of the open wallet and its recovery phrase was never backed up (`keyGone=1`,
// docs/design/MOBILE-UNLOCK.md): nothing the old PIN or the phone's lock proved still holds, and restoring
// would replace the wallet that is open. Every place that asks for it (credentialPlaces.ts, which
// src/components/credentialPlaces.test.ts holds to the code) offers the new PIN instead, never the restore, and
// then goes on with it from where it was.

/** `unproven`: a PIN wallet that lost its key and was given a new PIN whose vault write may not have landed. No
 * key is lost any more, but that PIN is not tried and a new one stays due. */
type Wallet = "pin-nobio" | "device" | "unproven";
const WALLETS: readonly Wallet[] = ["pin-nobio", "device", "unproven"];
const PINS: readonly Wallet[] = ["pin-nobio", "unproven"];
const NEW = "246810";
/** The words of a restore, of a PIN that no longer opens the wallet and of a phone that lost it. */
const OLD_WORDS = /with (its|your) recovery phrase|no longer opens|reopen the app/;
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

const newPin = (page: Page) => page.getByTestId("lost-pin");
const world = <T,>(page: Page, read: string) => page.evaluate(`window.__dwFixture.world.${read}`) as Promise<T>;

type Place = {
  scenario?: string;
  wallets?: readonly Wallet[];
  /** Opens the prompt, or the sheet it is in. */
  open: (page: Page) => Promise<void>;
  /** The key goes only once `open` has run: `ask` then brings the prompt (a prompt already drawn needs none).
   * `unheard`: the app hears it only from the attempt `ask` makes. */
  lostOnceOpen?: true | "unheard";
  ask?: (page: Page, wallet: Wallet) => Promise<void>;
  /** The prompt's test id. `null`: the place offers the new PIN itself, by the button `offer`. */
  prompt: string | null;
  offer?: string;
  /** What the new PIN leads on to: the same prompt with the new PIN's pad by itself (`pad`), after the same
   * press again (`press`), or, its own sheet gone, the wallet (`gone`). */
  then: { pad: string; press?: (page: Page) => Promise<void> } | { gone: string };
  /** What the new PIN on that pad does, where the walk goes on to the end. */
  done?: (page: Page) => Promise<void>;
};

const tap = (id: string) => async (page: Page) => page.getByTestId(id).tap();
const press = (id: string) => async (page: Page) => {
  const target = page.getByTestId(id);
  await expect(target).toBeEnabled({ timeout: 20_000 });
  await armed(target);
  await target.tap();
};
const security = (page: Page) => fromMore(page, "settings-security");
const grant = { prompt: "grant-sheet", then: { pad: "grant-sheet-pin" } } as const;

async function toReview(page: Page) {
  // Home's Send shortcut is Back up while the phrase isn't.
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").fill(ADDRESS);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of ["0", "point", "1"]) await page.getByTestId(`amount-key-${k}`).tap();
  await page.getByTestId("pay-continue").tap();
  await page.getByTestId("pay-confirm").waitFor();
}
const sent = async (page: Page) => {
  await expect(page.getByTestId("pay-confirm")).toHaveCount(0, { timeout: 20_000 });
  expect(await page.evaluate(() => window.__dwFixture!.calls.includes("authorize"))).toBe(true);
};
async function toTransfer(page: Page) {
  await openTransfer(page, "coreToShielded");
  await page.getByTestId("transfer-amount").fill("0.01");
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId("shielded-body")).toHaveAttribute("data-step", "confirm");
}
async function masternodes(page: Page, section: string) {
  await fromMore(page, "masternodes");
  await page.getByTestId(`masternodes-tabs-${section}`).tap();
}

/** The old credential given where the app does not know yet that it is gone: on the pad, or by the phone's prompt. */
const attempt = (pad: string, device: string) => async (page: Page, wallet: Wallet) => {
  if (wallet === "device") return press(device)(page);
  await expect(page.getByTestId(`${pad}-key-1`)).toBeEnabled({ timeout: 20_000 });
  await enterPin(page, pad, FIXTURE_PIN_DIGITS);
};
const REMOVE: Place = {
  open: async (page) => {
    await fromMore(page, "settings-wallets");
    await page.locator(".settings-wallet").first().getByText("Remove wallet").tap();
  },
  prompt: "settings-remove-passphrase",
  then: { pad: "settings-remove-passphrase-pin" },
};
const VOTE: Place = {
  scenario: "governance",
  open: async (page) => {
    await masternodes(page, "governance");
    await page.getByTestId("proposal-row-dash-incubator-nov").tap();
    await page.getByTestId("proposal-vote").tap();
    await page.getByTestId("vote-outcome-yes").tap();
  },
  prompt: "vote-pin",
  then: { pad: "vote-pin", press: press("vote-send") },
  done: async (page) => expect(page.getByTestId("vote-result-title")).toBeVisible({ timeout: 15_000 }),
};

/** An unwritten phrase takes the phone's own lock (lost-pin.spec.ts). Written down there, with the new PIN not
 * set yet, it takes a PIN again. */
const writtenDown = (page: Page) =>
  page.evaluate(() => {
    const w = window.__dwFixture!.world;
    w.phone!.newPinStays = true;
    w.phraseBackups = Object.fromEntries(w.lock.walletsWithSecrets.map((id) => [id, "verified" as const]));
  });

const PLACES: Record<CredentialPlace, Place> = {
  phraseFromBackups: {
    open: async (page) => {
      await writtenDown(page);
      await fromMore(page, "settings-backups");
      await page.getByTestId("settings-backups-phrase").tap();
    },
    prompt: "recovery-passphrase",
    then: { pad: "recovery-passphrase-pin", press: tap("settings-backups-phrase") },
  },
  phraseFromSecurity: {
    open: async (page) => {
      await writtenDown(page);
      await security(page);
      await page.getByTestId("settings-security-recovery-phrase").tap();
    },
    prompt: "recovery-passphrase",
    then: { pad: "recovery-passphrase-pin", press: tap("settings-security-recovery-phrase") },
  },
  removeWallet: REMOVE,
  exportForCore: {
    open: async (page) => {
      await fromMore(page, "settings-advanced");
      await page.getByTestId("settings-export").tap();
      await page.getByTestId("settings-export-descriptors").tap();
    },
    prompt: "settings-export-passphrase",
    then: { pad: "settings-export-passphrase-pin" },
  },
  securityButton: { open: security, prompt: null, offer: "settings-change-pin", then: { gone: "lost-pin" } },
  biometricUnlock: {
    wallets: PINS,
    open: async (page) => {
      await security(page);
      await page.getByTestId("settings-biometric-row").tap();
    },
    prompt: "settings-biometric-passphrase",
    then: { pad: "settings-biometric-passphrase-pin" },
  },
  confirmEveryPayment: {
    open: async (page) => {
      await security(page);
      await page.getByTestId("settings-payment-auth").tap();
    },
    prompt: "settings-payment-auth-passphrase",
    then: { pad: "settings-payment-auth-passphrase-pin" },
  },
  spendingLimit: {
    scenario: "funded-signing-window",
    open: async (page) => {
      await security(page);
      await page.getByTestId("settings-spend-limit").tap();
      await page.getByTestId("settings-spend-limit-0").tap();
    },
    prompt: "settings-spend-limit-passphrase",
    then: { pad: "settings-spend-limit-passphrase-pin" },
  },
  // Nothing of the wallet is kept, so whoever only wants it gone sets a PIN on the way, in the same sheet.
  wipe: {
    open: async (page) => {
      await security(page);
      await page.getByTestId("settings-wipe").tap();
      await page.getByTestId("settings-wipe-sentence").fill(await page.getByTestId("settings-wipe-phrase").innerText());
      await page.getByTestId("settings-wipe-continue").tap();
    },
    prompt: "settings-wipe-passphrase",
    then: { pad: "settings-wipe-passphrase-pin" },
    done: async (page) => {
      await expect(page.getByTestId("onboarding")).toBeVisible({ timeout: 20_000 });
      expect(await world<number>(page, "wallets.length")).toBe(0);
    },
  },
  addPassphraseOpen: {
    wallets: ["device"],
    lostOnceOpen: true,
    open: async (page) => {
      await security(page);
      await page.getByTestId("settings-change-passphrase").tap();
      await expect(page.getByTestId("settings-change-form")).toBeVisible();
    },
    prompt: "settings-change",
    then: { gone: "settings-change-sheet" },
  },
  changePinOpen: {
    wallets: PINS,
    lostOnceOpen: true,
    open: async (page) => {
      await security(page);
      await page.getByTestId("settings-change-pin").tap();
      await expect(page.getByTestId("settings-pin-keys")).toBeVisible();
    },
    prompt: "settings-pin",
    then: { gone: "settings-pin-sheet" },
  },
  usePassphraseOpen: {
    wallets: PINS,
    lostOnceOpen: true,
    open: async (page) => {
      await security(page);
      await page.getByTestId("settings-protection-advanced").tap();
      await page.getByTestId("settings-use-passphrase").tap();
      await expect(page.getByTestId("settings-pin-keys")).toBeVisible();
    },
    prompt: "settings-pin",
    then: { gone: "settings-pin-sheet" },
  },
  deviceToPinOpen: {
    wallets: ["device"],
    lostOnceOpen: true,
    open: async (page) => {
      await security(page);
      await page.getByTestId("settings-protection-advanced").tap();
      await page.getByTestId("settings-set-pin").tap();
      await expect(page.getByTestId("settings-pin-keys")).toBeVisible();
    },
    prompt: "settings-pin",
    then: { gone: "settings-pin-sheet" },
  },
  masternodeKey: {
    open: async (page) => {
      await page.getByTestId("tab-more").tap();
      await page.getByTestId("more-search").fill("masternode keys");
      await page.getByTestId("more-results").getByTestId("more-find-mn-keys").tap();
      await page.getByTestId("mn-key-0-show").tap();
      await page.getByTestId("mn-key-0-reveal").tap();
    },
    prompt: "mn-key-0-passphrase",
    then: { gone: "mn-key-sheet" },
  },
  fundraiser: {
    open: async (page) => {
      await page.getByTestId("tab-money").tap();
      await page.getByTestId("money-receive").tap();
      await page.getByTestId("shielded-receive-open").tap();
      await page.getByTestId("fundraising-open").tap();
      await page.getByTestId("fundraising-use-wallet").tap();
      await page.getByTestId("fundraising-continue").tap();
    },
    prompt: "fundraising-passphrase",
    then: { pad: "fundraising-passphrase-pin" },
  },
  proposalVote: VOTE,
  usernameVote: {
    scenario: "names-vote-mixed",
    open: async (page) => {
      await masternodes(page, "names");
      await page.getByTestId("name-row-a11ce").tap();
      await page.getByTestId("name-vote").tap();
      await page.getByTestId("name-choice-abstain").tap();
    },
    prompt: "name-vote-pin",
    then: { pad: "name-vote-pin", press: press("name-vote-send") },
  },
  masternodeChange: {
    scenario: "mn-list",
    open: async (page) => {
      await fromMore(page, "masternodes");
      await page.locator('[data-testid^="mn-row-"]').first().tap();
      await page.getByTestId("mn-change-keys").tap();
      await page.getByTestId("mn-change-operator-keychain").tap();
    },
    prompt: "mn-change-pin",
    then: { pad: "mn-change-pin", press: press("mn-change-send") },
  },
  payment: { open: toReview, prompt: "pay-confirm-pin", then: { pad: "pay-confirm-pin" }, done: sent },
  paymentOpen: { open: toReview, lostOnceOpen: true, prompt: "pay-confirm-pin", then: { pad: "pay-confirm-pin" }, done: sent },
  paymentFindsOut: { open: toReview, lostOnceOpen: "unheard", ask: attempt("pay-confirm-pin", "pay-confirm-send"), prompt: "pay-confirm-pin", then: { pad: "pay-confirm-pin" }, done: sent },
  voteStepOpen: {
    ...VOTE,
    wallets: PINS,
    lostOnceOpen: true,
    open: async (page) => {
      await VOTE.open(page);
      await press("vote-send")(page);
      await expect(page.getByTestId("vote-pin-keys")).toBeVisible();
    },
  },
  voteFindsOut: {
    ...VOTE,
    lostOnceOpen: "unheard",
    ask: async (page, wallet) => {
      await press("vote-send")(page);
      if (wallet !== "device") await attempt("vote-pin", "")(page, wallet);
    },
  },
  removeFindsOut: { ...REMOVE, lostOnceOpen: "unheard", ask: attempt("settings-remove-passphrase-pin", "settings-remove-passphrase-device") },
  transfer: { open: toTransfer, ask: press("shielded-go"), ...grant },
  transferOpen: {
    open: async (page) => {
      await toTransfer(page);
      await press("shielded-go")(page);
      await expect(page.getByTestId("grant-sheet-form")).toBeVisible();
    },
    wallets: PINS,
    lostOnceOpen: true,
    ...grant,
  },
  profile: {
    scenario: "dashpay-registered",
    open: async (page) => {
      await fromMore(page, "profile");
      await page.getByTestId("profile-edit").tap();
      await page.getByTestId("edit-profile-name").fill("Alice L.");
    },
    ask: press("edit-profile-save"),
    ...grant,
  },
  appConnect: {
    scenario: "dashpay-registered",
    open: async (page) => {
      await deliverConnect(page, "ok");
      await page.locator("[data-testid=connect-body]:not([data-phase=loading])").waitFor();
      await quoted(page);
    },
    ask: press("connect-approve"),
    ...grant,
  },
  appSign: {
    scenario: "dashpay-registered",
    open: async (page) => {
      await page.evaluate((id) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId: id, returnsTo: null }]), SIGN_LINKS.ok);
      await page.locator("[data-testid=sign-body]:not([data-phase=loading])").waitFor();
    },
    ask: press("sign-approve"),
    ...grant,
  },
  tips: {
    scenario: "dashpay-registered",
    open: async (page) => {
      await fromMore(page, "profile");
      await page.getByTestId("profile-tips").tap();
      await page.getByTestId("tip-core").getByRole("button", { name: "Publish" }).tap();
    },
    ask: press("tip-confirm"),
    ...grant,
  },
  // Its step is in a page's action bar, not in a sheet.
  username: {
    open: async (page) => {
      await tab(page, "contacts");
      await page.getByTestId("join-create").tap();
      await page.getByTestId("registration-name-field").fill("alice-77");
      await expect(page.getByTestId("registration-availability")).toHaveAttribute("data-tone", "ok");
      await page.getByTestId("registration-next").tap();
      const decline = page.getByTestId("instant-offer-decline");
      await expect(decline.or(page.getByTestId("registration-fee"))).toBeVisible();
      if (await decline.isVisible()) await decline.tap();
    },
    ask: press("registration-pay"),
    ...grant,
  },
};

/** The key goes while the wallet is open and in use; the app hears it on its return (`hears`). */
async function loseKey(page: Page, wallet: Wallet, hears = true) {
  await page.evaluate((wallet) => {
    const w = window.__dwFixture!.world;
    w.phraseBackups = Object.fromEntries(w.lock.walletsWithSecrets.map((id) => [id, "pending" as const]));
    if (wallet === "device") w.phone!.keyLost = true;
    else if (wallet === "unproven") w.phone!.pinUnproven = true;
    else w.phone!.pinInvalidated = true;
  }, wallet);
  if (hears) await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange", { bubbles: true })));
}
const unlock = (wallet: Wallet) => `&unlock=${wallet === "device" ? "device" : "pin-nobio"}`;
async function openWithout(page: Page, scenario: string, wallet: Wallet) {
  await openPhone(page, scenario, "light", unlock(wallet));
  await loseKey(page, wallet);
  await newPin(page).getByRole("button", { name: "Close" }).tap();
  await expect(newPin(page)).toHaveCount(0);
}

test.describe.configure({ timeout: 120_000 });
test.use({ actionTimeout: 20_000 });
test.beforeEach(async ({ page }) => page.clock.setFixedTime(FIXTURE_NOW));

for (const [name, place] of Object.entries(PLACES))
  for (const wallet of place.wallets ?? WALLETS)
    test(`${name} leads to the new PIN and goes on with it, never to a restore (${wallet})`, async ({ page }) => {
      const errors = trackPageErrors(page);
      const scenario = place.scenario ?? "funded";
      if (place.lostOnceOpen) await openPhone(page, scenario, "light", unlock(wallet));
      else await openWithout(page, scenario, wallet);
      const prompts = await world<number>(page, "phone.prompts");
      await place.open(page);
      if (place.lostOnceOpen) await loseKey(page, wallet, place.lostOnceOpen === true);
      await place.ask?.(page, wallet);
      const offer = page.getByTestId(place.offer ?? `${place.prompt}-new-pin`);
      await expect(offer).toBeVisible({ timeout: 20_000 });
      await expect(offer).toHaveText("Set a new PIN");
      if (place.prompt) {
        await expect(page.getByTestId(`${place.prompt}-gone`)).toHaveText("The phone lost this wallet's key. Set a new PIN first.");
        await expect(page.getByTestId(`${place.prompt}-restore`)).toHaveCount(0);
      }
      await expect(page.getByText(OLD_WORDS)).toHaveCount(0);
      // Nothing asked the phone for the credential it no longer has.
      expect(await world<number>(page, "phone.prompts")).toBe(prompts);
      await offer.scrollIntoViewIfNeeded();
      await offer.tap();
      await expect(newPin(page)).toBeVisible();
      await settle(page);
      await enterPin(page, "lost-pin-new", NEW);
      await expect(page.getByRole("heading", { name: "Confirm PIN" })).toBeVisible();
      await enterPin(page, "lost-pin-new", NEW);
      await expect(newPin(page)).toHaveCount(0);
      if ("gone" in place.then) await expect(page.getByTestId(place.then.gone)).toHaveCount(0);
      else {
        await place.then.press?.(page);
        await expect(page.getByTestId(`${place.then.pad}-keys`)).toBeVisible({ timeout: 20_000 });
        // What the attempt said of the old one is gone with it.
        await expect(page.getByText(OLD_WORDS)).toHaveCount(0);
        if (place.done) {
          await expect(page.getByTestId(`${place.then.pad}-key-1`)).toBeEnabled();
          await enterPin(page, place.then.pad, NEW);
          await place.done(page);
        }
      }
      expect(errors).toEqual([]);
    });

for (const wallet of WALLETS)
  test(`closed without a new PIN, the payment is still there and still asks for one (${wallet})`, async ({ page }) => {
    await openWithout(page, "funded", wallet);
    await toReview(page);
    await page.getByTestId("pay-confirm-pin-new-pin").tap();
    await expect(newPin(page)).toBeVisible();
    await newPin(page).getByRole("button", { name: "Close" }).tap();
    await expect(newPin(page)).toHaveCount(0);
    await expect(page.getByTestId("pay-confirm-total")).toBeVisible();
    await expect(page.getByTestId("pay-confirm-pin-new-pin")).toBeVisible();
    await expect(page.getByTestId("pay-confirm-send")).toHaveCount(0);
  });

for (const [what, scenario, open, go, error] of [
  ["payment", "funded", toReview, "pay-confirm-send", "pay-confirm-error"],
  ["vote", "governance", VOTE.open, "vote-send", "vote-error"],
] as const)
  test(`where every phrase is backed up no new PIN is offered, and a ${what} that finds the key gone says what opens the wallet`, async ({ page }) => {
    await openPhone(page, scenario, "light", unlock("device"));
    await open(page);
    await page.evaluate(() => {
      const w = window.__dwFixture!.world;
      w.phraseBackups = Object.fromEntries(w.lock.walletsWithSecrets.map((id) => [id, "verified" as const]));
      w.phone!.keyLost = true;
    });
    await press(go)(page);
    await expect(page.getByTestId(error)).toHaveText("Restore this wallet with its recovery phrase to open it again.");
    await expect(page.getByTestId(go)).toBeVisible();
    await expect(page.getByText("Set a new PIN")).toHaveCount(0);
  });

test("a link's sheet takes the place of the offered new PIN, and its own prompt offers it again", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio&keyGone=1");
  await expect(newPin(page)).toBeVisible();
  await deliverConnect(page, "ok");
  await quoted(page);
  await press("connect-approve")(page);
  await page.getByTestId("grant-sheet-new-pin").tap();
  await expect(newPin(page)).toBeVisible();
  await enterPin(page, "lost-pin-new", NEW);
  await expect(page.getByRole("heading", { name: "Confirm PIN" })).toBeVisible();
  await enterPin(page, "lost-pin-new", NEW);
  await expect(newPin(page)).toHaveCount(0);
  await expect(page.getByTestId("connect-sheet")).toBeVisible();
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
});
