import { appendFileSync } from "node:fs";
import { test, type Page } from "./base";
import { backUpNow, fromMore, openPhone, openShortcutEditor, protectWallet, settle, tab } from "./phone";

// The words each phone screen of the shell shows, for cutting text: DW_WORDS=<file> appends one
// JSON line per state ({ name, words, text }) at 390×844, light. Without it the spec walks them.

const OUT = process.env.DW_WORDS;

type State = { name: string; scenario?: string; extra?: string; go: (page: Page) => Promise<void> };

const home = async (p: Page) => void (await p.getByTestId("hero").waitFor());
const toPhrase = async (p: Page) => {
  await p.getByTestId("onboarding-create").tap();
  await protectWallet(p);
  await backUpNow(p);
};

const STATES: State[] = [
  { name: "home-funded", scenario: "fiat", go: home },
  { name: "home-new-syncing", scenario: "empty-syncing", go: home },
  { name: "home-dashpay", scenario: "dashpay-registered", go: home },
  { name: "home-two-wallets", scenario: "two-wallets", go: home },
  {
    name: "wallet-switcher",
    scenario: "two-wallets",
    go: async (p) => {
      await home(p);
      await p.getByTestId("toolbar-wallet-picker").tap();
      await p.getByTestId("toolbar-wallet-menu").waitFor();
    },
  },
  { name: "money-sheet-gifts", scenario: "funded", extra: "&network=mainnet&giftCards=on", go: async (p) => void (await p.getByTestId("tab-money").tap(), await p.getByTestId("money-sheet").waitFor()) },
  { name: "spend-buy", scenario: "funded", extra: "&network=mainnet", go: async (p) => void (await fromMore(p, "explore-spend"), await p.getByTestId("page-explore").waitFor(), await p.waitForTimeout(600)) },
  { name: "more-mainnet", scenario: "funded", extra: "&network=mainnet", go: async (p) => void (await tab(p, "more"), await p.getByTestId("page-more").waitFor()) },
  { name: "balance-sheet", scenario: "fiat", go: async (p) => void (await p.getByTestId("breakdown-core").tap(), await p.getByTestId("balance-info-sheet").waitFor()) },
  { name: "shortcut-editor", scenario: "fiat", go: async (p) => void (await openShortcutEditor(p)) },
  { name: "money-sheet", scenario: "fiat", go: async (p) => void (await p.getByTestId("tab-money").tap(), await p.getByTestId("money-sheet").waitFor()) },
  { name: "more", scenario: "dashpay-registered", go: async (p) => void (await tab(p, "more"), await p.getByTestId("page-more").waitFor()) },
  { name: "more-join", scenario: "fiat", go: async (p) => void (await tab(p, "more"), await p.getByTestId("page-more").waitFor()) },
  { name: "notifications", scenario: "dashpay-registered", go: async (p) => void (await p.getByTestId("compact-bell").tap(), await p.getByTestId("page-notifications").waitFor()) },
  { name: "lock-device", scenario: "funded", extra: "&prompt=cancel", go: async (p) => void (await fromMore(p, "lock"), await p.getByTestId("lock-screen").waitFor(), await p.waitForTimeout(800)) },
  { name: "lock-passphrase", scenario: "fiat", extra: "&unlock=passphrase", go: async (p) => void (await fromMore(p, "lock"), await p.getByTestId("lock-screen").waitFor()) },
  { name: "welcome", scenario: "no-wallet", go: async (p) => void (await p.getByTestId("onboarding-welcome").waitFor()) },
  { name: "protect", scenario: "no-wallet", go: async (p) => void (await p.getByTestId("onboarding-create").tap(), await p.getByTestId("onboarding-pin-keys").waitFor()) },
  { name: "phrase", scenario: "no-wallet", go: toPhrase },
  {
    name: "verify",
    scenario: "no-wallet",
    go: async (p) => {
      await toPhrase(p);
      await p.getByTestId("onboarding-written-down").check();
      await p.getByTestId("onboarding-phrase-continue").tap();
      await p.getByTestId("onboarding-verifyPhrase").waitFor();
    },
  },
  { name: "restore", scenario: "no-wallet", go: async (p) => void (await p.getByTestId("onboarding-restore").tap(), await p.getByTestId("onboarding").locator("textarea, input").first().waitFor()) },
];

for (const s of STATES) {
  test(s.name, async ({ page }, info) => {
    test.skip(!OUT || info.project.name !== "iphone-chromium", "counts only with DW_WORDS, on one project");
    await openPhone(page, s.scenario ?? "fiat", "light", s.extra ?? "");
    await s.go(page);
    await settle(page);
    if (!OUT) return;
    const text = await page.evaluate(() => {
      const out: string[] = [];
      // What is on top: an open sheet or menu, the lock screen or onboarding; else the page.
      const root = document.querySelector(".sheet, .wallet-menu") ?? document.querySelector(".lock-screen, .onboarding") ?? document.body;
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      for (let n = walker.nextNode(); n; n = walker.nextNode()) {
        const el = n.parentElement;
        const t = n.textContent?.trim();
        if (!el || !t) continue;
        const r = el.getBoundingClientRect();
        const cs = getComputedStyle(el);
        if (r.width <= 1 || r.height <= 1 || cs.visibility === "hidden" || el.closest('[aria-hidden="true"].sr-only, .sr-only')) continue;
        if (el.checkVisibility && !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
        out.push(t);
      }
      return out.join(" | ");
    });
    const words = text.split(/[\s|]+/).filter((w) => /[\p{L}\p{N}]/u.test(w)).length;
    appendFileSync(OUT, `${JSON.stringify({ name: s.name, words, text })}\n`);
  });
}
