import { expect, test, type Locator, type Page } from "./base";
import { SIGN_LINKS } from "../../src/fixture/sign";
import { TOKEN } from "../../src/fixture/tokens";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { deliverConnect, quoted } from "../connect";
import { armed, openTransfer, type TransferRoute, sendFromDash } from "../helpers";
import { fromMore, openPhone, settle, tab, tapPin } from "./phone";
import { enterPin, FIXTURE_PIN_DIGITS as PIN } from "./pin";
import { expectOnePad, expectSummaryFits } from "./geometry";
import { expectTappable } from "./reach";
import { askCap, capOf, changeAtPress, grantAsks, lineDuffs, recordGrants } from "./grant-line";
import { UNNAMED_EXPECTED } from "./unnamed";

// A grant step that draws a PIN pad in a sheet (screens/tools/common.tsx GrantInPlace) takes the
// sheet's place: on a PIN wallet without its biometric, for every sheet that hosts one, the pad and
// the step's Back are whole on screen and under nothing at the three phone sizes and both text
// scales; the sheet keeps its height while the step shows; nothing is authorised before the last
// digit and one grant after it; Back brings the review back as it was. Pay's own review
// (`pay-confirm-pin`) is the reference.

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const SHIELDED = "tdash1zq0k8yv6m2e3x9n4c5w7a8s0d2f4g6h8j0k2l4m6n8p0q2r4s6t8u0v2w4x6y8z0a2c4e6g8j0m2";
const PLATFORM = "tdash1kq7r3m9x2v5c8n4z6w0e2t4y6u8p0s2a4d6f8h";

type Os = "ios" | "android";
const CASES = [
  { project: "iphone-webkit", w: 390, h: 844, extra: "&safeTop=47&safeBottom=34", os: "ios" as Os },
  { project: "iphone-webkit", w: 375, h: 667, extra: "&safeTop=20", os: "ios" as Os },
  { project: "android-chromium", w: 360, h: 740, extra: "&safeTop=24&safeBottom=16", os: "android" as Os },
  { project: "android-chromium", w: 360, h: 640, extra: "&safeTop=24&safeBottom=16", os: "android" as Os },
];
const SCALES = [1, 1.3];

/** What a press noted just before it: the sheet's place, its body's scroll, the review's total row
 * as the review draws it (its words and its figure: "" when it has none) and its headline amount. */
type Pressed = { id: string; height: number; top: number; scroll: number; target: string; total: string; headline: string; review: Review };

/** A review as the user left it: its words, and each field's value and each choice's state. */
type Review = { text: string; fields: string[] };
const squash = (x: string) => x.replace(/\s+/g, "");

/** A figure the review showed: in its words, or typed in a field beside its unit (a price being set). */
function figureShown(shown: string, fields: string[], figure: string) {
  if (squash(shown).includes(squash(figure))) return true;
  const unit = /[mμ]?t?DASH$|t?duffs$/u.exec(figure)![0];
  const number = figure.slice(0, -unit.length).trim();
  return shown.includes(unit) && fields.some((f) => f.includes(`=${number}|`));
}

function reviewOf(sheet: Element): Review {
  const body = sheet.querySelector<HTMLElement>(".sheet-body");
  const fields = [...(body?.querySelectorAll<HTMLElement>("input, textarea, select, [aria-pressed], [aria-checked], [aria-selected]") ?? [])].map((e) => {
    const f = e as HTMLInputElement;
    return `${e.dataset.testid ?? e.tagName}=${f.value ?? ""}|${f.checked ?? ""}|${e.getAttribute("aria-pressed") ?? ""}|${e.getAttribute("aria-checked") ?? ""}|${e.getAttribute("aria-selected") ?? ""}`;
  });
  return { text: (body?.innerText ?? "").replace(/\s+/g, " ").trim(), fields };
}

/** Commands that prepare, quote, send or authorise something: Back from a step calls none of them. */
const PREPARES_OR_SENDS = /quote|preview|prepare|send|broadcast|submit|register|approve|transfer|withdraw|top_up|move|return_from|finish|start|vote|sign_psbt|sign_message|_sign$|delist|resend|recover|^grant(_request)?$/;
/** Reads whose names match the above: a list of unfinished sends is reread when a flow ends. */
const READS = new Set(["send_routes"]);
const pressedAt = (page: Page) => page.evaluate(() => (window as unknown as { __pressed: Pressed }).__pressed);

/** A test's look at the review just before its confirming press. */
const beforePress: { at: ((target: Locator) => Promise<void>) | null } = { at: null };

/** The confirming press: the sheet's height and its body's scroll are noted just before it, and
 * what its review says it takes. */
async function press(target: Locator) {
  await expect(target).toBeVisible({ timeout: 20_000 });
  await beforePress.at?.(target);
  await armed(target);
  await expect(target).toBeEnabled({ timeout: 20_000 });
  await target.evaluate(async (el, reviewSource) => {
    const review = new Function(`return (${reviewSource})`)() as (sheet: Element) => unknown;
    // Once the sheet has slid in: its resting place.
    await Promise.all(document.getAnimations().filter((a) => a.effect?.getTiming().iterations !== Infinity).map((a) => a.finished.catch(() => undefined)));
    const sheet = el.closest<HTMLElement>(".sheet");
    const body = sheet?.querySelector<HTMLElement>(".sheet-body");
    const text = (e: Element | null | undefined) => e?.textContent?.replace(/\s+/g, " ").trim() ?? "";
    // The review's own total row, never a fees breakdown's sum.
    const rows = sheet ? [...sheet.querySelectorAll(".review-summary-total")].filter((r) => !r.closest(".review-fee-sheet-parts")) : [];
    const total = rows.length === 1 ? `${text(rows[0].querySelector(".detail-label"))} ${text(rows[0].querySelector(".detail-value"))}`.trim() : "";
    (window as unknown as { __pressed: unknown }).__pressed = sheet
      ? { id: sheet.dataset.testid, height: Math.round(sheet.getBoundingClientRect().height), top: Math.round(sheet.getBoundingClientRect().top), scroll: Math.round(body?.scrollTop ?? 0), target: el.dataset.testid, total, headline: text(sheet.querySelector(".review-summary-amount")), review: review(sheet) }
      : null;
    // Every sheet's place in every frame from the press on, and whether a step is drawn in it.
    const w = window as unknown as { __frames: Frame[]; __frameLoop?: number };
    if (w.__frameLoop !== undefined) cancelAnimationFrame(w.__frameLoop);
    w.__frames = [];
    const look = () => {
      w.__frames.push(
        [...document.querySelectorAll<HTMLElement>(".sheet[data-testid]")].map((s) => {
          const r = s.getBoundingClientRect();
          return { id: s.dataset.testid!, top: r.top, bottom: r.bottom, step: "authorizing" in s.dataset || "pinStep" in s.dataset };
        }),
      );
      w.__frameLoop = requestAnimationFrame(look);
    };
    look();
  }, reviewOf.toString());
  await target.tap();
}

/** One sheet in one frame. */
type Frame = { id: string; top: number; bottom: number; step: boolean }[];

/** The frames since the last press, for the sheet `id`: where it was in the frame before its step
 * was drawn (`null` when it opened with its step), then in every frame since. */
async function framesOf(page: Page, id: string) {
  const frames = await page.evaluate(() => {
    const w = window as unknown as { __frames: Frame[]; __frameLoop?: number };
    if (w.__frameLoop !== undefined) cancelAnimationFrame(w.__frameLoop);
    w.__frameLoop = undefined;
    return w.__frames;
  });
  const own = frames.map((f) => f.find((s) => s.id === id)).filter((s) => s !== undefined);
  const first = own.findIndex((s) => s.step);
  return { before: first > 0 ? own[first - 1] : null, since: first < 0 ? [] : own.slice(first) };
}

/** A step's line: one line, its slot kept when blank, and every word and figure drawn inside it (the
 * text's own boxes, so an ellipsis or a clip cannot hide a cut). */
async function expectLineWhole(line: Locator) {
  const drawn = await line.evaluate((e) => {
    const range = document.createRange();
    range.selectNodeContents(e);
    const parts = [...range.getClientRects()].filter((r) => r.width > 0);
    const box = e.getBoundingClientRect();
    return {
      height: box.height,
      lh: parseFloat(getComputedStyle(e).lineHeight),
      lines: new Set(parts.map((r) => Math.round(r.top))).size,
      left: parts.length ? Math.min(...parts.map((r) => r.left)) - box.left : 0,
      right: parts.length ? box.right - Math.max(...parts.map((r) => r.right)) : 0,
    };
  });
  expect(Math.abs(drawn.height - drawn.lh), "the line's slot").toBeLessThanOrEqual(1);
  expect(drawn.lines, "one line").toBeLessThanOrEqual(1);
  expect(drawn.left, "the line is whole at its start").toBeGreaterThanOrEqual(-0.5);
  expect(drawn.right, "the line is whole at its end").toBeGreaterThanOrEqual(-0.5);
}

async function keys(page: Page, amount: string, fromDash = true) {
  if (fromDash) await sendFromDash(page);
  await page.getByTestId("pay-amount").tap();
  for (const k of amount) await page.getByTestId(`amount-key-${k === "." ? "point" : k}`).tap();
}

async function sendTo(page: Page, address: string) {
  await page.getByTestId("shortcut-send").tap();
  await page.getByTestId("pay-address").fill(address);
  await page.getByTestId("compact-title").tap();
  await expect(page.getByTestId("pay-recipient-chip")).toBeVisible();
}

async function transfer(page: Page, route: TransferRoute, amount: string | null, go: string, body: string) {
  await openTransfer(page, route);
  if (amount) await page.getByTestId("transfer-amount").fill(amount);
  await page.getByTestId("transfer-continue").tap();
  await expect(page.getByTestId(body)).toHaveAttribute("data-step", "confirm");
  await press(page.getByTestId(go));
}

async function balanceSheet(page: Page, row: "profile-top-up" | "profile-withdraw") {
  await fromMore(page, "profile");
  await page.getByTestId("profile-balance-row").tap();
  await page.getByTestId(row).tap();
}

async function marketName(page: Page, label: string) {
  await fromMore(page, "marketplace");
  await expect(page.getByTestId("marketplace-check")).toHaveText(/All \d+ names checked\./, { timeout: 20_000 });
  const name = page.getByTestId(`marketplace-name-${label}`);
  if (!(await name.isVisible())) await page.getByTestId("marketplace-view-all").tap();
  await name.tap();
  await expect(page.locator(".marketplace-detail")).toContainText(label);
}

type Flow = { scenario: string; clock?: boolean; go: (page: Page) => Promise<void>; pad?: string; cancel?: string };

const FLOWS: Record<string, Flow> = {
  AppConnectSheet: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await page.getByTestId("hero").waitFor();
      await deliverConnect(page, "ok");
      await page.getByTestId("connect-sheet").waitFor();
      await page.locator("[data-testid=connect-body]:not([data-phase=loading])").waitFor();
      await quoted(page);
      await press(page.getByTestId("connect-approve"));
    },
  },
  "TransferSheet-coreToShielded": { scenario: "funded", go: (page) => transfer(page, "coreToShielded", "0.01", "shielded-go", "shielded-body") },
  "TransferSheet-coreToPlatform": { scenario: "funded", go: (page) => transfer(page, "coreToPlatform", "0.5", "platform-fund-go", "platform-fund-body") },
  "TransferSheet-platformToCore": { scenario: "funded", go: (page) => transfer(page, "platformToCore", null, "platform-move-go", "platform-move-body") },
  "TransferSheet-platformToShielded": { scenario: "funded", go: (page) => transfer(page, "platformToShielded", "0.1", "platform-shield-go", "platform-shield-body") },
  WithdrawSheet: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await balanceSheet(page, "profile-withdraw");
      await page.getByTestId("withdraw-next").tap();
      await expect(page.getByTestId("withdraw-quote")).toBeVisible();
      await press(page.getByTestId("withdraw-go"));
    },
  },
  TopUpSheet: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await balanceSheet(page, "profile-top-up");
      await page.getByTestId("topup-next").tap();
      await expect(page.getByTestId("topup-quote")).toBeVisible();
      await press(page.getByTestId("topup-pay"));
    },
  },
  "TopUpSheet-platform": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await balanceSheet(page, "profile-top-up");
      await page.getByTestId("topup-source-platform").tap();
      await page.getByTestId("topup-next").tap();
      await expect(page.getByTestId("topup-quote")).toBeVisible();
      await press(page.getByTestId("topup-pay"));
    },
  },
  ShieldedSheet: {
    scenario: "funded",
    go: async (page) => {
      await sendTo(page, SHIELDED);
      await keys(page, "0.2", false);
      await page.getByTestId("pay-continue").tap();
      await press(page.getByTestId("shielded-go"));
    },
  },
  PayFromPlatform: {
    scenario: "funded",
    go: async (page) => {
      await sendTo(page, PLATFORM);
      await keys(page, "0.01");
      await page.getByTestId("pay-continue").tap();
      await press(page.getByTestId("platform-send-go"));
    },
  },
  PayFromBalance: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await tab(page, "contacts");
      await page.getByTestId("contacts-group-contacts").getByTestId("contact-row").first().tap();
      await page.getByTestId("contact-pay").tap();
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-platform").tap();
      await keys(page, "0.1");
      await page.getByTestId("pay-continue").tap();
      await press(page.getByTestId("pay-balance-go"));
    },
  },
  SendRoute: {
    scenario: "funded",
    go: async (page) => {
      await sendTo(page, ADDRESS);
      await page.getByTestId("pay-from-fold").tap();
      await page.getByTestId("pay-from-platform").tap();
      await keys(page, "0.1");
      await page.getByTestId("pay-continue").tap();
      await press(page.getByTestId("pay-route-go"));
    },
  },
  RoutePending: {
    scenario: "two-step-ready",
    go: async (page) => {
      await page.locator('[data-txid="route:route-1"]').tap();
      await press(page.getByTestId("route-sheet").getByTestId("route-sheet-finish"));
    },
  },
  MoveMixedSheet: {
    scenario: "coinjoin-move",
    go: async (page) => {
      await fromMore(page, "coinJoin");
      // A phone's CoinJoin page has one way back: free coins open Move to the wallet from it.
      await page.getByTestId("coinjoin-return-open").tap();
      await expect(page.getByTestId("move-mixed-body")).toHaveAttribute("data-step", "confirm");
      await press(page.getByTestId("move-mixed-confirm"));
    },
  },
  ReturnToCoreSheet: {
    scenario: "coinjoin-held",
    go: async (page) => {
      await fromMore(page, "coinJoin");
      await page.getByTestId("coinjoin-return-open").tap();
      await expect(page.getByTestId("return-to-core-body")).toHaveAttribute("data-step", "confirm");
      await press(page.getByTestId("return-to-core-confirm"));
    },
  },
  UnfinishedTransfersSheet: {
    scenario: "recovery-restored-mixed",
    go: async (page) => {
      await page.getByTestId("breakdown-shielded").tap();
      await settle(page);
      await page.getByTestId("balance-info-sheet").getByTestId("unfinished-details").tap();
      await expect(page.getByTestId("unfinished-row")).toHaveCount(3);
      await press(page.getByTestId("unfinished-row-finish").first());
      await press(page.getByTestId("restore-to-self"));
    },
  },
  SourceDetailSheet: {
    scenario: "platform-move-failed-may-land",
    clock: true,
    go: async (page) => {
      await tab(page, "activity");
      await page.getByTestId("tx-list").waitFor();
      await page.locator('button[data-txid="platform:moveToCore:pm-held:mayland"]').tap();
      await page.getByTestId("source-detail").waitFor();
      await page.getByTestId("source-detail-cancel").tap();
      await press(page.getByTestId("platform-cancel-go"));
    },
  },
  "Marketplace-buy": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await marketName(page, "bob-shop");
      await page.getByTestId("marketplace-buy").tap();
      await press(page.getByTestId("marketplace-buy-confirm"));
    },
  },
  "Marketplace-list": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await marketName(page, "alice");
      await page.getByTestId("marketplace-list").tap();
      await page.getByTestId("marketplace-list-price").fill("3");
      await press(page.getByTestId("marketplace-list-confirm"));
    },
  },
  "Marketplace-delist": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await marketName(page, "alice-art");
      await page.getByTestId("marketplace-delist").tap();
      await press(page.getByTestId("marketplace-delist-confirm"));
    },
  },
  "Marketplace-transfer": {
    scenario: "dashpay-registered",
    go: async (page) => {
      await marketName(page, "alice-art");
      await page.getByTestId("marketplace-transfer").tap();
      await page.getByTestId("marketplace-transfer-recipient").fill("@marta");
      await page.getByTestId("marketplace-transfer-next").tap();
      await expect(page.getByTestId("marketplace-transfer-recipient-id")).toBeVisible();
      await press(page.getByTestId("marketplace-transfer-confirm"));
    },
  },
  EditProfileSheet: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await fromMore(page, "profile");
      await page.getByTestId("profile-edit").tap();
      await page.getByTestId("edit-profile-name").fill("Alice L.");
      await press(page.getByTestId("edit-profile-save"));
    },
  },
  TipAddresses: {
    scenario: "dashpay-registered",
    go: async (page) => {
      await fromMore(page, "profile");
      await page.getByTestId("profile-tips").tap();
      await page.getByTestId("tip-core").getByRole("button", { name: "Publish" }).tap();
      await press(page.getByTestId("tip-confirm"));
    },
  },
  ConnectedApps: {
    scenario: "dashpay-connected-apps",
    go: async (page) => {
      await fromMore(page, "settings-advanced");
      const card = page.getByTestId("connected-apps-card");
      await card.waitFor();
      await card.getByTestId("connected-app-row").first().getByTestId("connected-app-disconnect").tap();
      await expect(page.getByTestId("disconnect-fee")).toContainText("DASH.");
      await press(page.getByTestId("disconnect-confirm"));
    },
  },
  RegistrationWedge: {
    scenario: "tools-stuck-funding",
    go: async (page) => {
      await page.evaluate(() => {
        const f = window.__dwFixture!;
        f.world.dashpay.status = { kind: "noIdentity", reason: null };
        const draft = f.world.dashpay.registrations[0].draft;
        f.emit({ kind: "platform", network: f.world.launch.network.dirName, walletId: f.world.wallets[0].summary.walletId, change: { domain: "registration", draft } });
      });
      await tab(page, "contacts");
      await page.getByTestId("join-create").tap();
      await page.getByTestId("registration-name-field").fill("alice-77");
      await expect(page.getByTestId("registration-availability")).toHaveAttribute("data-tone", "ok");
      await page.getByTestId("registration-next").tap();
      const decline = page.getByTestId("instant-offer-decline");
      await expect(decline.or(page.getByTestId("registration-fee"))).toBeVisible();
      if (await decline.isVisible()) await decline.tap();
      await press(page.getByTestId("registration-pay"));
      await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
      await tapPin(page, "grant-sheet-pin");
      await expect(page.getByTestId("registration-wedge")).toBeVisible({ timeout: 20_000 });
      await press(page.getByTestId("registration-wedge-ok"));
    },
  },
  "ConfirmSheet (reference)": {
    scenario: "funded",
    pad: "pay-confirm-pin",
    cancel: "pay-confirm-cancel",
    go: async (page) => {
      await sendTo(page, ADDRESS);
      await keys(page, "0.1");
      await page.getByTestId("pay-continue").tap();
      // A PIN wallet without its biometric: the pad is the review's own, shown with it.
    },
  },
};

const grants = (page: Page) => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c.startsWith("authorize")).length);

for (const [name, flow] of Object.entries(FLOWS)) {
  const pad = flow.pad ?? "grant-sheet-pin";
  for (const c of CASES)
    for (const scale of SCALES)
      test(`${name}: the PIN pad is whole, ${c.w}×${c.h}, text ×${scale}`, async ({ page }, info) => {
        test.skip(info.project.name !== c.project, `${c.project} only`);
        test.setTimeout(120_000);
        if (flow.clock) await page.clock.setFixedTime(FIXTURE_NOW);
        await page.setViewportSize({ width: c.w, height: c.h });
        await openPhone(page, flow.scenario, "light", `&unlock=pin-nobio${c.extra}${scale !== 1 ? `&textScale=${scale}` : ""}`, c.os);
        await flow.go(page);
        await expect(page.getByTestId(`${pad}-keys`)).toBeVisible({ timeout: 20_000 });
        await settle(page);
        await expectTappable(page.getByTestId(pad));
        if (flow.pad) return;
        await expectTappable(page.getByTestId("grant-sheet-cancel"));
        await expectSummaryFits(page.getByTestId("grant-sheet-summary"));
        // The height was decided before the step was drawn: the bottom edge never moved, the sheet
        // only grew upward, and the line above the dots is one line, whether or not it shows.
        const host = page.locator(".sheet").filter({ has: page.getByTestId(pad) });
        const now = await host.evaluate((s) => ({ id: s.dataset.testid!, top: s.getBoundingClientRect().top, bottom: s.getBoundingClientRect().bottom }));
        const { before, since } = await framesOf(page, now.id);
        expect(before, "the sheet as it was in the frame before its step").not.toBeNull();
        expect(Math.abs(now.bottom - before!.bottom), "the bottom edge").toBeLessThanOrEqual(0.5);
        expect(now.top, "the sheet only grows").toBeLessThanOrEqual(before!.top + 0.5);
        // Frame by frame from the press to the step at rest, its top edge only rises, from where it
        // was to where it rests, never past it.
        const tops = [before!.top, ...since.map((f) => f.top)];
        for (let i = 1; i < tops.length; i++) {
          expect(tops[i], `frame ${i} of ${tops.map(Math.round).join(" → ")}`).toBeLessThanOrEqual(tops[i - 1] + 0.5);
          expect(tops[i], `frame ${i} of ${tops.map(Math.round).join(" → ")}`).toBeGreaterThanOrEqual(now.top - 0.5);
        }
        // Grown or not, the sheet stays clear of the status bar and the island: its top no higher
        // than any sheet's highest, the room its scrim keeps.
        const clear = await host.evaluate((s) => {
          const scrim = s.parentElement!;
          return Math.round(s.getBoundingClientRect().top - (scrim.getBoundingClientRect().top + parseFloat(getComputedStyle(scrim).paddingTop)));
        });
        expect(clear, "the sheet's top under the scrim's top room").toBeGreaterThanOrEqual(0);
        await expectLineWhole(page.getByTestId("grant-sheet-line"));
      });

  if (flow.pad) continue;
  test(`${name}: the step's line is the review's total, the step keeps the sheet's height, Back restores the review, and one PIN authorises once`, async ({ page }, info) => {
    test.skip(info.project.name !== "iphone-webkit", "one phone");
    test.setTimeout(120_000);
    if (flow.clock) await page.clock.setFixedTime(FIXTURE_NOW);
    await openPhone(page, flow.scenario, "light", "&unlock=pin-nobio&safeTop=47&safeBottom=34");
    await recordGrants(page);
    await flow.go(page);
    await expect(page.getByTestId(`${pad}-keys`)).toBeVisible({ timeout: 20_000 });
    await settle(page);
    let asked = await grants(page);
    const pressed = (await pressedAt(page))!;
    const host = await page.locator(".sheet").filter({ has: page.getByTestId(pad) }).getAttribute("data-testid");
    // The line is the hosting review's total row, its words and its figure as the review drew them;
    // never its headline (what arrives) where the two differ; nothing where it has no total row.
    const total = await page.getByTestId(host!).evaluate((s) => {
      const text = (e: Element | null | undefined) => e?.textContent?.replace(/\s+/g, " ").trim() ?? "";
      const rows = [...s.querySelectorAll(".review-summary-total")].filter((r) => !r.closest(".review-fee-sheet-parts"));
      return rows.length === 1 ? `${text(rows[0].querySelector(".detail-label"))} ${text(rows[0].querySelector(".detail-value"))}` : "";
    });
    if (pressed.id === host) expect(total, "the total the press saw").toBe(pressed.total);
    // It shows only where the grant caps exactly that figure (checked once the PIN has asked, below).
    const line = page.getByTestId("grant-sheet-line");
    const lineText = ((await line.textContent()) ?? "").replace(/\s+/g, " ").trim();
    expect(["", total], "the line is the review's total, or nothing").toContain(lineText);
    info.annotations.push({ type: "line", description: lineText || "(none)" });
    if (total) {
      expect(total).toMatch(/^Total\b.*\d/);
      const figure = total.replace(/^Total(, (about|up to))? /, "");
      if (pressed.id === host && pressed.headline && pressed.headline !== figure) await expect(line).not.toHaveText(pressed.headline);
    }
    // The step says what it approves: its summary, whose figure and name are the review's own, as
    // the review showed them at the press (its words, or a field it holds).
    const summary = page.getByTestId("grant-sheet-summary");
    await expect(summary).toBeVisible();
    const said = await summary.evaluate((p) => ({
      head: p.querySelector(".pin-step-summary-head")?.textContent ?? "",
      tail: p.querySelector(".middle-cut")?.getAttribute("title") ?? "",
    }));
    info.annotations.push({ type: "summary", description: `${said.head} | ${said.tail}` });
    const flat = (x: string) => x.replace(/\s+/g, " ").trim();
    const shown = flat(`${pressed.review.text} ${pressed.review.fields.join(" ")} ${await page.getByTestId(host!).locator(".sheet-title").textContent()}`);
    const figure = /\d[\d\s.,]*\s?(?:[mμ]?t?DASH|t?duffs)/u.exec(said.head)?.[0];
    if (figure) expect(figureShown(shown, pressed.review.fields, figure), `the figure ${figure} as the review showed it: ${shown}`).toBe(true);
    const object = said.tail.replace(/^(to|on) /, "");
    // An address may be drawn in groups or cut across two lines: the same characters, in order.
    if (object) expect(squash(shown), `"${object}" as the review showed it`).toContain(squash(object));
    // The step is named by its sheet's title, that summary and that line.
    const title = await page.getByTestId(host!).locator(".sheet-title").textContent();
    await expect(page.getByTestId("grant-sheet")).toHaveAttribute("aria-label", [title?.trim(), flat(`${said.head} ${said.tail}`), lineText].filter(Boolean).join(", ") || "Authorize");
    const place = () =>
      page.getByTestId(host!).evaluate((s) => ({ id: s.dataset.testid, height: Math.round(s.getBoundingClientRect().height), top: Math.round(s.getBoundingClientRect().top), scroll: Math.round(s.querySelector<HTMLElement>(".sheet-body")!.scrollTop) }));
    const during = await place();
    // The step never pulls the sheet down: it keeps the review's height, or grows it upward by what
    // the pad needs and no more (another sheet's question that asked may close first).
    if (pressed.id === host) {
      expect(during.height).toBeGreaterThanOrEqual(pressed.height - 1);
      expect(during.top + during.height).toBe(pressed.top + pressed.height);
      const content = await page.getByTestId(host!).evaluate((s) => {
        const body = s.querySelector<HTMLElement>(".sheet-body")!;
        return body.scrollHeight - body.clientHeight;
      });
      expect(content, "the step does not scroll").toBeLessThanOrEqual(1);
    }
    // Back: the review as it was, the sheet where it was, its words, fields and choices unchanged, and
    // nothing prepared, quoted or sent again on the way.
    const callsAt = await page.evaluate(() => window.__dwFixture!.calls.length);
    await expect(page.getByTestId("grant-sheet-cancel")).toHaveText("Back");
    await page.getByTestId("grant-sheet-cancel").tap();
    await expect(page.getByTestId(`${pad}-keys`)).toHaveCount(0);
    await settle(page);
    const back = await place();
    if (pressed.id === host) {
      expect({ height: back.height, top: back.top, scroll: back.scroll }).toEqual({ height: pressed.height, top: pressed.top, scroll: pressed.scroll });
      expect(await page.getByTestId(host!).evaluate((s, source) => (new Function(`return (${source})`)() as (sheet: Element) => unknown)(s), reviewOf.toString()), "the review as it was").toEqual(pressed.review);
    }
    await page.waitForTimeout(1_000);
    const since = await page.evaluate((n) => window.__dwFixture!.calls.slice(n), callsAt);
    expect(since.filter((c) => PREPARES_OR_SENDS.test(c) && !READS.has(c)), "Back prepares and sends nothing").toEqual([]);
    // Nothing was authorised by the step left; the same press again, and one PIN gives one grant,
    // still one once what it started has run.
    expect(await grants(page)).toBe(asked);
    const again = page.getByTestId(pressed.target).filter({ visible: true }).first();
    if (await again.isVisible()) await press(again);
    else {
      // The question that asked closed on its own confirm (Unfinished's choice): the flow again from the start.
      await openPhone(page, flow.scenario, "light", "&unlock=pin-nobio&safeTop=47&safeBottom=34");
      await recordGrants(page);
      await flow.go(page);
      asked = await grants(page);
    }
    await expect(page.getByTestId(`${pad}-keys`)).toBeVisible({ timeout: 20_000 });
    await enterPin(page, pad, PIN);
    await expect.poll(() => grants(page)).toBe(asked + 1);
    await expect(page.getByTestId(`${pad}-keys`)).toHaveCount(0, { timeout: 20_000 });
    await settle(page);
    await page.waitForTimeout(1_500);
    expect(await grants(page), "one grant for one PIN").toBe(asked + 1);
    // The line showed the review's total exactly where the grant caps that figure.
    if (total) {
      const asks = await grantAsks(page);
      const named = await askCap(page, asks[asks.length - 1].args);
      const cap = named === null ? null : Math.ceil(named);
      expect(lineText === total, `the line names the review's total exactly when the grant caps it (${total}, cap ${cap} duffs)`).toBe(cap !== null && lineDuffs(total) === cap);
    }
  });
}

// One PIN step: a masternode operation's (masternodes/credential.tsx `PinStep`) and a grant's draw the
// same pad at the same height in their sheet, over one leave control of one shape in one place.
for (const c of CASES)
  for (const scale of SCALES)
    test(`a masternode step and a grant step draw one pad over one leave control, ${c.w}×${c.h}, text ×${scale}`, async ({ page }, info) => {
      test.skip(info.project.name !== c.project, `${c.project} only`);
      test.setTimeout(120_000);
      await page.clock.setFixedTime(FIXTURE_NOW);
      await page.setViewportSize({ width: c.w, height: c.h });
      const extra = `&unlock=pin-nobio${c.extra}${scale !== 1 ? `&textScale=${scale}` : ""}`;
      const measure = (pad: string, leave: string) =>
        page.locator(".sheet").filter({ has: page.getByTestId(`${pad}-keys`) }).evaluate(
          (s, [pad, leave]) => {
            const sheet = s.getBoundingClientRect();
            const box = (id: string) => {
              const r = s.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect();
              return { left: Math.round(r.left - sheet.left), fromBottom: Math.round(sheet.bottom - r.bottom), width: Math.round(r.width), height: Math.round(r.height) };
            };
            return { keys: box(`${pad}-keys`), dots: box(`${pad}-dots`), leave: box(leave), word: s.querySelector(`[data-testid="${leave}"]`)!.textContent };
          },
          [pad, leave],
        );
      await openPhone(page, "dashpay-registered", "light", extra, c.os);
      await FLOWS["Marketplace-buy"].go(page);
      await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
      await settle(page);
      const grant = await measure("grant-sheet-pin", "grant-sheet-cancel");
      await openPhone(page, "governance", "light", extra, c.os);
      await fromMore(page, "masternodes");
      await page.getByTestId("masternodes-tabs-governance").tap();
      await page.getByTestId("proposal-row-dash-incubator-nov").tap();
      await page.getByTestId("proposal-vote").tap();
      await page.getByTestId("vote-outcome-yes").tap();
      await page.getByTestId("vote-send").tap();
      await expect(page.getByTestId("vote-pin-key-1")).toBeEnabled({ timeout: 20_000 });
      await settle(page);
      expect(await measure("vote-pin", "vote-pin-back")).toEqual(grant);
    });

/** Which comes first, left to right, in `el`'s drawing: its figure's number or its unit. */
const drawnOrder = (el: Element) => {
  const at = (re: RegExp) => {
    const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      const m = re.exec(n.textContent ?? "");
      if (!m) continue;
      const r = document.createRange();
      r.setStart(n, m.index);
      r.setEnd(n, m.index + m[0].length);
      return r.getBoundingClientRect().left;
    }
    return null;
  };
  const number = at(/\d(?:[\d\u2009.]*\d)?/u);
  const unit = at(/\b(?:[mμ]?t?DASH|t?duffs)\b/u);
  return number === null || unit === null ? "no figure" : number < unit ? "number, then unit" : "unit, then number";
};

test("a long total over the pad is one whole line, 360×740 at text ×1.3", async ({ page }, info) => {
  test.skip(info.project.name !== "android-chromium", "one phone");
  test.setTimeout(120_000);
  await openPhone(page, "funded", "light", "&unlock=pin-nobio&safeTop=24&safeBottom=16&textScale=1.3", "android");
  await transfer(page, "coreToPlatform", "12.34567891", "platform-fund-go", "platform-fund-body");
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
  await settle(page);
  const line = page.getByTestId("grant-sheet-line");
  await expect(line).toHaveText(/^Total, up to 12\.\d{7}[1-9] tDASH$/);
  await expectLineWhole(line);
});

test("right to left, the step's line draws its figure in the review's order", async ({ page }, info) => {
  test.skip(info.project.name !== "iphone-webkit", "one phone");
  test.setTimeout(120_000);
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio&lang=ar");
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
  await FLOWS.TopUpSheet.go(page);
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
  await settle(page);
  const inLine = await page.getByTestId("grant-sheet-line").evaluate(drawnOrder);
  await page.getByTestId("grant-sheet-cancel").tap();
  await settle(page);
  const inReview = await page.locator(".review-summary-total .detail-value").filter({ visible: true }).first().evaluate(drawnOrder);
  expect(inReview).toBe("number, then unit");
  expect(inLine).toBe(inReview);
});

test("a grant's PIN: nothing is authorised before its last digit, and one grant after it", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
  await FLOWS.AppConnectSheet.go(page);
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
  await expectOnePad(page, "grant-sheet-pin");
  const asked = await grants(page);
  await enterPin(page, "grant-sheet-pin", PIN.slice(0, 5));
  expect(await grants(page)).toBe(asked);
  await enterPin(page, "grant-sheet-pin", PIN.slice(5));
  await expect.poll(() => grants(page)).toBe(asked + 1);
  // Still one once the connection it started has run: a second grant arriving later fails it.
  await expect(page.getByTestId("grant-sheet-pin-keys")).toHaveCount(0);
  await settle(page);
  await page.waitForTimeout(1_500);
  expect(await grants(page)).toBe(asked + 1);
});

test("a grant's PIN step: its box is one box empty, typing, after a wrong PIN and while it waits", async ({ page }) => {
  const open = async (failed: number) => {
    await openPhone(page, "dashpay-registered", "light", `&unlock=pin-nobio&pinFailed=${failed}`);
    if (failed === 0) await page.evaluate(() => void (window.__dwFixture!.world.phone!.pinWaitUntil = null));
    await FLOWS["Marketplace-buy"].go(page);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
    await settle(page);
  };
  const sheet = page.locator(".sheet").filter({ has: page.getByTestId("grant-sheet-pin") });
  const boxes = async () => ({ sheet: await sheet.boundingBox(), keys: await page.getByTestId("grant-sheet-pin-keys").boundingBox(), cancel: await page.getByTestId("grant-sheet-cancel").boundingBox() });
  await open(0);
  const empty = await boxes();
  await enterPin(page, "grant-sheet-pin", "12");
  expect(await boxes()).toEqual(empty);
  await enterPin(page, "grant-sheet-pin", "0000");
  await expect(page.getByTestId("grant-sheet-pin-status")).toHaveText(/Wrong PIN/);
  await settle(page);
  expect(await boxes()).toEqual(empty);
  // A wait the phone reports: the countdown is the same line.
  await open(4);
  await expect(page.getByTestId("grant-sheet-pin-status")).toHaveText(/Try again in/);
  expect(await boxes()).toEqual(empty);
});

test("a sheet grows to its PIN step with its own easing in 200 ms or less, and at once under reduced motion", async ({ page }) => {
  for (const motion of ["no-preference", "reduce"] as const) {
    await page.emulateMedia({ reducedMotion: motion });
    await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
    await page.evaluate(() => {
      (window as unknown as { __grows: unknown[] }).__grows = [];
      const animate = Element.prototype.animate;
      Element.prototype.animate = function (this: Element, frames: Keyframe[] | PropertyIndexedKeyframes | null, options?: number | KeyframeAnimationOptions) {
        if (this.classList.contains("sheet") && Array.isArray(frames) && frames.some((f) => "height" in f))
          (window as unknown as { __grows: unknown[] }).__grows.push({ frames, options });
        return animate.call(this, frames, options);
      };
    });
    await FLOWS["Marketplace-buy"].go(page);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible();
    await settle(page);
    const grows = (await page.evaluate(() => (window as unknown as { __grows: { options: KeyframeAnimationOptions }[] }).__grows))!;
    if (motion === "reduce") expect(grows).toEqual([]);
    else {
      expect(grows).toHaveLength(1);
      expect(grows[0].options.duration).toBeLessThanOrEqual(200);
      expect(grows[0].options.easing?.replace(/\b0\./g, ".")).toBe("cubic-bezier(.2, .8, .2, 1)");
    }
  }
});


// The reviews with more than one fee, whose phone Details sheet draws the fees' sum in a row like the
// total's (`FeeParts`).
const TWO_FEES = ["TransferSheet-coreToShielded", "TransferSheet-coreToPlatform", "TransferSheet-platformToCore", "WithdrawSheet"];
for (const name of TWO_FEES)
  test(`${name}: with its Details sheet opened and closed first, the step's line is the review's total, not the fees' sum`, async ({ page }, info) => {
    test.skip(info.project.name !== "iphone-webkit", "one phone");
    test.setTimeout(120_000);
    let sum = "";
    beforePress.at = async (target) => {
      const p = target.page();
      const toggle = p.locator(".sheet").filter({ has: target }).locator('.review-summary [data-testid$="-details"]');
      await expect(toggle, "a Details row").toHaveCount(1);
      await toggle.tap();
      const parts = p.locator(".review-fee-sheet-parts .review-fee-parts-total");
      await expect(parts, "more than one fee").toBeVisible();
      sum = (await parts.innerText()).replace(/\s+/g, " ").trim();
      await p.locator('.sheet[data-testid$="-details-sheet"] .sheet-close').tap();
      await expect(parts).toHaveCount(0);
      await settle(p);
    };
    try {
      await openPhone(page, FLOWS[name].scenario, "light", "&unlock=pin-nobio");
      await FLOWS[name].go(page);
    } finally {
      beforePress.at = null;
    }
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const pressed = (await pressedAt(page))!;
    expect(pressed.total).toMatch(/^Total\b.*\d/);
    expect(sum).not.toBe("");
    await expect(page.getByTestId("grant-sheet-line")).toHaveText(pressed.total);
    await expect(page.getByTestId("grant-sheet-line")).not.toHaveText(sum);
  });

test("a fees breakdown kept inside the review is never the step's line: the review's own total is", async ({ page }) => {
  beforePress.at = async (target) => {
    await target.page().locator(".sheet").filter({ has: target }).locator(".review-summary").evaluate((review) => {
      const list = document.createElement("dl");
      list.className = "detail-list review-summary-rows review-fee-sheet-parts";
      list.innerHTML = '<div class="detail-row review-summary-total"><dt class="detail-label">Fees</dt><dd class="detail-value">9.99 tDASH</dd></div>';
      review.append(list);
    });
  };
  try {
    await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
    await FLOWS.WithdrawSheet.go(page);
  } finally {
    beforePress.at = null;
  }
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
  const line = page.getByTestId("grant-sheet-line");
  await expect(line).toHaveText(/^Total, up to \d/);
  await expect(line).not.toContainText("9.99");
});

// What a step says is what its review said at the press, frozen: a review that says something else
// while the step shows (a quote read again) takes the step's place back, and nothing is authorised.
for (const [what, change] of [
  ["its total", (sheet: Element) => void (sheet.querySelector(".review-summary-total .detail-value")!.textContent = "9.99 tDASH")],
  ["what it approves", (sheet: Element) => sheet.querySelector("[data-step-summary]")!.setAttribute("data-step-summary", "Withdraw 9.99 tDASH")],
] as const)
  test(`a review whose ${what} changes while its PIN step shows takes the step's place back; nothing is authorised`, async ({ page }) => {
    await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
    await FLOWS.WithdrawSheet.go(page);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const pressed = (await pressedAt(page))!;
    await expect(page.getByTestId("grant-sheet-line")).toHaveText(pressed.total);
    await expect(page.getByTestId("grant-sheet-summary")).toContainText(/^Withdraw (about )?[\d.\u2009 ]+ tDASH/);
    await enterPin(page, "grant-sheet-pin", PIN.slice(0, 3));
    await page.locator(".sheet").filter({ has: page.getByTestId("grant-sheet") }).evaluate(change);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toHaveCount(0);
    await expect(page.getByTestId("withdraw-go")).toBeVisible();
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "grant" || c === "credits_withdraw").length)).toBe(0);
  });

test("a review read again with the same figures keeps its PIN step: what was typed stays and the PIN authorises once", async ({ page }) => {
  await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
  await FLOWS.WithdrawSheet.go(page);
  await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
  await enterPin(page, "grant-sheet-pin", PIN.slice(0, 3));
  // As while a quote is read again: its summary and its total gone for a moment, then back as they were.
  await page.locator(".sheet").filter({ has: page.getByTestId("grant-sheet") }).evaluate(async (sheet) => {
    const mark = sheet.querySelector<HTMLElement>("[data-step-summary]")!;
    const total = sheet.querySelector<HTMLElement>(".review-summary-total .detail-value")!;
    const [head, figure] = [mark.dataset.stepSummary!, total.textContent];
    const frame = () => new Promise((r) => requestAnimationFrame(r));
    mark.removeAttribute("data-step-summary");
    total.textContent = "";
    await frame();
    await frame();
    mark.dataset.stepSummary = head;
    total.textContent = figure;
    await frame();
  });
  await expect(page.getByTestId("grant-sheet-pin-dots")).toHaveAttribute("data-count", "3");
  await enterPin(page, "grant-sheet-pin", PIN.slice(3));
  await expect.poll(() => page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "credits_withdraw").length)).toBe(1);
});

// The line's figure is what the grant binds: the cap the press asked for, to the duff the review
// shows (a cap in credits shows truncated to the duff).
// Reviews whose Total is an estimate the grant does not bind are omitted from the PIN step.
const NO_LINE = new Set<string>();
const WITH_TOTAL = ["TransferSheet-coreToShielded", "TransferSheet-coreToPlatform", "TransferSheet-platformToCore", "TransferSheet-platformToShielded", "TopUpSheet-platform", "PayFromPlatform", "WithdrawSheet", "ShieldedSheet", "MoveMixedSheet", "ReturnToCoreSheet"];
for (const name of WITH_TOTAL)
  test(`${name}: the line's figure is the cap of the grant the press asked for`, async ({ page }, info) => {
    test.skip(info.project.name !== "iphone-webkit", "one phone");
    const flow = FLOWS[name];
    await openPhone(page, flow.scenario, "light", "&unlock=pin-nobio");
    await recordGrants(page);
    await flow.go(page);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const line = await page.getByTestId("grant-sheet-line").innerText();
    if (NO_LINE.has(name)) {
      expect(line.trim(), "an estimate is not the PIN's line").toBe("");
      return;
    }
    expect(line.trim(), "the step shows what the grant binds").not.toBe("");
    await enterPin(page, "grant-sheet-pin", PIN);
    await expect.poll(async () => (await grantAsks(page)).length).toBe(1);
    const [ask] = await grantAsks(page);
    const cap = (await askCap(page, ask.args)) ?? 0;
    info.annotations.push({ type: "cap", description: `${line} | cap ${cap} duffs` });
    // A cap in credits is shown rounded up to the duff, never below what the PIN binds.
    expect(lineDuffs(line), `"${line}" against the grant's cap`).toBe(Math.ceil(cap));
  });

// A total above a PIN pad is the grant's cap, or is not shown: whatever the review drew around the
// press, the line never names another figure.
const LINE_CASES: { name: string; at: (target: Locator) => Promise<void> }[] = [
  {
    // A second tap inside the review between the press and the request: it is not the press that asked.
    // (A total that changes after the press takes the step's place back: tested on its own below.)
    name: "a second tap before the request goes pending",
    at: async (target) => {
      await target.evaluate((button) => button.addEventListener("click", () => (button.closest(".sheet")!.querySelector(".sheet-title") as HTMLElement).click(), { once: true }));
    },
  },
  {
    // The request is asked more than 30 s after the press: the press no longer says what was pressed.
    name: "a request more than 30 s after the press",
    at: async (target) => {
      await target.evaluate((button) =>
        button.addEventListener(
          "click",
          () => {
            const now = performance.now.bind(performance);
            performance.now = () => now() + 31_000;
          },
          { once: true },
        ),
      );
    },
  },
  {
    // The review read a different total before the press: that figure is not what the grant binds.
    name: "a review that shows another total than the grant's cap",
    at: async (target) => {
      await target.evaluate((button) => {
        const value = button.closest(".sheet")!.querySelector(".review-summary-total .detail-value bdi")!;
        value.firstChild!.nodeValue = "9.99 tDASH";
      });
    },
  },
];
for (const c of LINE_CASES)
  test(`${c.name}: the step's line is the grant's cap, or there is none`, async ({ page }, info) => {
    test.skip(info.project.name !== "iphone-webkit", "one phone");
    beforePress.at = c.at;
    try {
      await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
      await recordGrants(page);
      await FLOWS.WithdrawSheet.go(page);
    } finally {
      beforePress.at = null;
    }
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const line = (await page.getByTestId("grant-sheet-line").innerText()).trim();
    await enterPin(page, "grant-sheet-pin", PIN);
    await expect.poll(async () => (await grantAsks(page)).length).toBe(1);
    const [ask] = await grantAsks(page);
    const cap = Math.ceil((ask.args.purposes ?? [ask.args.purpose!]).reduce((sum, p) => sum + capOf(p), 0));
    expect(line === "" || lineDuffs(line) === cap, `"${line}" against the grant's cap ${cap}`).toBe(true);
    expect(line).not.toContain("9.99");
  });

test("a review that changes between the press and its PIN step takes the step's place back", async ({ page }) => {
  beforePress.at = (target) => changeAtPress(target, "9.99 tDASH");
  try {
    await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
    await FLOWS.WithdrawSheet.go(page);
  } finally {
    beforePress.at = null;
  }
  const pressed = (await pressedAt(page))!;
  expect(pressed.total).toMatch(/^Total, up to 1\.845 tDASH$/);
  // The review did change under the press: the step that asked does not stay, the review is back.
  const review = page.locator(".sheet").filter({ has: page.getByTestId("withdraw-go") });
  await expect(review.locator(".review-summary-total .detail-value")).toContainText("9.99");
  await expect(page.getByTestId("grant-sheet-pin-keys")).toHaveCount(0);
  await expect(page.getByTestId("withdraw-go")).toBeVisible();
  expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "grant" || c === "credits_withdraw").length)).toBe(0);
});

// Every kind of wallet the fixture phone has, frame by frame from the press, at text ×1.3: the
// sheet's bottom edge never moves and it never gets shorter while its step is up. A PIN wallet's
// step takes the review's place from its first frame, its biometric ask included; any other
// wallet's step is drawn under its review, which stays on screen, with no height held, as on main.
const UNLOCKS = [
  { kind: "PIN without biometrics", extra: "&unlock=pin-nobio", pin: true },
  { kind: "PIN, biometric accepted", extra: "&unlock=pin&prompt=ok", pin: true },
  { kind: "PIN, biometric cancelled", extra: "&unlock=pin&prompt=cancel", pin: true },
  { kind: "PIN, no biometric on the phone", extra: "&unlock=pin&phoneLock=passcode", pin: true },
  { kind: "passphrase", extra: "&unlock=passphrase", pin: false },
  { kind: "passphrase with biometrics, cancelled", extra: "&unlock=biometric&prompt=cancel", pin: false },
  { kind: "phone-lock", extra: "&unlock=device&prompt=cancel", pin: false },
];
const PHONES = [
  { project: "android-chromium", w: 360, h: 740, extra: "&safeTop=24&safeBottom=16", os: "android" as Os },
  { project: "iphone-webkit", w: 390, h: 844, extra: "&safeTop=47&safeBottom=34", os: "ios" as Os },
];
for (const u of UNLOCKS)
  for (const name of ["WithdrawSheet", "Marketplace-buy", "TransferSheet-coreToShielded", "EditProfileSheet"])
    for (const phone of PHONES)
      test(`${name}, a ${u.kind} wallet, ${phone.w}×${phone.h} at text ×1.3: the sheet's bottom stays and it never gets shorter while its step is up`, async ({ page }, info) => {
        test.skip(info.project.name !== phone.project, `${phone.project} only`);
        test.setTimeout(120_000);
        const flow = FLOWS[name];
        if (flow.clock) await page.clock.setFixedTime(FIXTURE_NOW);
        await page.setViewportSize({ width: phone.w, height: phone.h });
        await openPhone(page, flow.scenario, "light", `${u.extra}${phone.extra}&textScale=1.3`, phone.os);
        await flow.go(page);
        await page.waitForTimeout(1_500);
        await settle(page);
        const id = (await pressedAt(page))!.id;
        const shown = await page.evaluate((id) => {
          const s = document.querySelector<HTMLElement>(`.sheet[data-testid="${id}"]`);
          const step = s?.querySelector<HTMLElement>('[data-testid="grant-sheet"]');
          const review = s ? [...s.querySelectorAll<HTMLElement>(":scope > .sheet-body > :not(.sheet-credential)")].some((e) => e.getClientRects().length > 0) : false;
          return { step: !!step, named: step?.hasAttribute("data-named") ?? false, review, held: s?.style.minHeight ?? "" };
        }, id);
        const { before, since } = await framesOf(page, id);
        const up = since.slice(0, Math.max(since.findIndex((f) => !f.step), 0) || since.length);
        if (up.length > 0) {
          expect(before, "the sheet as it was in the frame before its step").not.toBeNull();
          const heights = [before!, ...up].map((f) => f.bottom - f.top);
          const trace = heights.map(Math.round).join(" → ");
          for (const [i, f] of up.entries()) {
            expect(Math.abs(f.bottom - before!.bottom), `frame ${i + 1}: the bottom edge (${trace})`).toBeLessThanOrEqual(0.5);
            expect(heights[i + 1], `frame ${i + 1}: never shorter (${trace})`).toBeGreaterThanOrEqual(heights[i] - 0.5);
          }
        }
        if (!shown.step) return;
        if (u.pin) {
          expect(shown.named, "a PIN wallet's step takes the review's place").toBe(true);
          expect(shown.review, "the review gives way").toBe(false);
        } else {
          expect(shown.named, "another wallet's step is drawn under the review").toBe(false);
          expect(shown.review, "the review stays on screen").toBe(true);
          expect(shown.held, "no height is held for it").toBe("");
        }
      });

// A step open while the window changes size reports no error (a ResizeObserver loop), on every
// phone: the review, the step open, the window shorter, back to its height, then wider.
for (const [name, flow] of Object.entries(FLOWS)) {
  if (flow.pad) continue;
  test(`${name}: a window resized with its PIN step open reports no error`, async ({ page }) => {
    test.setTimeout(120_000);
    if (flow.clock) await page.clock.setFixedTime(FIXTURE_NOW);
    await page.addInitScript(() => {
      const w = window as unknown as { __errors: string[] };
      w.__errors = [];
      addEventListener("error", (e) => w.__errors.push(e.message));
    });
    const size = page.viewportSize()!;
    await openPhone(page, flow.scenario, "light", "&unlock=pin-nobio");
    const errors = async (phase: string) => {
      await page.waitForTimeout(400);
      await settle(page);
      expect(await page.evaluate(() => (window as unknown as { __errors: string[] }).__errors), phase).toEqual([]);
    };
    await errors("before the review");
    await flow.go(page);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await errors("the step open");
    await page.setViewportSize({ width: size.width, height: size.height - 60 });
    await errors("the window shorter");
    await page.setViewportSize(size);
    await errors("back to its height");
    await page.setViewportSize({ width: size.width + 30, height: size.height });
    await errors("wider");
  });
}

// Every family: what a step names is carried by its request from the press that started it. Each
// IPC call from the press on is held 800 ms, and meanwhile a real control is pressed elsewhere: a
// button outside every review, in a row marked as approving something else. A read the request
// waits on lands after that press: the step still says what the pressed review said.
for (const [name, flow] of Object.entries(FLOWS)) {
  if (flow.pad) continue;
  test(`${name}: a press elsewhere while its request starts leaves its step naming what the press approved`, async ({ page }, info) => {
    test.skip(info.project.name !== "iphone-webkit", "one phone");
    test.setTimeout(120_000);
    if (flow.clock) await page.clock.setFixedTime(FIXTURE_NOW);
    await openPhone(page, flow.scenario, "light", "&unlock=pin-nobio");
    beforePress.at = (target) =>
      target.evaluate((el) => {
        type Held = { __TAURI_INTERNALS__: { invoke: (c: string, a: unknown, o: unknown) => Promise<unknown> }; __gate?: Promise<void>; __pressSaid?: string; __gated?: boolean };
        const w = window as unknown as Held;
        if (!w.__gated) {
          w.__gated = true;
          const invoke = w.__TAURI_INTERNALS__.invoke;
          w.__TAURI_INTERNALS__.invoke = async (c, a, o) => {
            if (w.__gate) await w.__gate;
            return invoke(c, a, o);
          };
        }
        el.addEventListener(
          "click",
          () => {
            const sheet = el.closest(".sheet");
            const marks = sheet ? [...sheet.querySelectorAll<HTMLElement>("[data-step-summary]")] : [];
            const mark = el.closest<HTMLElement>("[data-step-summary]") ?? (marks.length === 1 ? marks[0] : null);
            w.__pressSaid = mark ? `${mark.dataset.stepSummary} ${mark.dataset.stepSummaryTail ?? ""}`.trim() : "";
            let open = () => {};
            w.__gate = new Promise<void>((r) => (open = r));
            setTimeout(() => {
              const row = document.createElement("div");
              row.setAttribute("data-step-summary", "Finish this transfer of 9.99 tDASH");
              row.setAttribute("data-step-summary-tail", "");
              const stray = document.createElement("button");
              stray.type = "button";
              stray.textContent = "Copy";
              row.append(stray);
              document.body.append(row);
              stray.click();
              row.remove();
            }, 300);
            setTimeout(() => (open(), (w.__gate = undefined)), 800);
          },
          { capture: true, once: true },
        );
      });
    try {
      await flow.go(page);
    } finally {
      beforePress.at = null;
    }
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const said = await page.getByTestId("grant-sheet-summary").evaluate((p) => `${p.querySelector(".pin-step-summary-head")?.textContent ?? ""} ${p.querySelector(".middle-cut")?.getAttribute("title") ?? ""}`.trim());
    const pressed = await page.evaluate(() => (window as unknown as { __pressSaid: string }).__pressSaid);
    expect(said).not.toBe("");
    expect(said).not.toContain("9.99");
    // A question that closed (a restore's destination) names its request in the flow's own words.
    if (pressed) expect(said).toBe(pressed);
  });
}

// A step asked from a row, a list or a question that closes before its grant is asked names what it
// approves all the same; a price or a payee never differs from what the press sent.
test.describe("a PIN step whose review is a row, a closed question or a field", () => {
  test.beforeEach(({}, info) => test.skip(info.project.name !== "iphone-webkit", "one phone"));
  const summary = (page: Page) => page.getByTestId("grant-sheet-summary");
  const openDetails = async (page: Page, pool: "shielded" | "platform") => {
    await page.getByTestId(`breakdown-${pool}`).tap();
    await settle(page);
    await page.getByTestId("balance-info-sheet").getByTestId("unfinished-details").tap();
    await expect(page.getByTestId("unfinished-row").first()).toBeVisible();
  };

  test("Details ▸ Finish on a transfer with no recovery question: the step names that transfer", async ({ page }) => {
    // A second restored "Add from Dash wallet" transfer: two, so they are listed in Details, each with its own Finish
    // (no recovery question for these). There before the app starts: Home reads them once.
    await page.addInitScript(() => {
      let fixture: typeof window.__dwFixture;
      Object.defineProperty(window, "__dwFixture", {
        configurable: true,
        get: () => fixture,
        set: (f: NonNullable<typeof window.__dwFixture>) => {
          const r = f.world.pending.recovery;
          r.locks.push({ ...r.locks[0], txid: "ab".repeat(32), duffs: 25_000_000 });
          fixture = f;
        },
      });
    });
    await openPhone(page, "paddr-recovery-restored", "light", "&unlock=pin-nobio");
    await openDetails(page, "platform");
    const row = page.getByTestId("unfinished-row").filter({ hasText: "0.25" });
    await row.getByTestId("unfinished-row-finish").tap();
    await expect(page.getByTestId("restore-destination")).toHaveCount(0);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toHaveText(/^Finish this transfer of 0\.25 tDASH$/);
  });

  test("the restore question, then a click on its sheet before the step: the step names the recovery confirmed", async ({ page }) => {
    await openPhone(page, "recovery-restored-mixed", "light", "&unlock=pin-nobio");
    await openDetails(page, "shielded");
    await page.getByTestId("unfinished-row-finish").first().tap();
    await expect(page.getByTestId("restore-destination")).toBeVisible();
    // The request waits on the lock's status; meanwhile the user taps the sheet that stays.
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("lock_status"));
    await page.getByTestId("restore-to-self").tap();
    await expect(page.getByTestId("restore-destination")).toHaveCount(0);
    await page.getByTestId("unfinished-sheet").locator(".sheet-title").tap();
    await release.evaluate((r) => r());
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toContainText(/^Recover 0\.50 tDASH/);
    await expect(summary(page)).toContainText("to your own Shielded balance");
  });

  test("Home ▸ Check again's question: the step of its own names the recovery confirmed", async ({ page }) => {
    await openPhone(page, "recovery-restored-mixed", "light", "&unlock=pin-nobio");
    await page.getByTestId("restored-checking-action").tap();
    await page.getByTestId("restore-to-self").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toContainText(/^Recover 0\.10 tDASH/);
  });

  test("List: the price submitted is the step's, and the field takes no edit until the listing settles", async ({ page }) => {
    await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
    await marketName(page, "alice");
    await page.getByTestId("marketplace-list").tap();
    const field = page.getByTestId("marketplace-list-price");
    await field.fill("5");
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("parse_amount"));
    await page.getByTestId("marketplace-list-confirm").tap();
    await expect(field).not.toBeEditable();
    await release.evaluate((r) => r());
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toContainText(/^List for 5 tDASH/);
  });

  test("a contact's payment: the step names the contact as the review tells two of one name apart", async ({ page }) => {
    await openPhone(page, FLOWS.PayFromBalance.scenario, "light", "&unlock=pin-nobio");
    await FLOWS.PayFromBalance.go(page);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const sub = (await page.getByTestId("pay-balance-payee").locator(".contact-row-username").textContent())!.trim();
    expect(sub).not.toBe("");
    const tail = await summary(page).locator(".middle-cut").getAttribute("title");
    expect(tail).toContain(sub);
  });

  test("restore with several transfers: each step names its own transfer, even when asked 31 s after the press", async ({ page }) => {
    await page.clock.install();
    await openPhone(page, "recovery-restored-mixed", "light", "&unlock=pin-nobio");
    await openDetails(page, "shielded");
    const finish = (amount: string) => page.getByTestId("unfinished-row").filter({ hasText: amount }).getByTestId("unfinished-row-finish");
    await finish("0.50").tap();
    await page.getByTestId("restore-to-self").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toContainText(/^Recover 0\.50 tDASH/);
    await page.getByTestId("grant-sheet-cancel").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toHaveCount(0);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("lock_status"));
    await finish("0.25").tap();
    await page.getByTestId("restore-to-self").tap();
    await page.clock.fastForward(31_000);
    await release.evaluate((r) => r());
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toContainText(/^Recover 0\.25 tDASH/);
    await expect(summary(page)).toContainText("to your own Shielded balance");
  });

  test("Recover's question: the step names the amount and the destination it confirmed", async ({ page }) => {
    await openPhone(page, "recovery-recoverable", "light", "&unlock=pin-nobio");
    await page.getByTestId("restored-recoverable-action").tap();
    const asked = (await page.getByTestId("recover-confirm-text").innerText()).replace(/\s+/g, " ");
    await page.getByTestId("recover-confirm-ok").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const said = (await summary(page).innerText()).replace(/\s+/g, " ");
    const figure = /\d[\d.,]*\s?tDASH/.exec(said)?.[0];
    expect(said).toMatch(/^Recover \d/);
    expect(asked).toContain(figure);
    await expect(summary(page)).toContainText("to your Platform balance");
  });

  test("a token send, whose review hosts no step: the sheet of its own names the amount and the recipient", async ({ page }) => {
    const to = "tdash1" + "q9".repeat(36);
    await openPhone(page, "dashpay-tokens", "light", "&unlock=pin-nobio");
    await fromMore(page, "profile");
    await page.getByTestId("profile-tokens-row").tap();
    await page.locator(`[data-testid=tokens-row][data-token="${TOKEN.gem}"]`).tap();
    await page.getByTestId("token-send").tap();
    await page.getByTestId("token-send-recipient").fill(to);
    await page.getByTestId("token-send-amount").tap();
    for (const key of ["1", "0", "0"]) await page.getByTestId(`amount-key-${key}`).tap();
    await page.getByTestId("token-send-review").tap();
    await expect(page.getByTestId("token-send-fee")).not.toContainText("…");
    await page.getByTestId("token-send-confirm").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toContainText(/^Send 100 /);
    expect(await summary(page).locator(".middle-cut").getAttribute("title")).toBe(`to ${to}`);
  });

  test("Home's Finish on a move left after a Transfer: the step names that move, never the Transfer it followed", async ({ page }) => {
    await openPhone(page, "shielded-nine-notes-stops", "light", "&unlock=pin-nobio");
    await page.getByTestId("shortcut-transfer").tap();
    await page.getByTestId("transfer-from").tap();
    await page.getByTestId("transfer-picker-shielded").tap();
    await page.getByTestId("transfer-max").tap();
    await page.getByTestId("transfer-continue").tap();
    await expect(page.getByTestId("shielded-quote")).toBeVisible();
    await page.getByTestId("shielded-go").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const transfer = await summary(page).innerText();
    await tapPin(page, "grant-sheet-pin", PIN);
    await expect(page.getByTestId("shielded-move-needsUser-action")).toBeVisible({ timeout: 20_000 });
    await page.getByTestId("shielded-move-needsUser-action").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toContainText(/^Move \d/);
    expect(await summary(page).innerText()).not.toBe(transfer);
  });

  test("the balance sheet's Finish on a payment waiting for its second step: the step names the payment", async ({ page }) => {
    await openPhone(page, "two-step-ready", "light", "&unlock=pin-nobio");
    await page.getByTestId("breakdown-core").tap();
    const row = page.getByTestId("balance-info-sheet").getByTestId("route-finish-row");
    const amount = (await row.locator(".route-finish-amount").innerText()).trim();
    await row.getByTestId("route-finish").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page)).toContainText(`Send ${amount}`);
  });

  // A press elsewhere while Finish all's read is held: a Copy in a row marked as finishing another
  // transfer. Finish all's step names what Finish all approves, never that row.
  test("Finish all, then a Copy in a marked row before its request is asked: the step names what Finish all approves", async ({ page }) => {
    await openPhone(page, "paddr-recovery-restored", "light", "&unlock=pin-nobio");
    await page.evaluate(() => {
      const r = window.__dwFixture!.world.pending.recovery;
      r.locks.push({ ...r.locks[0], txid: "ab".repeat(32), duffs: 25_000_000 });
    });
    await page.getByTestId("breakdown-platform").tap();
    await settle(page);
    const all = page.getByTestId("balance-info-sheet").getByTestId("unfinished-finishAll");
    await armed(all);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("registration_quote" as never));
    await all.tap();
    await page.evaluate(() => {
      const row = document.createElement("div");
      row.setAttribute("data-step-summary", "Finish this transfer of 0.50 tDASH");
      const copy = document.createElement("button");
      copy.type = "button";
      copy.textContent = "Copy";
      row.append(copy);
      document.body.append(row);
      copy.click();
      row.remove();
    });
    await release.evaluate((r) => r());
    await expect(summary(page)).toContainText(/^Finish transfers, up to \d/, { timeout: 20_000 });
    await expect(summary(page)).not.toContainText("Finish this transfer");
  });

  for (const [wallet, unlock] of [["a PIN", "&unlock=pin-nobio"], ["a PIN with biometrics, cancelled", "&unlock=pin&prompt=cancel"]] as const) {
    for (const [what, scenario, action, said] of [
      ["a registration's Finish transfers", "dashpay-registration-needs-finish", "registration-finish", /^Finish transfers, up to \d/],
      ["a registration's Continue", "dashpay-registration-paused", "registration-continue", /^Continue registration, up to \d/],
    ] as const)
      test(`${what} on ${wallet} wallet: its step opens and names what it approves`, async ({ page }) => {
        await openPhone(page, scenario, "light", unlock);
        await tab(page, "contacts");
        const go = page.getByTestId(action);
        await expect(go).toBeVisible({ timeout: 30_000 });
        await armed(go);
        await go.tap();
        // A cancelled biometric leaves its step on its button, the PIN a tap away.
        await expect(summary(page)).toContainText(said, { timeout: 20_000 });
      });
    test(`Platform's Finish all on ${wallet} wallet: its step opens and names the most it approves`, async ({ page }) => {
      await openPhone(page, "paddr-recovery-restored", "light", unlock);
      await page.evaluate(() => {
        const r = window.__dwFixture!.world.pending.recovery;
        r.locks.push({ ...r.locks[0], txid: "ab".repeat(32), duffs: 25_000_000 });
      });
      await page.getByTestId("breakdown-platform").tap();
      await settle(page);
      const go = page.getByTestId("balance-info-sheet").getByTestId("unfinished-finishAll");
      await armed(go);
      await go.tap();
      await expect(summary(page)).toContainText(/^Finish transfers, up to \d/, { timeout: 20_000 });
    });
  }

  test("an app's signing request: the step names what the review says it signs", async ({ page }) => {
    await openPhone(page, "dashpay-registered", "light", "&unlock=pin-nobio");
    await page.getByTestId("hero").waitFor();
    await page.evaluate((id) => window.__dwFixture!.deliverLinks([{ kind: "appSign", linkId: id, returnsTo: null }]), SIGN_LINKS.ok);
    await page.locator("[data-testid=sign-body]:not([data-phase=loading])").waitFor();
    const said = (await page.getByTestId("sign-summary").textContent())!.trim();
    await page.getByTestId("sign-approve").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(summary(page).locator(".pin-step-summary-head")).toHaveText(said);
  });

  test("App Connect: the step names the app as its review does, quoted", async ({ page }) => {
    await openPhone(page, FLOWS.AppConnectSheet.scenario, "light", "&unlock=pin-nobio");
    await FLOWS.AppConnectSheet.go(page);
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const tail = (await summary(page).locator(".middle-cut").getAttribute("title"))!;
    expect(tail).toMatch(/^to “.+”$/);
    expect(squash(await page.getByTestId("connect-sheet").innerText())).toContain(squash(tail.slice(4, -1)));
  });

  // A money review that says something else while its PIN is checked (a quote read again): the grant
  // the PIN brought is revoked and nothing is sent; the step goes back to the review.
  test("Withdraw: a review that changes while its PIN is checked: its grant is revoked and nothing is sent", async ({ page }) => {
    await openPhone(page, FLOWS.WithdrawSheet.scenario, "light", "&unlock=pin-nobio");
    await balanceSheet(page, "profile-withdraw");
    await page.getByTestId("withdraw-next").tap();
    await expect(page.getByTestId("withdraw-quote")).toBeVisible();
    await page.getByTestId("withdraw-go").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    const from = await page.evaluate(() => window.__dwFixture!.calls.length);
    const release = await page.evaluateHandle(() => window.__dwFixture!.hold("authorize"));
    await enterPin(page, "grant-sheet-pin", PIN);
    await page.evaluate(() => {
      for (const m of document.querySelectorAll("[data-step-summary]")) m.setAttribute("data-step-summary", "Withdraw 9.99 tDASH");
    });
    await release.evaluate((f) => f());
    await expect(page.getByTestId("grant-sheet")).toHaveCount(0, { timeout: 20_000 });
    await expect.poll(() => page.evaluate((from) => window.__dwFixture!.calls.slice(from).filter((c) => c === "authorize" || c === "revoke_grant" || c === "credits_withdraw"), from), { timeout: 20_000 }).toEqual(["authorize", "revoke_grant"]);
    await page.waitForTimeout(500);
    expect(await page.evaluate(() => window.__dwFixture!.calls.filter((c) => c === "credits_withdraw"))).toEqual([]);
  });

  // An outcome screen's Finish (a top-up's, an add to Platform's, a refused add's) starts a request
  // from a screen with no review: its step names the transfer it finishes, on both PIN wallets.
  const pinThrough = async (page: Page) => {
    const keys = page.getByTestId("grant-sheet-pin-keys");
    await expect(page.getByTestId("grant-sheet-pin-key-1")).toBeEnabled({ timeout: 20_000 });
    await enterPin(page, "grant-sheet-pin", PIN);
    await expect(keys).toHaveCount(0, { timeout: 20_000 });
  };
  const pressWhenArmed = async (target: Locator) => {
    await expect(target).toBeVisible({ timeout: 20_000 });
    await armed(target);
    await target.tap();
  };
  for (const [wallet, unlock] of [["a PIN", "&unlock=pin-nobio"], ["a PIN with biometrics, cancelled", "&unlock=pin&prompt=cancel"]] as const) {
    const OUTCOMES: [string, string, (page: Page) => Promise<void>, string, RegExp][] = [
      [
        "a top-up's outcome",
        "dashpay-short-pending",
        async (page) => {
          await fromMore(page, "profile");
          await page.getByTestId("profile-edit").tap();
          await page.getByTestId("edit-profile-name").fill("Alice L.");
          await pressWhenArmed(page.getByTestId("edit-profile-save"));
          await pinThrough(page);
          await pressWhenArmed(page.getByTestId("topup-pay"));
          await pinThrough(page);
        },
        "topup-finish",
        /^Finish this transfer of \d[\d.]* tDASH$/,
      ],
      [
        "an add to Platform's outcome",
        "paddr-fund-approval-ended",
        async (page) => {
          await openTransfer(page, "coreToPlatform");
          await page.getByTestId("transfer-amount").fill("0.5");
          await page.getByTestId("transfer-continue").tap();
          await pressWhenArmed(page.getByTestId("platform-fund-go"));
          await pinThrough(page);
        },
        "platform-fund-outcome-finish",
        /^Finish this transfer of 0\.50+ tDASH$/,
      ],
      [
        "a refused add to Platform",
        "paddr-fund-resume-ended",
        async (page) => {
          await page.getByTestId("breakdown-platform").tap();
          await pressWhenArmed(page.getByTestId("balance-info-sheet").getByTestId("pending-finish"));
          await pinThrough(page);
          await expect(page.getByTestId("platform-fund-refusal")).toBeVisible({ timeout: 20_000 });
        },
        "platform-fund-refused-finish",
        /^Finish this transfer of 0\.50+ tDASH$/,
      ],
    ];
    for (const [name, scenario, reach, finish, words] of OUTCOMES)
      test(`${wallet}: ${name} Finish opens a step that names the transfer it finishes`, async ({ page }) => {
        test.setTimeout(120_000);
        const errors: string[] = [];
        page.on("pageerror", (e) => errors.push(e.message));
        await openPhone(page, scenario, "light", unlock);
        await reach(page);
        await pressWhenArmed(page.getByTestId(finish));
        await expect(summary(page)).toHaveText(words, { timeout: 20_000 });
        if (unlock.includes("nobio")) await pinThrough(page);
        await expect(page.locator("body")).not.toContainText("Something went wrong");
        expect(errors).toEqual([]);
      });
  }

  // A step nothing named (an empty summary is no summary) is drawn as on main: its pad under the
  // review, which stays on screen.
  test("a step nothing named: its pad is drawn with the review still on screen, as on main, and the run records it", async ({ page }, info) => {
    await openPhone(page, FLOWS.WithdrawSheet.scenario, "light", "&unlock=pin-nobio");
    await balanceSheet(page, "profile-withdraw");
    await page.getByTestId("withdraw-next").tap();
    await expect(page.getByTestId("withdraw-quote")).toBeVisible();
    await page.evaluate(() => {
      for (const m of document.querySelectorAll("[data-step-summary]")) m.removeAttribute("data-step-summary");
    });
    await page.getByTestId("withdraw-go").tap();
    await expect(page.getByTestId("grant-sheet-pin-keys")).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId("grant-sheet-summary")).toHaveCount(0);
    await expect(page.getByTestId("withdraw-quote")).toBeVisible();
    await expect(page.getByTestId("grant-sheet")).not.toHaveAttribute("data-named");
    // Recorded for the specs' check (./unnamed.ts), which this test expects.
    const recorded = await page.evaluate(() => (globalThis as { __dwUnnamedSteps?: string[] }).__dwUnnamedSteps ?? []);
    expect(recorded).toHaveLength(1);
    expect(recorded[0]).toMatch(/^platformOp@/);
    info.annotations.push({ type: UNNAMED_EXPECTED, description: recorded[0] });
  });
});
