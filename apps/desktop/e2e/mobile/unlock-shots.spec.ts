import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test, type Page } from "./base";
import { THEMES, type Theme, sendFromDash } from "../helpers";
import { backUpNow, fromMore, leaveAndReturn, openPhone, protectWallet, settle } from "./phone";

// Unlocking, locking and first set-up on a phone, light and dark: DW_UNLOCK_SHOTS=<dir> writes
// <dir>/<theme>/NN-name.png from the project DW_SHOT_PROJECT names (iphone-webkit by default);
// DW_UNLOCK_ONLY=<substring> takes some of them. Without DW_UNLOCK_SHOTS the spec only walks the
// states. `device` picks the phone the fixture pretends to be.

const OUT = process.env.DW_UNLOCK_SHOTS;
const ONLY = process.env.DW_UNLOCK_ONLY;

type Shot = { name: string; scenario?: string; extra?: string; device?: "ios" | "android"; go: (page: Page) => Promise<void> };

const visible = async (p: Page, id: string) => p.getByTestId(id).isVisible();

/** Create up to the recovery phrase, the phone's way (the app PIN), else a passphrase. */
const toPhrase = async (p: Page) => {
  await p.getByTestId("onboarding-create").tap();
  await protectWallet(p);
  await backUpNow(p);
};

/** Lock, then away and back: the lock screen asks by itself, as after an automatic lock. */
const lockAndReturn = async (p: Page) => {
  await fromMore(p, "lock");
  await p.getByTestId("lock-screen").waitFor();
  await leaveAndReturn(p);
};

const toLock = async (p: Page) => {
  await lockAndReturn(p);
  // Let the phone's own prompt, if any, come and go.
  await p.getByTestId("fixture-system-prompt").waitFor({ state: "detached" }).catch(() => undefined);
  await p.waitForTimeout(700);
};

/** Lock, with the phone's prompt held open over the lock screen (`prompt=hold`). */
const toPrompt = async (p: Page) => {
  await lockAndReturn(p);
  await p.getByTestId("fixture-system-prompt").waitFor().catch(() => undefined);
  await p.waitForTimeout(400);
};

/** Send 0.25 DASH to a sample address up to the review sheet (the priced `fiat` world is Mainnet). */
const toReview = async (p: Page) => {
  await p.getByTestId("tab-money").tap();
  await p.getByTestId("money-send").tap();
  await p.getByTestId("pay-address").fill("XNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf");
  await sendFromDash(p);
  await p.getByTestId("pay-amount").fill("0.25");
  await p.getByTestId("pay-fee-line").waitFor();
  await p.getByTestId("pay-continue").tap();
  await p.getByTestId("pay-confirm-send").waitFor();
  // The phone's Send counts down before it takes a tap.
  await p.waitForTimeout(3500);
};

const SHOTS: Shot[] = [
  { name: "01-welcome", scenario: "no-wallet", go: async (p) => void (await p.getByTestId("onboarding-welcome").waitFor()) },
  {
    name: "02-create-protect",
    scenario: "no-wallet",
    go: async (p) => {
      await p.getByTestId("onboarding-create").tap();
      await p.getByTestId("onboarding-choosePassphrase").waitFor();
    },
  },
  {
    name: "02b-create-passphrase",
    scenario: "no-wallet",
    go: async (p) => {
      await p.getByTestId("onboarding-create").tap();
      await p.getByTestId("onboarding-choosePassphrase").waitFor();
      await p.getByTestId("onboarding-use-passphrase").waitFor({ timeout: 2_000 }).catch(() => undefined);
      if (await visible(p, "onboarding-use-passphrase")) await p.getByTestId("onboarding-use-passphrase").tap();
      await p.getByTestId("onboarding-passphrase-new").waitFor();
    },
  },
  {
    name: "02c-create-no-screen-lock",
    scenario: "no-wallet",
    extra: "&phoneLock=none",
    go: async (p) => {
      await p.getByTestId("onboarding-create").tap();
      await p.getByTestId("onboarding-choosePassphrase").waitFor();
    },
  },
  { name: "03-phrase", scenario: "no-wallet", go: toPhrase },
  {
    name: "04-verify",
    scenario: "no-wallet",
    go: async (p) => {
      await toPhrase(p);
      await p.getByTestId("onboarding-written-down").check();
      await p.getByTestId("onboarding-phrase-continue").tap();
      await p.getByTestId("onboarding-verifyPhrase").waitFor();
      await p.getByTestId("verify-chip").first().tap();
    },
  },
  {
    name: "05-restore",
    scenario: "no-wallet",
    go: async (p) => {
      await p.getByTestId("onboarding-restore").tap();
      await p.getByTestId("onboarding-restorePhrase").waitFor();
    },
  },
  // The phone's own prompt over the lock screen, as it appears (held open for the shot).
  { name: "06-lock-device", extra: "&prompt=hold", go: toPrompt },
  { name: "08-lock-device-cancelled", extra: "&prompt=cancel", go: toLock },
  { name: "09-lock-passphrase", extra: "&unlock=passphrase", go: toLock },
  { name: "10-lock-biometric", extra: "&unlock=biometric&prompt=hold", go: toPrompt },
  { name: "11-lock-biometric-use-passphrase", extra: "&unlock=biometric&prompt=cancel", go: toLock },
  {
    name: "12-lock-quick-receive",
    extra: "&prompt=cancel",
    go: async (p) => {
      await toLock(p);
      const tile = p.getByTestId("lock-receive");
      await ((await tile.count()) > 0 ? tile : p.getByTestId("lock-quick-receive")).tap();
      await p.getByTestId("quick-receive-qr").waitFor();
    },
  },
  { name: "13-review-device", scenario: "fiat", go: toReview },
  { name: "14-review-passphrase", scenario: "fiat", extra: "&unlock=passphrase", go: toReview },
  { name: "15-security-device", go: (p) => fromMore(p, "settings-security").then(() => p.getByTestId("page-settings").waitFor()) },
  { name: "16-security-passphrase", extra: "&unlock=passphrase", go: (p) => fromMore(p, "settings-security").then(() => p.getByTestId("page-settings").waitFor()) },
  { name: "17-security-biometric", extra: "&unlock=biometric", go: (p) => fromMore(p, "settings-security").then(() => p.getByTestId("page-settings").waitFor()) },
  {
    name: "22-vote-sheet-device",
    scenario: "governance",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("masternodes-tabs-governance").tap();
      await p.getByTestId("proposal-row-dash-incubator-nov").tap();
      await p.getByTestId("proposal-vote").tap();
      await p.getByTestId("vote-sheet").waitFor();
    },
  },
  {
    name: "23-vote-sheet-passphrase",
    scenario: "governance",
    extra: "&unlock=passphrase",
    go: async (p) => {
      await fromMore(p, "masternodes");
      await p.getByTestId("masternodes-tabs-governance").tap();
      await p.getByTestId("proposal-row-dash-incubator-nov").tap();
      await p.getByTestId("proposal-vote").tap();
      await p.getByTestId("vote-sheet").waitFor();
    },
  },
  {
    name: "24-recovery-phrase-device",
    go: async (p) => {
      await fromMore(p, "settings-security");
      await p.getByTestId("settings-security-recovery-phrase").tap();
      await p.getByTestId("recovery-phrase").waitFor();
    },
  },
  {
    name: "25-add-passphrase-device",
    go: async (p) => {
      await fromMore(p, "settings-security");
      await p.getByTestId("settings-change-passphrase").tap();
      await p.getByTestId("settings-change-sheet").waitFor();
    },
  },
  { name: "18-lock-device-android", device: "android", extra: "&prompt=hold", go: toPrompt },
  { name: "18b-lock-device-cancelled-android", device: "android", extra: "&prompt=cancel", go: toLock },
  { name: "19-lock-passphrase-android", device: "android", extra: "&unlock=passphrase", go: toLock },
  { name: "20-review-device-android", device: "android", scenario: "fiat", go: toReview },
];

const project = process.env.DW_SHOT_PROJECT ?? "iphone-webkit";
for (const theme of THEMES as readonly Theme[])
  for (const shot of SHOTS.filter((s) => !ONLY || s.name.includes(ONLY)))
    test(`unlock shot ${theme} ${shot.name}`, async ({ page }, info) => {
      test.skip(info.project.name !== project && !!OUT, "shots come from one project");
      test.setTimeout(120_000);
      const os = shot.device ?? (process.env.DW_SHOT_OS as "ios" | "android" | undefined) ?? (info.project.name === "android-chromium" ? "android" : "ios");
      // Wave 4's wallets: the phone's lock unless a shot says otherwise (PIN wallets: pin-shots.spec.ts).
      const extra = shot.extra ?? "";
      await openPhone(page, shot.scenario ?? "funded", theme, extra.includes("unlock=") ? extra : `&unlock=device${extra}`, os);
      await shot.go(page);
      await settle(page);
      if (!OUT) return;
      const dir = join(OUT, theme);
      mkdirSync(dir, { recursive: true });
      await page.screenshot({ path: join(dir, `${shot.name}.png`) });
    });
