import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { test, type Page } from "./base";
import { THEMES, type Theme } from "../helpers";
import { backUpNow, fromMore, openActivity, openPhone, protectWallet, settle } from "./phone";

// First run and the daily screens on a phone (onboarding, lock, Home, Activity, transaction
// details), light and dark: DW_CORE_SHOTS=<dir> writes <dir>/<theme>/NN-name.png from the project
// DW_SHOT_PROJECT names (iphone-webkit by default); DW_CORE_ONLY=<substring> takes some of them.
// Without DW_CORE_SHOTS the spec only walks the states.

const OUT = process.env.DW_CORE_SHOTS;
const ONLY = process.env.DW_CORE_ONLY;

type Shot = { name: string; scenario?: string; extra?: string; go: (page: Page) => Promise<void> };

const toPhrase = async (p: Page) => {
  await p.getByTestId("onboarding-create").tap();
  await protectWallet(p);
  await backUpNow(p);
};

const toLock = async (p: Page) => {
  await fromMore(p, "lock");
  await p.getByTestId("lock-screen").waitFor();
};

const CORE_SHOTS: Shot[] = [
  { name: "01-welcome", scenario: "no-wallet", go: async (p) => void (await p.getByTestId("onboarding-welcome").waitFor()) },
  {
    name: "02-create-passphrase",
    scenario: "no-wallet",
    go: async (p) => {
      await p.getByTestId("onboarding-create").tap();
      await p.getByTestId("onboarding-choosePassphrase").waitFor();
    },
  },
  {
    name: "03-phrase",
    scenario: "no-wallet",
    go: toPhrase,
  },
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
      await p.getByTestId("onboarding").locator("textarea, input").first().waitFor();
    },
  },
  {
    name: "06-restore-typing",
    scenario: "no-wallet",
    go: async (p) => {
      await p.getByTestId("onboarding-restore").tap();
      const field = p.getByTestId("onboarding").locator("textarea, input").first();
      await field.fill("abandon ability ab");
    },
  },
  {
    name: "08-lock",
    extra: "&unlock=passphrase",
    go: toLock,
  },
  {
    name: "09-lock-biometrics",
    extra: "&unlock=biometric&prompt=cancel",
    go: toLock,
  },
  { name: "11-home", go: async (p) => void (await p.getByTestId("hero").waitFor()) },
  { name: "11b-home-attention", scenario: "dropped-several", go: async (p) => void (await p.getByTestId("hero").waitFor()) },
  { name: "11c-home-unfinished", scenario: "two-step-ready", go: async (p) => void (await p.getByTestId("hero").waitFor()) },
  {
    name: "12-home-hidden",
    go: async (p) => {
      await p.getByTestId("hero").waitFor();
      await p.getByTestId("compact-discreet").tap();
    },
  },
  {
    name: "13-home-scrolled",
    go: async (p) => {
      await p.getByTestId("hero").waitFor();
      await p.getByTestId("page-home").evaluate((el) => el.scrollTo(0, el.scrollHeight));
    },
  },
  {
    name: "14-wallet-menu",
    // The switcher is there only with two wallets or more.
    scenario: "two-wallets",
    go: async (p) => {
      await p.getByTestId("toolbar-wallet-picker").tap();
      await p.getByTestId("toolbar-wallet-menu").waitFor();
    },
  },
  { name: "15-activity", go: openActivity },
  {
    name: "16-activity-filter-sheet",
    go: async (p) => {
      await openActivity(p);
      await p.getByTestId("tx-filter-open").tap();
      await p.getByTestId("tx-filter-type-received").check();
      await p.getByTestId("tx-filter-sheet").waitFor();
    },
  },
  {
    name: "17-activity-filtered",
    go: async (p) => {
      await openActivity(p);
      await p.getByTestId("tx-filter-open").tap();
      await p.getByTestId("tx-filter-type-received").check();
      await p.getByTestId("tx-filter-date-thisYear").check();
      await p.getByTestId("tx-filter-done").tap();
    },
  },
  {
    name: "18-activity-scrolled",
    go: async (p) => {
      await openActivity(p);
      await p.getByTestId("page-activity").evaluate((el) => el.scrollTo(0, 520));
    },
  },
  {
    name: "19-activity-export",
    go: async (p) => {
      await openActivity(p);
      await p.getByTestId("tx-export-open").tap();
      await p.getByTestId("tx-export-sheet").waitFor();
    },
  },
  {
    name: "20-tx-detail",
    go: async (p) => {
      await openActivity(p);
      await p.locator("[data-txid]").first().tap();
      await p.getByTestId("tx-detail-facts").waitFor();
    },
  },
  {
    name: "21-tx-detail-sent",
    go: async (p) => {
      await openActivity(p);
      await p.getByTestId("tx-filter-open").tap();
      await p.getByTestId("tx-filter-type-sent").check();
      await p.getByTestId("tx-filter-done").tap();
      await p.locator("[data-txid]").first().tap();
      await p.getByTestId("tx-detail-facts").waitFor();
    },
  },
];

for (const theme of THEMES as Theme[]) {
  test.describe(theme, () => {
    for (const shot of CORE_SHOTS.filter((s) => !ONLY || ONLY.split(",").some((o) => s.name.includes(o)))) {
      test(shot.name, async ({ page }, info) => {
        await openPhone(page, shot.scenario ?? "funded", theme, shot.extra ?? "");
        await shot.go(page);
        await settle(page);
        if (OUT && info.project.name === (process.env.DW_SHOT_PROJECT ?? "iphone-webkit")) {
          const dir = join(OUT, theme);
          mkdirSync(dir, { recursive: true });
          await page.screenshot({ path: join(dir, `${shot.name}.png`) });
        }
      });
    }
  });
}
