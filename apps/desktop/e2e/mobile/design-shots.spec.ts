import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { fixtureUrl, type Theme } from "../helpers";
import { backUpNow, fromMore, openShortcutEditor, protectWallet, settle, tab } from "./phone";

// The phone shell, Home, Activity and the shared primitives in every state they show, written as
// PNGs for design review: DW_DESIGN_SHOTS=<dir> writes <dir>/<variant>/NN-name.png. `inset` and
// `inset-dark` are an iPhone 17 frame (402×874) with its safe areas (top 62, bottom 34) through the
// fixture's `&safeTop=&safeBottom=` switch, `android` and `android-dark` a Pixel frame (360×800,
// top 38, bottom 22), each with a drawn status bar and home indicator, the size the official
// wallets' screenshots are compared at; `se` an iPhone SE (375×667, top 20, no home indicator);
// `640` a small Android phone (360×640).
// DW_SHOT_VARIANTS=a,b shoots only those. Without
// DW_DESIGN_SHOTS the spec walks the light set.

const OUT = process.env.DW_DESIGN_SHOTS;

type Variant = { dir: string; theme: Theme; width: number; height: number; extra: string; frame?: "ios" | "android" };
const LIGHT: Variant = { dir: "light", theme: "light", width: 390, height: 844, extra: "&device=ios" };
const INSET: Variant = { dir: "inset", theme: "light", width: 402, height: 874, extra: "&device=ios&safeTop=62&safeBottom=34", frame: "ios" };
const ANDROID: Variant = { dir: "android", theme: "light", width: 360, height: 800, extra: "&device=android&safeTop=38&safeBottom=22", frame: "android" };
const ALL: Variant[] = [
  LIGHT,
  { ...LIGHT, dir: "dark", theme: "dark" },
  { dir: "360", theme: "light", width: 360, height: 740, extra: "&device=android&safeBottom=16" },
  INSET,
  { ...INSET, dir: "inset-dark", theme: "dark" },
  ANDROID,
  { ...ANDROID, dir: "android-dark", theme: "dark" },
  { dir: "se", theme: "light", width: 375, height: 667, extra: "&device=ios&safeTop=20" },
  { dir: "640", theme: "light", width: 360, height: 640, extra: "&device=android&safeTop=24&safeBottom=16" },
];
const VARIANTS: Variant[] = OUT ? ALL.filter((v) => !process.env.DW_SHOT_VARIANTS || process.env.DW_SHOT_VARIANTS.split(",").includes(v.dir)) : [LIGHT];

/** `instant`: shoot as soon as `go` returns (a toast leaves after 1.5 s). */
type Shot = { name: string; scenario?: string; extra?: string; instant?: boolean; go: (page: Page) => Promise<void> };

const home = async (p: Page) => void (await p.getByTestId("hero").waitFor());
const toPhrase = async (p: Page) => {
  await p.getByTestId("onboarding-create").tap();
  await protectWallet(p);
  await backUpNow(p);
};

const SHOTS: Shot[] = [
  { name: "01-home-new-syncing", scenario: "empty-syncing", go: home },
  { name: "02-home-empty", scenario: "empty", go: home },
  { name: "03-home-funded", scenario: "fiat", go: home },
  { name: "04-home-testnet", scenario: "funded", go: home },
  { name: "05-home-dashpay", scenario: "dashpay-registered", go: home },
  {
    name: "06-home-hidden",
    scenario: "fiat",
    go: async (p) => {
      await home(p);
      await p.getByTestId("compact-discreet").tap();
    },
  },
  { name: "07-home-attention", scenario: "dropped-several", go: home },
  { name: "08-home-stopped", scenario: "wallet-behind-stopped", go: home },
  {
    name: "09-home-scrolled",
    scenario: "fiat",
    go: async (p) => {
      await home(p);
      await p.getByTestId("page-home").evaluate((el) => el.scrollTo(0, el.scrollHeight));
    },
  },
  { name: "10-activity", scenario: "fiat", go: async (p) => void (await tab(p, "activity"), await p.getByTestId("tx-list").waitFor()) },
  { name: "11-activity-empty", scenario: "empty", go: async (p) => void (await tab(p, "activity"), await p.waitForTimeout(500)) },
  { name: "12-activity-syncing", scenario: "empty-syncing", go: async (p) => void (await tab(p, "activity"), await p.waitForTimeout(500)) },
  {
    name: "13-money-sheet",
    scenario: "fiat",
    go: async (p) => {
      await p.getByTestId("tab-money").tap();
      await p.getByTestId("money-sheet").waitFor();
    },
  },
  { name: "14-tab-join", scenario: "dashpay-no-identity", go: async (p) => void (await tab(p, "contacts"), await p.getByTestId("page-joinDashPay").waitFor()) },
  { name: "15-tab-contacts", scenario: "dashpay-registered", go: async (p) => void (await tab(p, "contacts"), await p.getByTestId("contact-row").first().waitFor()) },
  {
    name: "16-contact",
    scenario: "dashpay-registered",
    go: async (p) => {
      await tab(p, "contacts");
      await p.getByTestId("contact-row").first().tap();
      await p.locator("#contact-detail-name").waitFor();
    },
  },
  { name: "17-more", scenario: "dashpay-registered", go: async (p) => void (await tab(p, "more"), await p.getByTestId("page-more").waitFor()) },
  {
    name: "18-settings-general",
    scenario: "fiat",
    go: async (p) => {
      await fromMore(p, "settings-general");
      await p.getByTestId("page-settings").waitFor();
    },
  },
  { name: "19-wallet-switcher", scenario: "two-wallets", go: home },
  {
    name: "20-wallet-switcher-open",
    scenario: "two-wallets",
    go: async (p) => {
      await home(p);
      await p.getByTestId("toolbar-wallet-picker").tap();
      await p.getByTestId("toolbar-wallet-menu").waitFor();
    },
  },
  {
    name: "21-notifications",
    scenario: "dashpay-registered",
    go: async (p) => {
      await p.getByTestId("compact-bell").tap();
      await p.getByTestId("page-notifications").waitFor();
    },
  },
  {
    name: "22-send",
    scenario: "fiat",
    go: async (p) => {
      await p.getByTestId("shortcut-send").tap();
      await p.getByTestId("pay-amount").waitFor();
    },
  },
  {
    name: "23-receive",
    scenario: "fiat",
    go: async (p) => {
      await p.getByTestId("shortcut-receive").tap();
      await expect(p.getByTestId("receive-qr")).toBeVisible();
    },
  },
  {
    name: "24-toast",
    scenario: "fiat",
    instant: true,
    // Copying the address says so on its line (D-17): a payment arriving is the toast here.
    go: async (p) => {
      await p.getByTestId("hero").waitFor();
      await p.evaluate(() => window.__dwFixture!.receivePayment(150_000_000));
      await p.getByTestId("toast").first().waitFor();
    },
  },
  {
    name: "25-tx-detail",
    scenario: "fiat",
    go: async (p) => {
      await home(p);
      await p.locator("[data-txid]").first().tap();
      await p.getByTestId("tx-detail-facts").waitFor();
    },
  },
  {
    name: "26-balance-sheet",
    scenario: "fiat",
    go: async (p) => {
      await home(p);
      await p.getByTestId("breakdown-core").tap();
      await p.getByTestId("balance-info-sheet").waitFor();
    },
  },
  {
    name: "27-security",
    scenario: "fiat",
    go: async (p) => {
      await fromMore(p, "settings-security");
      await p.getByTestId("page-settings").waitFor();
    },
  },
  {
    name: "28-shortcut-editor",
    scenario: "fiat",
    go: async (p) => {
      await home(p);
      await openShortcutEditor(p);
      await p.getByTestId("shortcut-editor").waitFor();
    },
  },
  { name: "29-welcome", scenario: "no-wallet", go: async (p) => void (await p.getByTestId("onboarding-welcome").waitFor()) },
  {
    name: "30-protect",
    scenario: "no-wallet",
    go: async (p) => {
      await p.getByTestId("onboarding-create").tap();
      await p.getByTestId("onboarding-pin-keys").waitFor();
    },
  },
  {
    name: "31-lock",
    scenario: "locked",
    go: async (p) => void (await p.getByTestId("lock-screen").waitFor()),
  },
  { name: "32-phrase", scenario: "no-wallet", go: toPhrase },
  {
    name: "33-verify",
    scenario: "no-wallet",
    go: async (p) => {
      await toPhrase(p);
      await p.getByTestId("onboarding-written-down").check();
      await p.getByTestId("onboarding-phrase-continue").tap();
      await p.getByTestId("onboarding-verifyPhrase").waitFor();
    },
  },
  { name: "34-restore", scenario: "no-wallet", go: async (p) => void (await p.getByTestId("onboarding-restore").tap(), await p.getByTestId("restore-input").waitFor()) },
  { name: "35-more-join", scenario: "fiat", go: async (p) => void (await tab(p, "more"), await p.getByTestId("page-more").waitFor()) },
  { name: "36-lock-passphrase", scenario: "fiat", extra: "&unlock=passphrase", go: async (p) => void (await fromMore(p, "lock"), await p.getByTestId("lock-field").waitFor()) },
  {
    name: "38-spend-buy",
    scenario: "funded",
    extra: "&network=mainnet",
    go: async (p) => void (await fromMore(p, "explore-spend"), await p.getByTestId("page-explore").waitFor(), await p.waitForTimeout(600)),
  },
  { name: "39-home-shielded-sync", scenario: "shielded-scanning", go: home },
  {
    name: "40-money-sheet-gifts",
    scenario: "funded",
    extra: "&network=mainnet&giftCards=on",
    go: async (p) => void (await p.getByTestId("tab-money").tap(), await p.getByTestId("money-sheet").waitFor()),
  },
  {
    name: "41-shortcut-picker",
    scenario: "funded",
    extra: "&network=mainnet&giftCards=on",
    go: async (p) => {
      await home(p);
      await openShortcutEditor(p);
      await p.getByTestId("shortcut-editor").waitFor();
      await p.getByTestId("shortcut-editor").evaluate((sheet) => sheet.querySelectorAll<HTMLElement>("*").forEach((e) => e.scrollHeight > e.clientHeight + 4 && (e.scrollTop = e.scrollHeight)));
      await p.waitForTimeout(300);
    },
  },
  { name: "42-home-pending", scenario: "home-pending-shield", go: home },
  { name: "43-home-attention", scenario: "home-pending-failed", go: async (p) => void (await home(p), await p.getByTestId("pending-failed").waitFor()) },
  { name: "44-home-mixing", scenario: "coinjoin-resume", extra: "&coinjoin=on", go: home },
  { name: "37-lock-cancelled", scenario: "funded", extra: "&prompt=cancel", go: async (p) => void (await fromMore(p, "lock"), await p.getByTestId("lock-pin-keys").waitFor()) },
];

/** A phone's status bar and home indicator over the framed shots (the shell draws none in a
 * browser), in the colour the page under it asks for: white on Home's band or in the dark theme,
 * black otherwise. */
async function statusBar(page: Page, theme: Theme, frame: "ios" | "android") {
  await page.evaluate(([dark, os]) => {
    const hero = !!document.querySelector('.compact-topbar[data-hero]') && !document.querySelector('.sheet, .wallet-menu');
    const ink = hero || dark ? "#fff" : "#000";
    const bar = document.createElement("div");
    bar.setAttribute("aria-hidden", "true");
    bar.style.cssText = `position:fixed;inset:0 0 auto;height:54px;z-index:99999;pointer-events:none;display:flex;align-items:center;justify-content:space-between;padding:6px 34px 0 50px;box-sizing:border-box;color:${ink};font:600 17px/1 -apple-system,Inter,sans-serif`;
    if (os === "android") {
      bar.style.height = "38px";
      bar.style.padding = "2px 22px 0 22px";
      bar.style.font = "500 14px/1 Roboto,Inter,sans-serif";
    }
    const indicator = document.createElement("div");
    indicator.setAttribute("aria-hidden", "true");
    const inkBottom = dark ? "#fff" : "#000";
    indicator.style.cssText = `position:fixed;left:50%;bottom:8px;width:${os === "ios" ? 140 : 108}px;height:${os === "ios" ? 5 : 4}px;border-radius:3px;transform:translateX(-50%);z-index:99999;pointer-events:none;background:${inkBottom};opacity:.85`;
    document.body.append(indicator);
    bar.innerHTML = `<span>${os === "ios" ? "9:41" : "8:21"}</span><svg width="78" height="13" viewBox="0 0 78 13" fill="${ink}"><rect x="0" y="8" width="3" height="4" rx="1"/><rect x="5" y="6" width="3" height="6" rx="1"/><rect x="10" y="3.5" width="3" height="8.5" rx="1"/><rect x="15" y="1" width="3" height="11" rx="1"/><path d="M30 3.2a8.6 8.6 0 0 1 11.6 0l-1.3 1.4a6.7 6.7 0 0 0-9 0ZM32.6 6a4.9 4.9 0 0 1 6.4 0l-1.3 1.4a3 3 0 0 0-3.8 0ZM35.8 11.6l-1.7-1.8a2.4 2.4 0 0 1 3.4 0Z"/><rect x="50" y="0.5" width="24" height="12" rx="3.5" fill="none" stroke="${ink}" stroke-opacity=".4"/><rect x="52" y="2.5" width="18" height="8" rx="2"/><rect x="75" y="4.5" width="1.6" height="4" rx=".8" fill-opacity=".4"/></svg>`;
    document.body.append(bar);
  }, [theme === "dark", frame] as const);
}

for (const v of VARIANTS) {
  test.describe(v.dir, () => {
    test.use({ viewport: { width: v.width, height: v.height } });
    for (const shot of SHOTS) {
      test(shot.name, async ({ page }, info) => {
        test.skip(!!OUT && info.project.name !== (process.env.DW_SHOT_PROJECT ?? "iphone-webkit"), "one project takes the shots");
        await page.goto(fixtureUrl(shot.scenario ?? "funded", v.theme, v.extra + (shot.extra ?? "")));
        // A base revision without the inset switch gets the same insets the way the shell sets them.
        if (process.env.DW_INJECT_INSETS) {
          const top = /safeTop=(\d+)/.exec(v.extra)?.[1];
          const bottom = /safeBottom=(\d+)/.exec(v.extra)?.[1];
          await page.evaluate(([t, b]) => {
            if (t) document.documentElement.style.setProperty("--native-safe-top", `${t}px`);
            if (b) document.documentElement.style.setProperty("--native-safe-bottom", `${b}px`);
          }, [top, bottom]);
        }
        await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
        await page.locator('[data-testid="compact-topbar"], [data-testid="onboarding"], [data-testid="lock-screen"]').first().waitFor();
        await shot.go(page);
        if (shot.instant) await page.waitForTimeout(260);
        else {
          await settle(page);
          await page.waitForTimeout(150);
        }
        if (OUT) {
          if (v.frame) await statusBar(page, v.theme, v.frame);
          const dir = join(OUT, v.dir);
          mkdirSync(dir, { recursive: true });
          await page.screenshot({ path: join(dir, `${shot.name}.png`) });
        }
      });
    }
  });
}
