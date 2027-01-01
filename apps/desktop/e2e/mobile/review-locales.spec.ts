import { expect, test, type Page } from "./base";
import { authorize, sendFromDash } from "../helpers";
import { grows, measure, type Measured } from "../reviewMeasure";
import { openPhone, settle } from "./phone";

// The payment screens read in one language on a phone, and no translation grows them: in every shipped locale each
// screen (the payment review of an address, a contact, a wallet, several recipients and a merchant's request; the
// Shielded route's review; an unfinished payment; a payment's results) is measured against English on the same
// screen, size and text size. No row is taller, no label or value takes more lines, no figure or address is drawn
// smaller or shorter, the sheet is no taller and its buttons stand no lower than English's, each on one line.

const LANGS = ["es", "pt-BR", "de", "fr", "it", "pl", "uk", "ru", "tr", "zh-Hans", "ja", "ko", "ar"];
const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SECOND = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const os = (name: string) => (name.startsWith("android") ? "android" : "ios");
const key = (k: string) => `amount-key-${k === "." ? "point" : k}`;

async function typeAmount(page: Page, amount: string) {
  // One tap, as a user aims it: nothing moves under it as the recipient is read.
  await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  await expect(page.getByTestId(key("0")), "the keypad opens on one tap of the amount").toBeVisible();
  for (const k of amount) await page.getByTestId(key(k)).tap();
}

async function closeOptionSheets(page: Page) {
  for (let i = 0; i < 3; i++) {
    const close = page.locator('.sheet:not(:has([data-testid="pay-amount"])) .sheet-close').last();
    if (await close.count()) await close.tap().catch(() => undefined);
    await settle(page);
  }
}

async function sendForm(page: Page) {
  // A busy browser can stand still halfway through a sheet's slide: a tap aimed then lands beside its row.
  await page.getByTestId("tab-money").tap();
  await settle(page);
  await page.getByTestId("money-send").tap();
  await page.getByTestId("pay-address").waitFor();
}

/** `heightOnly`: parts measured for the sheet's height and its buttons only (a settled lost result, whose words main
 * already lets run a line longer than English in some locales without growing the sheet). */
type State = { name: string; scenario: string; extra?: string; heightOnly?: string[]; run: (page: Page) => Promise<Measured> };

const SEND_ONLY: State = {
  name: "send",
  scenario: "funded",
  run: async (page) => {
    await sendForm(page);
    await page.getByTestId("pay-address").fill(ADDRESS);
    await page.getByTestId("compact-title").tap();
    await typeAmount(page, "0.25");
    await page.getByTestId("pay-fee-line").waitFor();
    await page.getByTestId("pay-continue").tap();
    await page.locator('[data-testid="pay-confirm-send"], [data-testid="pay-confirm-device"], [data-testid="pay-confirm-pin-key-1"]').first().waitFor({ timeout: 20_000 });
    await settle(page);
    return { review: await measure(page, "pay-confirm") };
  },
};


const STATES: State[] = [
  {
    name: "address",
    scenario: "funded",
    run: async (page) => {
      await sendForm(page);
      await page.getByTestId("pay-address").fill(ADDRESS);
      await page.getByTestId("compact-title").tap();
      await typeAmount(page, "0.1");
      await page.getByTestId("pay-options-fold").tap();
      await settle(page);
      await page.getByTestId("pay-more-options-toggle").tap();
      await page.getByTestId("coin-choice-row").tap();
      await page.getByTestId("coin-choice-selected").tap();
      await page.getByTestId("coin-table").locator("input[type=checkbox]").first().check();
      await page.getByTestId("coins-done").tap();
      await settle(page);
      await page.getByTestId("change-row").tap();
      await page.getByTestId("change-custom").check();
      await page.getByTestId("change-address").fill(SECOND);
      await page.getByTestId("change-done").tap();
      await settle(page);
      await page.getByTestId("fee-row").tap();
      await page.getByTestId("fee-custom").check();
      await page.getByTestId("fee-rate").fill("0.0001");
      await page.getByTestId("fee-done").tap();
      await settle(page);
      await closeOptionSheets(page);
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await expect(page.getByTestId("pay-confirm-send")).toBeVisible({ timeout: 20_000 });
      await expect(page.getByTestId("pay-confirm-change")).toBeVisible();
      await settle(page);
      const review = await measure(page, "pay-confirm");
      await page.getByTestId("pay-confirm-details").tap();
      await expect(page.getByTestId("pay-confirm-more-facts")).toBeVisible();
      await settle(page);
      return { review, details: await measure(page, "pay-confirm-more-facts") };
    },
  },
  {
    name: "many",
    scenario: "funded",
    run: async (page) => {
      await sendForm(page);
      await page.getByTestId("pay-address").fill(ADDRESS);
      await page.getByTestId("compact-title").tap();
      await typeAmount(page, "0.1");
      await page.getByTestId("pay-options-fold").tap();
      await settle(page);
      await page.getByTestId("pay-add-recipient").tap();
      await page.getByTestId("pay-more-2-address").fill(SECOND);
      await page.getByTestId("pay-more-2-amount").tap();
      await page.getByTestId(key("1")).tap();
      await page.getByTestId("compact-title").tap();
      await settle(page);
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await expect(page.getByTestId("pay-confirm-recipient-1")).toBeVisible({ timeout: 20_000 });
      await settle(page);
      return { review: await measure(page, "pay-confirm") };
    },
  },
  {
    name: "contact",
    scenario: "dashpay-registered",
    run: async (page) => {
      await page.getByTestId("tab-contacts").tap();
      await page.getByTestId("contact-row").filter({ hasText: "Bob Builder" }).first().tap();
      await page.getByTestId("contact-pay").tap();
      await typeAmount(page, "0.25");
      await page.getByTestId("pay-options-fold").tap();
      await settle(page);
      await page.getByTestId("pay-add-note-toggle").tap();
      await page.getByTestId("pay-note").fill("For the plumber");
      await page.getByTestId("pay-add-note-done").tap();
      await closeOptionSheets(page);
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-confirm-contact").waitFor({ timeout: 20_000 });
      await settle(page);
      return { review: await measure(page, "pay-confirm") };
    },
  },
  {
    name: "accept",
    scenario: "dashpay-registered",
    run: async (page) => {
      await page.getByTestId("shortcut-send").tap();
      await page.getByTestId("pay-address").tap();
      await page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Grace Hopper" }) }).first().tap();
      await typeAmount(page, "0.02");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-confirm-accept").waitFor({ timeout: 20_000 });
      await settle(page);
      return { review: await measure(page, "pay-confirm") };
    },
  },
  // The same review for a request from a contact with an ordinary long display name.
  {
    name: "accept-long-name",
    scenario: "dashpay-registered",
    run: async (page) => {
      await page.evaluate(() => {
        const c = window.__dwFixture!.world.dashpay!.contacts.find((x) => x.summary.username === "grace")!;
        c.summary = { ...c.summary, displayName: "Christopher Montgomery Jr" };
        if (c.profile) c.profile = { ...c.profile, displayName: "Christopher Montgomery Jr" };
      });
      await page.getByTestId("shortcut-send").tap();
      await page.getByTestId("pay-address").tap();
      await page.getByTestId("pay-picker-row").filter({ has: page.locator(".contact-row-name", { hasText: "Christopher Montgomery Jr" }) }).first().tap();
      await typeAmount(page, "0.02");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-confirm-accept").waitFor({ timeout: 20_000 });
      await settle(page);
      return { review: await measure(page, "pay-confirm") };
    },
  },
  {
    name: "wallet",
    scenario: "two-wallets",
    run: async (page) => {
      await page.evaluate((n) => {
        const f = window.__dwFixture!;
        f.world.wallets[1].summary = { ...f.world.wallets[1].summary, name: n, customName: n };
        f.emit({ kind: "walletCreated", network: f.world.launch.network.dirName, walletId: f.world.wallets[1].summary.walletId });
      }, "Household savings account");
      await sendForm(page);
      await page.getByTestId("pay-address").tap();
      await page.getByTestId("pay-wallet-row").first().tap();
      await page.getByTestId("pay-recipient-chip").waitFor();
      await typeAmount(page, "0.1");
      await page.getByTestId("pay-options-fold").tap();
      await settle(page);
      await page.getByTestId("pay-add-note-toggle").tap();
      await page.getByTestId("pay-note").fill("Rent for December");
      await page.getByTestId("pay-add-note-done").tap();
      await closeOptionSheets(page);
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-confirm-wallet").waitFor({ timeout: 20_000 });
      await settle(page);
      return { review: await measure(page, "pay-confirm") };
    },
  },
  {
    name: "request",
    scenario: "funded",
    run: async (page) => {
      await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "openUri" }));
      await page.getByTestId("open-uri-input").fill(`dash:${ADDRESS}?amount=9&r=https://shop.example/pr/1042`);
      await page.getByTestId("open-uri-open").tap();
      await page.getByTestId("pay-request").waitFor();
      await settle(page);
      const panel = await measure(page, "pay-request");
      await page.getByTestId("pay-request-review").tap();
      await page.getByTestId("pay-confirm-request-merchant").waitFor({ timeout: 20_000 });
      await settle(page);
      return { panel, review: await measure(page, "pay-confirm") };
    },
  },
  {
    name: "route",
    scenario: "fiat-testnet-dashpay",
    run: async (page) => {
      await sendForm(page);
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-fold-sheet").waitFor();
      await page.getByTestId("pay-from-shielded").tap();
      await page.getByTestId("pay-address").fill(ADDRESS);
      await typeAmount(page, "0.1");
      await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
      await page.getByTestId("pay-continue").tap();
      await expect(page.getByTestId("pay-route-sheet")).toBeVisible();
      await settle(page);
      return { review: await measure(page, "pay-route-sheet") };
    },
  },
  // A payment from the Dash wallet to a Shielded address whose proof is still being made: Send's own result says it
  // is pending, and what to check before sending again.
  {
    name: "route-pending",
    scenario: "shielded-empty",
    run: async (page) => {
      await page.evaluate(() => (window.__dwFixture!.world.pending.shielded!.shield = "proofWaiting"));
      await sendForm(page);
      await page.getByTestId("pay-address").fill(SHIELDED);
      await page.getByTestId("compact-title").tap();
      await typeAmount(page, "0.1");
      await expect(page.getByTestId("pay-continue")).toBeEnabled({ timeout: 15_000 });
      await page.getByTestId("pay-continue").tap();
      await expect(page.getByTestId("pay-route-sheet")).toBeVisible();
      await authorize(page, page.getByTestId("pay-route-go"));
      await page.getByTestId("pay-route-sheet").locator('p.sheet-text[role="status"]').waitFor({ timeout: 20_000 });
      await settle(page);
      return { result: await measure(page, "pay-route-sheet") };
    },
  },
  {
    name: "waits-for-resume",
    scenario: "two-step-ready",
    run: async (page) => {
      await page.locator('[data-txid="route:route-1"]').tap();
      await page.getByTestId("route-sheet").getByTestId("route-sheet-to").waitFor();
      await settle(page);
      return { review: await measure(page, "route-sheet") };
    },
  },
  {
    name: "pending",
    scenario: "two-step-ready-armed",
    run: async (page) => {
      await page.locator('[data-txid="route:route-1"]').tap();
      await page.getByTestId("route-sheet").getByTestId("route-sheet-to").waitFor();
      await settle(page);
      return { review: await measure(page, "route-sheet") };
    },
  },
  ...(["unknown", "rejected", "sent"] as const).map((broadcast): State => ({
    name: `result-${broadcast}`,
    scenario: "funded",
    run: async (page) => {
      if (broadcast !== "sent") await page.evaluate(`window.__dwFixture.world.send.broadcast=${JSON.stringify(broadcast)}`);
      await sendForm(page);
      await page.getByTestId("pay-address").fill(ADDRESS);
      await page.getByTestId("compact-title").tap();
      await typeAmount(page, "0.25");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      const send = page.getByTestId("pay-confirm-send");
      await expect(send).toBeEnabled({ timeout: 15_000 });
      await send.tap();
      await page.getByTestId("pay-result").waitFor();
      await settle(page);
      if (broadcast === "rejected") {
        await page.getByTestId("pay-result-error-toggle").tap();
        await page.getByTestId("pay-result-error-code").waitFor();
        await settle(page);
      }
      return { result: await measure(page, "pay-result") };
    },
  })),
  // Send from a balance (a contact paid from Platform): its confirm and its results read these screens' words.
  ...(["sent", "unknown"] as const).map((outcome): State => ({
    name: `balance-${outcome}`,
    scenario: "dashpay-registered",
    run: async (page) => {
      await page.getByTestId("tab-contacts").tap();
      await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
      await page.getByTestId("contact-pay").tap();
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-platform").tap();
      await typeAmount(page, "0.1");
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-balance-go").waitFor({ timeout: 20_000 });
      await settle(page);
      const confirm = await measure(page, "pay-balance-body");
      // A lost reply whose reads fail stays unknown: its sheet holds, hidden, the room of the sent and not-sent words
      // it could come to, and is measured against English's with English's own held words.
      if (outcome === "unknown")
        await page.evaluate(() => {
          window.__dwFixture!.world.pending.platform!.loseReply = true;
          window.__dwFixture!.fail("platform_activity", "feature");
        });
      await authorize(page, page.getByTestId("pay-balance-go"));
      await page.getByTestId("pay-balance-outcome-title").waitFor({ timeout: 20_000 });
      if (outcome === "unknown") await expect(page.getByTestId("pay-balance-outcome-title")).toHaveAttribute("data-state", "lost");
      await settle(page);
      return { confirm, result: await measure(page, "pay-balance-body") };
    },
  })),
  // A lost balance payment that a read then settles: the sheet it settles into keeps the unknown one's height.
  ...(["sent", "notSent"] as const).map((outcome): State => ({
    name: `balance-lost-${outcome}`,
    scenario: "dashpay-registered",
    heightOnly: ["result"],
    run: async (page) => {
      await page.getByTestId("tab-contacts").tap();
      await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
      await page.getByTestId("contact-pay").tap();
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-platform").tap();
      await typeAmount(page, "0.1");
      await page.getByTestId("pay-continue").tap();
      await page.getByTestId("pay-balance-go").waitFor({ timeout: 20_000 });
      await page.evaluate((o) => {
        const p = window.__dwFixture!.world.pending.platform!;
        p.loseReply = true;
        if (o === "notSent") p.nextPayout = "notSent";
      }, outcome);
      await authorize(page, page.getByTestId("pay-balance-go"));
      await expect(page.getByTestId("pay-balance-outcome-title")).toHaveAttribute("data-state", outcome, { timeout: 20_000 });
      await settle(page);
      return { result: await measure(page, "pay-balance-body") };
    },
  })),
  // A sent payment to another of your wallets: "To {name}" names a wallet, not a person.
  {
    name: "result-wallet",
    scenario: "two-wallets",
    run: async (page) => {
      await sendForm(page);
      await page.getByTestId("pay-address").tap();
      await page.getByTestId("pay-wallet-row").first().tap();
      await page.getByTestId("pay-recipient-chip").waitFor();
      await typeAmount(page, "0.1");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      const send = page.getByTestId("pay-confirm-send");
      await expect(send).toBeEnabled({ timeout: 15_000 });
      await send.tap();
      await page.getByTestId("pay-result").waitFor();
      await settle(page);
      return { result: await measure(page, "pay-result") };
    },
  },
  // A sent payment to a contact with an ordinary long display name: "To {name}" keeps English's one line.
  {
    name: "result-long-name",
    scenario: "dashpay-registered",
    run: async (page) => {
      await page.evaluate(() => {
        const c = window.__dwFixture!.world.dashpay!.contacts.find((x) => x.summary.username === "bob")!;
        c.summary = { ...c.summary, displayName: "Christopher Montgomery Jr" };
        if (c.profile) c.profile = { ...c.profile, displayName: "Christopher Montgomery Jr" };
      });
      await page.getByTestId("tab-contacts").tap();
      await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").filter({ hasText: "Christopher Montgomery Jr" }).first().tap();
      await page.getByTestId("contact-pay").tap();
      await typeAmount(page, "0.25");
      await page.getByTestId("pay-fee-line").waitFor();
      await page.getByTestId("pay-continue").tap();
      const send = page.getByTestId("pay-confirm-send");
      await expect(send).toBeEnabled({ timeout: 15_000 });
      await send.tap();
      await page.getByTestId("pay-result").waitFor();
      await settle(page);
      return { result: await measure(page, "pay-result") };
    },
  },
  // A Shielded payment left unfinished, finished from Home's Balances sheet: Shielded's sheet titles it as the payment
  // it is, sent or still pending.
  ...(["sent", "pending"] as const).map((end): State => ({
    name: `resume-${end}`,
    scenario: "funded",
    run: async (page) => {
      await page.evaluate(([to, end]) => {
        const f = window.__dwFixture!;
        const s = f.world.pending.shielded!;
        const txid = "c0ffee02".repeat(8);
        s.pendingShields = [...s.pendingShields, { txid, duffs: 50_000_000, recipient: to, paymentPlan: `resume:${txid}:${to}:50000000`, proved: true, consumptionUnknown: false } as never];
        if (end === "pending") s.resumeStays = "checking";
        f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "shielded" } } as never);
      }, [ADDRESS, end] as const);
      await page.getByTestId("breakdown-shielded").tap();
      await authorize(page, page.getByTestId("pending-finish"));
      const outcome = page.getByTestId("transfer-sheet").locator(".transfer-outcome");
      await outcome.locator(".transfer-outcome-title").waitFor({ timeout: 20_000 });
      await settle(page);
      // Sent is marked a success; pending is not.
      expect(await outcome.getAttribute("data-result-success")).toBe(end === "sent" ? "true" : null);
      return { result: await measure(page, "transfer-sheet") };
    },
  })),
];


async function measureAll(page: Page, project: string, state: State, lang: string, width: number, height: number, scale: string): Promise<Measured> {
  await page.setViewportSize({ width, height });
  await openPhone(page, state.scenario, "light", `&textScale=${scale}${lang === "en" ? "" : `&lang=${lang}`}${state.extra ?? ""}`, os(project));
  await settle(page);
  return state.run(page);
}

const SIZES = [
  [360, 640],
  [390, 844],
] as const;

for (const state of STATES)
  for (const [width, height] of SIZES)
    for (const scale of ["1", "1.3"])
      test(`${state.name} at ${width} × ${height}, text ${scale}: no locale grows a row, the sheet or its buttons past English`, async ({ page }, info) => {
        test.setTimeout(15 * 60_000);
        const en = await measureAll(page, info.project.name, state, "en", width, height, scale);
        const found: string[] = [];
        for (const lang of LANGS) {
          const got = await measureAll(page, info.project.name, state, lang, width, height, scale);
          for (const part of Object.keys(en)) {
            const grew = grows(`${lang} ${part}`, en[part], got[part]);
            if (!state.heightOnly?.includes(part)) found.push(...grew);
            else {
              const [kept, noted] = [grew.filter((g) => / the sheet | button /.test(g)), grew.filter((g) => !/ the sheet | button /.test(g))];
              found.push(...kept);
              for (const n of noted) console.log(`NOTED ${state.name} ${width}x${height} ${scale} ${info.project.name}: ${n}`);
            }
          }
        }
        expect(found).toEqual([]);
      });

// Send's words by how the wallet unlocks (the device's and the passphrase's name a method): one line, English's box.
for (const unlock of ["pin", "device", "passphrase", "biometric"])
  test(`a ${unlock} wallet's Send at 360 × 640, text 1.3: one line and English's box in every locale`, async ({ page }, info) => {
    test.setTimeout(10 * 60_000);
    const state: State = { ...SEND_ONLY, extra: `&unlock=${unlock}` };
    const en = await measureAll(page, info.project.name, state, "en", 360, 640, "1.3");
    const found: string[] = [];
    for (const lang of LANGS) {
      const got = await measureAll(page, info.project.name, state, lang, 360, 640, "1.3");
      found.push(...grows(`${lang} ${unlock}`, en.review, got.review));
    }
    expect(found).toEqual([]);
  });
