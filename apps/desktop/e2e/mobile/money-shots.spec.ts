import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { confirmSend, openPhone, settle } from "./phone";
import { sendFromDash } from "../helpers";

// The money flows' review shots (W4), with fiat on Testnet at Mainnet's price: DW_W4_SHOTS=<dir>
// writes <dir>/{light,dark}/NN-name.png from iphone-webkit (390 × 844) and <dir>/360/NN-name.png
// from android-chromium (360 × 740). DW_W4_BEFORE=1 walks the same states on the build before them
// (the "before" set, its fixture given the same scenarios), skipping a state it does not have.
// Without DW_W4_SHOTS the spec only walks the states.

const OUT = process.env.DW_W4_SHOTS;
const BEFORE = !!process.env.DW_W4_BEFORE;
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

async function clip(page: Page) {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText: async () => "", writeText: async () => undefined } });
    navigator.share = async () => undefined;
  });
}

async function key(page: Page, keys: string) {
  for (const k of keys) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

async function openSend(page: Page, theme: "light" | "dark") {
  await clip(page);
  await openPhone(page, "fiat-testnet-dashpay", theme);
  await page.getByTestId("tab-money").tap();
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-amount").waitFor();
}

async function filled(page: Page) {
  await page.getByTestId("pay-address").fill(ADDRESS);
  if (!BEFORE) await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
  await key(page, "0.25");
  await page.getByTestId("pay-fee-line").waitFor();
}

type Shot = { name: string; go: (page: Page, theme: "light" | "dark") => Promise<void> };

const SHOTS: Shot[] = [
  { name: "01-home", go: async (p, theme) => { await openPhone(p, "fiat-testnet", theme); await p.getByTestId("hero").waitFor(); } },
  {
    name: "02-home-whole",
    go: async (p, theme) => {
      if (BEFORE) test.skip();
      await openPhone(p, "fiat-testnet", theme);
      await p.getByTestId("breakdown-core").tap();
    },
  },
  { name: "03-home-dash-only", go: async (p, theme) => { await openPhone(p, "fiat-testnet-dash-only", theme); await p.getByTestId("hero").waitFor(); } },
  { name: "04-home-attention", go: async (p, theme) => { await openPhone(p, "dropped-several", theme); await p.getByTestId("dropped-notice").waitFor(); } },
  { name: "05-send", go: async (p, theme) => void (await openSend(p, theme)) },
  {
    name: "06-send-amount",
    go: async (p, theme) => {
      await openSend(p, theme);
      await p.getByTestId("pay-address").fill(ADDRESS);
      if (!BEFORE) await sendFromDash(p);
      await p.getByTestId("pay-amount").tap();
      await expect(p.getByTestId("amount-keypad")).toBeVisible();
    },
  },
  {
    name: "07-send-filled",
    go: async (p, theme) => {
      await openSend(p, theme);
      await filled(p);
    },
  },
  {
    name: "08-send-available",
    go: async (p, theme) => {
      // From shows the balance on a phone now; there is no available line or its ⓘ.
      test.skip();
      await openSend(p, theme);
      await filled(p);
      await p.getByTestId("pay-available-info").tap();
      await p.getByTestId("pay-available-info-sheet").waitFor();
    },
  },
  {
    name: "09-from-sheet",
    go: async (p, theme) => {
      await openSend(p, theme);
      await p.getByTestId("pay-from-fold").tap();
      await p.getByTestId("pay-from-fold-sheet").waitFor();
    },
  },
  {
    name: "10-review",
    go: async (p, theme) => {
      await openSend(p, theme);
      await filled(p);
      await p.getByTestId("pay-continue").tap();
      await p.getByTestId("pay-confirm-total").waitFor();
    },
  },
  {
    name: "11-review-details",
    go: async (p, theme) => {
      if (BEFORE) test.skip();
      await openSend(p, theme);
      await filled(p);
      await p.getByTestId("pay-continue").tap();
      await p.getByTestId("pay-confirm-details").tap();
      await p.getByTestId("pay-confirm-more-facts").waitFor();
      await p.getByTestId("pay-confirm-more-facts").scrollIntoViewIfNeeded();
    },
  },
  {
    name: "12-sent",
    go: async (p, theme) => {
      await openSend(p, theme);
      await filled(p);
      await p.getByTestId("pay-continue").tap();
      await confirmSend(p);
      await p.getByTestId("pay-result-sent").waitFor();
    },
  },
  {
    name: "13-receive",
    go: async (p, theme) => {
      await clip(p);
      await openPhone(p, "fiat-testnet-dash-only", theme);
      await p.getByTestId("shortcut-receive").tap();
      await p.getByTestId("receive-qr").waitFor();
    },
  },
  {
    name: "14-receive-requests",
    go: async (p, theme) => {
      await clip(p);
      await openPhone(p, "fiat-testnet-dash-only", theme);
      await p.getByTestId("shortcut-receive").tap();
      await p.locator("main").first().evaluate((m) => m.scrollTo(0, m.scrollHeight));
    },
  },
  {
    name: "15-transfer",
    go: async (p, theme) => {
      await openPhone(p, "fiat-testnet", theme);
      await p.getByTestId("tab-money").tap();
      await p.getByTestId("money-transfer").tap();
      await p.getByTestId("transfer-amount").tap();
      await key(p, "0.5");
    },
  },
  {
    name: "16-transfer-how",
    go: async (p, theme) => {
      // A phone's Transfer has no intro or ⓘ now: From and To say what moves where.
      test.skip();
      await openPhone(p, "fiat-testnet", theme);
      await p.getByTestId("tab-money").tap();
      await p.getByTestId("money-transfer").tap();
      await p.getByTestId("transfer-how").tap();
      await p.getByTestId("transfer-how-sheet").waitFor();
    },
  },
];

for (const shot of SHOTS)
  for (const theme of ["light", "dark"] as const)
    test(`${shot.name} ${theme}`, async ({ page }, info) => {
      const project = info.project.name;
      if (project === "iphone-chromium" || (project === "android-chromium" && theme === "dark")) test.skip();
      await shot.go(page, theme);
      await settle(page);
      if (!OUT) return;
      const dir = join(OUT, project === "android-chromium" ? "360" : theme);
      mkdirSync(dir, { recursive: true });
      await page.screenshot({ path: join(dir, `${shot.name}.png`), animations: "disabled", caret: "hide" });
    });
