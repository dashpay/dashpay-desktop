import { appendFileSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page } from "./base";
import { fixtureUrl, sendFromDash } from "../helpers";
import { confirmSend, openPhone as openIos, settle } from "./phone";

// The money screens' design shots: DW_DM_SHOTS=<dir> writes <dir>/{light,dark}/NN-name.png from
// iphone-webkit (390 × 844), <dir>/360/NN-name.png from android-chromium (360 × 740) and
// <dir>/inset{,-dark}/NN-name.png from iphone-webkit in an iPhone frame (402 × 874, safe areas 62 / 34).
// DW_DM_BEFORE=1 walks the same states on an earlier build, skipping what it does not have.
// Without DW_DM_SHOTS the spec only walks the states.

const OUT = process.env.DW_DM_SHOTS;
const BEFORE = !!process.env.DW_DM_BEFORE;
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";

type Frame = "plain" | "inset";

async function phoneApis(page: Page, clip = "", frame: Frame = "plain") {
  await page.addInitScript(
    ([text, inset]) => {
      const w = window as unknown as { __clip: string; __shared: unknown[] };
      w.__clip = text;
      w.__shared = [];
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: { readText: async () => w.__clip, writeText: async (t: string) => void (w.__clip = t) },
      });
      navigator.share = async (data) => void w.__shared.push(data);
      if (inset) {
        const set = () => {
          document.documentElement?.style.setProperty("--native-safe-top", "62px");
          document.documentElement?.style.setProperty("--native-safe-bottom", "34px");
        };
        document.addEventListener("DOMContentLoaded", set);
        set();
      }
    },
    [clip, frame === "inset"] as const,
  );
}

/** The OS the fixture plays: the 360 × 740 shots are Android's. */
let os: "ios" | "android" = "ios";

async function openPhone(page: Page, scenario: string, theme: "light" | "dark") {
  if (os === "ios") return openIos(page, scenario, theme);
  await page.goto(fixtureUrl(scenario, theme, "&device=android"));
  await expect(page.locator("html")).toHaveAttribute("data-layout", "compact");
  await page.locator('[data-testid="compact-topbar"], [data-testid="lock-screen"]').first().waitFor();
}

async function key(page: Page, keys: string) {
  for (const k of keys) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

async function openMoney(page: Page, theme: "light" | "dark", frame: Frame, scenario: string, clip = "") {
  await phoneApis(page, clip, frame);
  await openPhone(page, scenario, theme);
  await page.getByTestId("tab-money").tap();
}

async function openSend(page: Page, theme: "light" | "dark", frame: Frame, clip = "") {
  await openMoney(page, theme, frame, "fiat-testnet-dashpay", clip);
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").waitFor();
}

/** A recipient set and the keypad up. */
async function toAmount(page: Page) {
  await page.getByTestId("pay-address").fill(ADDRESS);
  await sendFromDash(page);
  if (!(await page.getByTestId("amount-keypad").isVisible())) await page.getByTestId("pay-amount").tap();
  await expect(page.getByTestId("amount-keypad")).toBeVisible();
}

async function filled(page: Page) {
  await toAmount(page);
  await key(page, "0.25");
  await page.getByTestId("pay-fee-line").waitFor();
}

async function openReceive(page: Page, theme: "light" | "dark", frame: Frame, scenario = "fiat-testnet-dash-only") {
  await openMoney(page, theme, frame, scenario);
  await page.getByTestId("money-receive").tap();
  await page.getByTestId("receive-qr").waitFor();
}

/** The first transaction in Activity whose row matches `amount`, its details open. */
async function openTx(page: Page, theme: "light" | "dark", frame: Frame, amount: RegExp) {
  await phoneApis(page, "", frame);
  await openPhone(page, "fiat-testnet", theme);
  await page.getByTestId("tab-activity").tap();
  await page.getByTestId("tx-list").waitFor();
  await page.locator("button.tx-row[data-txid]").filter({ hasText: amount }).first().tap();
  await page.getByTestId("tx-detail-facts").waitFor();
}

async function pay(page: Page, duffs: number) {
  const to = (await page.getByTestId("receive-address").textContent())!.replace(/\s/g, "");
  await page.evaluate(`window.__dwFixture.receivePayment(${duffs}, undefined, ${JSON.stringify(to)}, "live")`);
}

type Shot = { name: string; go: (page: Page, theme: "light" | "dark", frame: Frame) => Promise<void> };

const SHOTS: Shot[] = [
  { name: "01-receive", go: (p, theme, frame) => openReceive(p, theme, frame) },
  {
    name: "02-receive-received",
    go: async (p, theme, frame) => {
      await openReceive(p, theme, frame);
      await p.evaluateHandle(() => (window as unknown as { __dwFixture: { hold(c: string): () => void } }).__dwFixture.hold("current_receive_address"));
      await pay(p, 150_000_000);
      await p.getByTestId(BEFORE ? "receive-received" : "receive-moment").waitFor();
      await p.waitForTimeout(400);
    },
  },
  {
    name: "03-receive-after-payment",
    go: async (p, theme, frame) => {
      await openReceive(p, theme, frame);
      const before = await p.getByTestId("receive-address").textContent();
      await pay(p, 150_000_000);
      await expect(p.getByTestId("receive-address")).not.toHaveText(before!, { timeout: 15_000 });
      await p.waitForTimeout(500);
    },
  },
  { name: "04-receive-kinds", go: (p, theme, frame) => openReceive(p, theme, frame, "fiat-testnet-dashpay") },
  {
    name: "05-receive-shielded",
    go: async (p, theme, frame) => {
      await openReceive(p, theme, frame, "fiat-testnet-dashpay");
      const open = p.getByTestId("shielded-receive-open");
      if (!(await open.isVisible())) await p.getByTestId("receive-kind-more").tap();
      await open.tap();
      await p.getByTestId("shielded-receive-qr").waitFor();
    },
  },
  {
    name: "06-request-amount",
    go: async (p, theme, frame) => {
      await openReceive(p, theme, frame);
      await p.getByTestId("request-fold").tap();
      await p.getByTestId("request-amount").tap();
      await expect(p.getByTestId("amount-keypad")).toBeVisible();
      await key(p, "1.5");
      // The other currency once the amount is read.
      if (!BEFORE) await expect(p.getByTestId("request-amount-other")).toBeVisible();
    },
  },
  {
    name: "07-request-qr",
    go: async (p, theme, frame) => {
      await openReceive(p, theme, frame);
      await p.getByTestId("request-fold").tap();
      await p.getByTestId("request-amount").tap();
      await key(p, "1.5");
      await p.getByTestId("request-create").tap();
      await p.getByTestId("request-qr").waitFor();
    },
  },
  {
    name: "08-requests-list",
    go: async (p, theme, frame) => {
      await openReceive(p, theme, frame);
      for (const amount of ["1.5", "0.2"]) {
        await p.getByTestId("request-fold").tap();
        await p.getByTestId("request-amount").tap();
        await key(p, amount);
        await p.getByTestId("request-create").tap();
        await p.getByTestId("request-qr").waitFor();
        await p.goBack();
        await expect(p.getByTestId("request-sheet")).toHaveCount(0);
      }
      await p.getByTestId("requests").scrollIntoViewIfNeeded();
    },
  },
  {
    name: "09-receive-empty-requests",
    go: async (p, theme, frame) => {
      await openReceive(p, theme, frame);
      await p.locator("main").first().evaluate((m) => m.scrollTo(0, m.scrollHeight));
    },
  },
  { name: "10-receive-syncing", go: (p, theme, frame) => openReceive(p, theme, frame, "catching-up-payment") },
  { name: "20-send", go: (p, theme, frame) => openSend(p, theme, frame) },
  { name: "21-send-clipboard", go: (p, theme, frame) => openSend(p, theme, frame, ADDRESS) },
  {
    name: "22-send-search",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await p.getByTestId("pay-address").fill("bo");
      await p.waitForTimeout(800);
    },
  },
  {
    name: "23-send-amount",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await toAmount(p);
    },
  },
  { name: "24-send-filled", go: async (p, theme, frame) => { await openSend(p, theme, frame); await filled(p); } },
  {
    name: "25-send-too-much",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await p.getByTestId("pay-address").fill(ADDRESS);
      if (!(await p.getByTestId("amount-keypad").isVisible())) await p.getByTestId("pay-amount").tap();
      await key(p, "9000");
      await p.waitForTimeout(800);
    },
  },
  {
    name: "26-send-from-sheet",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await p.getByTestId("pay-from-fold").tap();
      await p.getByTestId("pay-from-fold-sheet").waitFor();
    },
  },
  {
    name: "27-send-options",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await p.getByTestId("pay-options-fold").tap();
      await p.getByTestId("pay-options-fold-sheet").waitFor();
    },
  },
  {
    name: "27a-advanced",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await p.getByTestId("pay-address").fill(ADDRESS);
      await p.getByTestId("pay-options-fold").tap();
      await p.getByTestId("pay-more-options-toggle").tap();
      if (!BEFORE) await p.getByTestId("fee-row").waitFor();
      await settle(p);
    },
  },
  {
    name: "27b-fee-sheet",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await p.getByTestId("pay-address").fill(ADDRESS);
      await p.getByTestId("pay-options-fold").tap();
      await p.getByTestId("pay-more-options-toggle").tap();
      if (BEFORE) {
        await p.getByTestId("fee-custom").check();
        return;
      }
      await p.getByTestId("fee-row").tap();
      await p.getByTestId("fee-custom").check();
      await p.getByTestId("fee-rate").fill("0.0001");
      await p.waitForTimeout(600);
    },
  },
  {
    name: "27c-coins-sheet",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await p.getByTestId("pay-address").fill(ADDRESS);
      await p.getByTestId("pay-options-fold").tap();
      await p.getByTestId("pay-more-options-toggle").tap();
      if (BEFORE) await p.getByTestId("coin-choice-selected").check();
      else {
        await p.getByTestId("coin-choice-row").tap();
        await p.getByTestId("coin-choice-selected").tap();
      }
      await p.getByTestId("coin-table").locator("input[type=checkbox]").first().check();
      await p.waitForTimeout(500);
    },
  },
  {
    name: "28-review",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await filled(p);
      await p.getByTestId("pay-continue").tap();
      await p.getByTestId("pay-confirm-total").waitFor();
    },
  },
  {
    name: "29-sent",
    go: async (p, theme, frame) => {
      await openSend(p, theme, frame);
      await filled(p);
      await p.getByTestId("pay-continue").tap();
      await confirmSend(p);
      await p.getByTestId("pay-result-sent").waitFor();
    },
  },
  {
    name: "30-scan",
    go: async (p, theme, frame) => {
      await openMoney(p, theme, frame, "fiat-testnet");
      await p.getByTestId("money-scan").tap();
      await p.getByTestId("scan-screen").waitFor();
      await p.waitForTimeout(600);
    },
  },
  {
    name: "31-scan-bad-code",
    go: async (p, theme, frame) => {
      await openMoney(p, theme, frame, "fiat-testnet", "hello there");
      await p.getByTestId("money-scan").tap();
      await p.getByTestId("scan-screen-paste").tap();
      await expect(p.getByTestId("scan-screen-status")).toHaveAttribute("role", "alert");
    },
  },
  {
    name: "40-transfer",
    go: async (p, theme, frame) => {
      await openMoney(p, theme, frame, "fiat-testnet");
      await p.getByTestId("money-transfer").tap();
      await p.getByTestId("transfer-sheet").waitFor();
    },
  },
  {
    name: "41-transfer-amount",
    go: async (p, theme, frame) => {
      await openMoney(p, theme, frame, "fiat-testnet");
      await p.getByTestId("money-transfer").tap();
      await p.getByTestId("transfer-amount").tap();
      await key(p, "0.5");
      await p.waitForTimeout(600);
    },
  },
  {
    name: "42-transfer-from-open",
    go: async (p, theme, frame) => {
      await openMoney(p, theme, frame, "fiat-testnet");
      await p.getByTestId("money-transfer").tap();
      await p.getByTestId("transfer-amount").waitFor();
      await p.getByTestId("transfer-from").tap();
      if (!BEFORE) await p.getByTestId("transfer-picker").waitFor();
      await p.waitForTimeout(300);
    },
  },
  {
    name: "43-transfer-to-open",
    go: async (p, theme, frame) => {
      await openMoney(p, theme, frame, "fiat-testnet");
      await p.getByTestId("money-transfer").tap();
      await p.getByTestId("transfer-amount").waitFor();
      await p.getByTestId("transfer-to").tap();
      if (!BEFORE) await p.getByTestId("transfer-picker").waitFor();
      await p.waitForTimeout(300);
    },
  },
  { name: "50-tx-received", go: (p, theme, frame) => openTx(p, theme, frame, /\+\s?\d/) },
  { name: "51-tx-sent", go: (p, theme, frame) => openTx(p, theme, frame, /[-−]\s?\d/) },
];

const only = process.env.DW_DM_ONLY ? new RegExp(process.env.DW_DM_ONLY) : null;

for (const shot of SHOTS)
  for (const variant of ["light", "dark", "inset", "inset-dark"] as const)
    test(`${shot.name} ${variant}`, async ({ page }, info) => {
      test.setTimeout(120_000);
      const project = info.project.name;
      if (only && !only.test(shot.name)) test.skip();
      if (project === "iphone-chromium" || (project === "android-chromium" && variant !== "light")) test.skip();
      const frame: Frame = variant.startsWith("inset") && project === "iphone-webkit" ? "inset" : "plain";
      os = project === "android-chromium" ? "android" : "ios";
      if (frame === "inset") await page.setViewportSize({ width: 402, height: 874 });
      await shot.go(page, variant.endsWith("dark") ? "dark" : "light", frame);
      await settle(page);
      // DW_DM_WORDS=<file>: the words a person sees on the screen (390 × 844, light), one JSON line per state.
      if (process.env.DW_DM_WORDS && project === "iphone-webkit" && variant === "light") {
        const text = await page.evaluate(() => {
          const out: string[] = [];
          const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
          for (let n = walk.nextNode(); n; n = walk.nextNode()) {
            const el = n.parentElement;
            if (!el || !n.textContent?.trim() || el.closest("[aria-hidden='true'] svg, script, style")) continue;
            const cs = getComputedStyle(el);
            if (cs.visibility === "hidden" || cs.opacity === "0" || cs.color === "rgba(0, 0, 0, 0)" || parseFloat(cs.fontSize) === 0) continue;
            const range = document.createRange();
            range.selectNodeContents(n);
            const r = range.getBoundingClientRect();
            if (r.width <= 1 || r.height <= 1 || r.bottom <= 0 || r.top >= innerHeight || r.right <= 0 || r.left >= innerWidth) continue;
            if (el.closest("[inert]") && !el.closest('[aria-modal="true"]')) continue;
            // A screen reader's text (a 1 px clipped box, or clipped by an ancestor) is not seen.
            let clipped = false;
            for (let a: Element | null = el; a && !clipped; a = a.parentElement) {
              const st = getComputedStyle(a);
              if (st.display === "contents") continue;
              const b = a.getBoundingClientRect();
              clipped = (b.width <= 1 && b.height <= 1) || st.clipPath === "inset(50%)" || (st.overflow === "hidden" && (r.right > b.right + 1 || r.left < b.left - 1) && b.width < 2);
            }
            if (clipped) continue;
            // Covered by a layer above it (a sheet, the scanner): not seen.
            const x = Math.min(Math.max(r.left + r.width / 2, 0), innerWidth - 1);
            const y = Math.min(Math.max(r.top + r.height / 2, 0), innerHeight - 1);
            const hits = document.elementsFromPoint(x, y);
            const at = hits.findIndex((h) => h === el || el.contains(h) || h.contains(el));
            const over = (at < 0 ? hits : hits.slice(0, at)).some((h) => !h.contains(el) && getComputedStyle(h).backgroundColor !== "rgba(0, 0, 0, 0)");
            if (over) continue;
            out.push(n.textContent.trim());
          }
          return out.join(" ");
        });
        appendFileSync(process.env.DW_DM_WORDS, `${JSON.stringify({ name: shot.name, words: text.split(/\s+/).filter(Boolean).length, text })}\n`);
      }
      if (!OUT) return;
      const dir = join(OUT, project === "android-chromium" ? "360" : variant);
      mkdirSync(dir, { recursive: true });
      await page.screenshot({ path: join(dir, `${shot.name}.png`), animations: "disabled", caret: "hide" });
    });

