// TransferSheet error fallback: every Transfer route renders one neutral fallback with
// Check Activity, Close and Copy details (never Try again), localized across all shipped locales,
// and closing from the fallback hides the sheet without cancelling, resetting or duplicating any
// route flow (including in-flight Mixing or Platform transfers).

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ui } from "../app/ui";
import { MixAmountFlow, resetMixAmounts, type MixAmountApi } from "../coinjoin/mixAmount";
import { SheetErrorFallback } from "../components/ErrorBoundary";
import { t } from "../i18n";
import { said, TRANSLATED } from "../i18n/testing";
import { PlatformFundFlow, resetPlatformFunds, type PlatformFundApi } from "../platform/fund";
import { PlatformMoveFlow, resetPlatformMoves, type PlatformMoveApi } from "../platform/move";
import { PlatformShieldFlow, resetPlatformShields, type PlatformShieldApi } from "../platform/shield";
import { resetShielded, ShieldedFlow, type ShieldedApi } from "../shielded/flow";
import { resetTransfers, TransferModel, type Pools, type TransferApi } from "../transfer/model";
import { sourceBound, transferToMixing, TransferEndpoints } from "./TransferSheet";

const initialUi = ui.get();

afterEach(() => {
  ui.set(initialUi);
  resetTransfers();
  resetPlatformFunds();
  resetPlatformMoves();
  resetPlatformShields();
  resetShielded();
  resetMixAmounts();
});

function fakeTransferApi(overrides: Partial<TransferApi & MixAmountApi> = {}) {
  const base = {
    coinjoinSettings: vi.fn(async () => ({
      enabled: true,
      targetAmountDash: 10,
      rounds: 4,
      multisession: false,
      denomsGoal: 50,
      denomsHardCap: 300,
    })),
    coinjoinLimits: vi.fn(async () => ({
      minRounds: 2,
      maxRounds: 16,
      minAmountDash: 1,
      maxAmountDash: 21000,
      minMixingBalance: 100_000,
      maxCollateralAmount: 400_000,
      denominations: [100_000_000, 10_000_000, 1_000_000, 100_000],
    })),
    coinjoinStatus: vi.fn(async () => ({
      state: "idle" as const,
      unavailable: null,
      balances: {
        plainMixable: 500_000_000,
        fullyMixed: 0,
        mixableUnfinished: 0,
        poolBalance: 0,
        mixedBalance: 0,
        mixingBalance: 0,
        coinjoinAccount: 0, coinjoinMovable: 0,
        heldFromMixing: 0, heldReturnable: 0,
      },
    })),
    setMixingTarget: vi.fn(async () => null),
    startMixing: vi.fn(async () => null),
    listWallets: vi.fn(async () => [{ walletId: "w1", watchOnly: false }]),
    shieldQuote: vi.fn(),
    platformFundQuote: vi.fn(),
    platformShieldQuote: vi.fn(),
    authorize: vi.fn(),
    revokeGrant: vi.fn(async () => null),
    lockStatus: vi.fn(async () => ({ state: "unlocked" as const, encrypted: true, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] })),
    paymentAuthentication: vi.fn(async () => true),
    unlock: vi.fn(),
    unlockMixingOnly: vi.fn(),
    ...overrides,
  };
  return base as unknown as TransferApi & PlatformFundApi & PlatformMoveApi & PlatformShieldApi & ShieldedApi & MixAmountApi;
}

describe("Transfer endpoints", () => {
  const pools: Pools = {
    core: 300_000_000,
    mixing: { duffs: 1_000_000 },
    shielded: { active: true, syncing: false, duffs: 125_000_000 },
    platform: { duffs: 40_000_000, dust: false, dustText: "", block: null, waitingText: "" },
  };
  const fmt = (duffs: number) => `${(duffs / 1e8).toFixed(8)} DASH`;
  const render = (t: TransferModel, receive: number | null = null) => renderToStaticMarkup(createElement(TransferEndpoints, { t, pools, fmt, receive }));
  const picker = (t: TransferModel) => render(t).split("<ul")[1];

  function model() {
    const api = fakeTransferApi();
    const flows = {
      shielded: new ShieldedFlow(api, "w1"),
      fund: new PlatformFundFlow(api, "w1"),
      move: new PlatformMoveFlow(api, "w1"),
      platformShield: new PlatformShieldFlow(api, "w1"),
      mix: new MixAmountFlow(api, "w1"),
    };
    const transfer = new TransferModel(flows, api, "w1");
    transfer.start("coreToShielded");
    return transfer;
  }

  it("lists each end's balances in a menu, the chosen one checked", () => {
    const transfer = model();
    transfer.togglePicker("to");
    const to = picker(transfer);
    expect(to).toContain('data-testid="transfer-picker"');
    expect(to).not.toContain("Hold Dash for private payments.");
    expect(to).toContain("1.25000000 DASH");
    expect(to).toContain("0.40000000 DASH");
    expect(to).toMatch(/data-testid="transfer-picker-shielded" aria-pressed="true"/);
    // #2266: a move to Platform never reads as an identity top-up: its option is its name and balance only.
    const platformOption = to.split('data-testid="transfer-picker-platform"')[1].split("</button>")[0].replace(/<[^>]*>/g, "").replace(/^[^>]*>/, "");
    expect(platformOption).not.toMatch(/top up|identity/i);
    expect(platformOption).toBe("Platform0.40000000 DASH");

    transfer.togglePicker("from");
    const from = picker(transfer);
    expect(from).toContain("3.00000000 DASH");
    expect(from).toContain("1.25000000 DASH");
    expect(from).toContain("0.40000000 DASH");
    expect(from).not.toContain('disabled=""');
  });

  it("does not list Mixing when CoinJoin is disabled", () => {
    const transfer = model();
    transfer.togglePicker("to");
    const html = renderToStaticMarkup(createElement(TransferEndpoints, { t: transfer, pools: { ...pools, toMixing: false }, fmt, receive: null }));
    expect(html).not.toContain('data-testid="transfer-picker-mixing"');
  });

  it("does not list Mixing while CoinJoin settings are unread", () => {
    const transfer = model();
    transfer.togglePicker("to");
    const html = renderToStaticMarkup(createElement(TransferEndpoints, { t: transfer, pools: { ...pools, toMixing: undefined }, fmt, receive: null }));
    expect(html).not.toContain('data-testid="transfer-picker-mixing"');
  });

  it("does not offer an empty balance as the source", () => {
    const transfer = model();
    transfer.togglePicker("from");
    const empty: Pools = { ...pools, platform: { ...pools.platform!, duffs: 0 } };
    const from = renderToStaticMarkup(createElement(TransferEndpoints, { t: transfer, pools: empty, fmt, receive: null })).split("<ul")[1];
    expect(from).toMatch(/data-testid="transfer-picker-platform" aria-pressed="false" disabled=""/);
    expect(from).not.toMatch(/data-testid="transfer-picker-shielded"[^>]*disabled=""/);
  });

  it("To's second line is its own balance until an amount is available, then what arrives", () => {
    const transfer = model();
    const empty = render(transfer);
    expect(empty).toContain('<span class="transfer-end-label">To</span><span class="transfer-end-pool">Shielded</span><span class="transfer-end-balance"><bdi dir="ltr">1.25000000 DASH</bdi></span>');
    expect(empty).not.toMatch(/data-testid="transfer-to"[^>]*aria-label=/);
    expect(empty).not.toContain("+0.00000000 DASH");
    expect(render(transfer, 50_000_000)).toContain('<span class="transfer-end-balance"><bdi dir="ltr">+0.50000000 DASH</bdi></span>');
  });

  it("names an unknown To balance in words, its dash hidden", () => {
    const unknown = renderToStaticMarkup(createElement(TransferEndpoints, { t: model(), pools: { ...pools, shielded: null }, fmt, receive: null }));
    expect(unknown).toContain('<span class="transfer-end-pool">Shielded</span><span class="transfer-end-balance"><span aria-hidden="true">—</span><span class="sr-only">balance not known</span></span>');
    expect(unknown).not.toMatch(/data-testid="transfer-to"[^>]*aria-label=/);
  });

  it("excludes the current source from To and uses the existing fallback when From changes", () => {
    const transfer = model();
    transfer.togglePicker("to");
    expect(picker(transfer)).not.toContain('data-testid="transfer-picker-core"');
    expect(picker(transfer)).toContain('data-testid="transfer-picker-shielded"');

    transfer.pick("from", "shielded", pools);
    expect(transfer.route).toBe("shieldedToCore");
    transfer.togglePicker("to");
    expect(picker(transfer)).not.toContain('data-testid="transfer-picker-shielded"');
    expect(picker(transfer)).toMatch(/data-testid="transfer-picker-core" aria-pressed="true"/);
  });
});

describe("Transfer CoinJoin destination availability", () => {
  const settings = { enabled: true, targetAmountDash: 10, rounds: 4, multisession: false, denomsGoal: 50, denomsHardCap: 300 };

  it.each([
    ["phone never asked", true, false, undefined, false, false, false],
    ["phone never asked while its Mixing form stays open", true, false, settings, false, true, true],
    ["enabled", false, true, settings, false, true, false],
    ["disabled", false, true, { ...settings, enabled: false }, false, false, false],
    ["pending", false, true, undefined, false, undefined, false],
    ["failed without cached data", false, true, undefined, true, undefined, false],
    ["failed with cached enabled data", false, true, settings, true, true, false],
  ] as const)("handles %s settings", (_name, phone, asked, data, isError, expected, keepMixing) => {
    expect(transferToMixing(phone, asked, { data, isError }, keepMixing)).toBe(expected);
  });
});

describe("TransferSheet error fallback", () => {
  it("renders one neutral fallback with Check Activity, Close and Copy details, omitting Try again", () => {
    const html = renderToStaticMarkup(
      createElement(SheetErrorFallback, {
        scope: "sheet:transfer",
        error: new TypeError("corrupt transfer state"),
        componentStack: "\n    at TransferSheetDialog",
        message: t("app.errorBoundary.transferMessage"),
        primaryAction: {
          label: t("app.errorBoundary.checkActivity"),
          testId: "sheet-error-activity",
          onClick: () => undefined,
        },
        onReload: null,
        onClose: () => undefined,
      }),
    );

    expect(html).toContain("Something went wrong showing this transfer. Check Activity to see whether it was sent.");
    expect(html).toContain("Check Activity");
    expect(html).toContain('data-testid="sheet-error-activity"');
    expect(html).toContain('data-testid="sheet-error-close"');
    expect(html).toContain('data-testid="sheet-error-copy"');
    expect(html).not.toContain('data-testid="sheet-error-reload"');
    expect(html).not.toContain("Try again");
    expect(html).not.toContain("Transfer submitted");
    expect(html).not.toContain("corrupt transfer state");
  });

  it("localizes transfer fallback and lock-failure copy in every shipped locale", () => {
    expect(TRANSLATED.length).toBeGreaterThanOrEqual(11);
    for (const { tag } of TRANSLATED)
      for (const key of ["app.errorBoundary.transferMessage", "app.errorBoundary.checkActivity"]) expect(said(tag, key), `${tag} ${key}`).not.toBe(said("en", key));
  });

  it("hideAfterError closes Transfer without resetting an in-flight Dash wallet -> Mixing operation", async () => {
    let resolveStart!: () => void;
    const api = fakeTransferApi({
      startMixing: vi.fn(
        () =>
          new Promise<null>((resolve) => {
            resolveStart = () => resolve(null);
          }),
      ),
    });
    const flows = {
      shielded: new ShieldedFlow(api, "w1"),
      fund: new PlatformFundFlow(api, "w1"),
      move: new PlatformMoveFlow(api, "w1"),
      platformShield: new PlatformShieldFlow(api, "w1"),
      mix: new MixAmountFlow(api, "w1"),
    };
    const model = new TransferModel(flows, api, "w1");

    model.start("coreToMixing");
    flows.mix.setText("2");
    const starting = flows.mix.start(200_000_000, 500_000_000, (d) => `${d / 1e8} DASH`);
    await vi.waitFor(() => expect(api.startMixing).toHaveBeenCalledTimes(1));
    expect(flows.mix.busy).toBe(true);
    expect(model.shown).toBe(true);

    // Closing from the error fallback must hide Transfer without calling mix.reset().
    model.hideAfterError();
    expect(model.shown).toBe(false);
    expect(flows.mix.busy).toBe(true);
    expect(flows.mix.text).toBe("2");

    // The in-flight mixing start finishes cleanly with its original generation intact.
    resolveStart();
    expect(await starting).toBe(true);
    expect(flows.mix.started).toBe(true);
    expect(api.startMixing).toHaveBeenCalledTimes(1);
  });

  it("hideAfterError hides active Platform/Shielded flows without cancelling grants or resetting done/refused state", () => {
    const api = fakeTransferApi();
    const flows = {
      shielded: new ShieldedFlow(api, "w1"),
      fund: new PlatformFundFlow(api, "w1"),
      move: new PlatformMoveFlow(api, "w1"),
      platformShield: new PlatformShieldFlow(api, "w1"),
      mix: new MixAmountFlow(api, "w1"),
    };
    const model = new TransferModel(flows, api, "w1");
    const cancelFundGrant = vi.spyOn(flows.fund.grants, "cancel");
    const cancelMoveGrant = vi.spyOn(flows.move.grants, "cancel");
    const cancelShieldGrant = vi.spyOn(flows.platformShield.grants, "cancel");
    const cancelShieldedGrant = vi.spyOn(flows.shielded.grants, "cancel");

    model.start("coreToPlatform");
    flows.fund.step = "done";
    expect(model.shown).toBe(true);

    model.hideAfterError();
    expect(model.shown).toBe(false);
    expect(flows.fund.open).toBe(false);
    expect(flows.fund.step).toBe("done");
    expect(cancelFundGrant).not.toHaveBeenCalled();

    // Also preserve refused state and Pay's independent Shielded send sheet.
    flows.shielded.begin("send");
    model.start("platformToCore");
    flows.move.step = "refused";
    model.hideAfterError();
    expect(model.shown).toBe(false);
    expect(flows.move.open).toBe(false);
    expect(flows.move.step).toBe("refused");
    expect(flows.shielded.open).toBe(true);
    expect(cancelMoveGrant).not.toHaveBeenCalled();
    expect(cancelShieldGrant).not.toHaveBeenCalled();
    expect(cancelShieldedGrant).not.toHaveBeenCalled();
  });
});

describe("the figure that bounds a move before its quote", () => {
  const pools: Pools = {
    core: 300_000_000,
    shielded: { active: true, syncing: false, duffs: 125_000_000 },
    platform: { duffs: 40_000_000, dust: false, dustText: "", block: null, waitingText: "" },
  };

  it("is the Dash wallet's, and Shielded's once it has settled", () => {
    expect(sourceBound("core", pools)).toBe(300_000_000);
    expect(sourceBound("shielded", pools)).toBe(125_000_000);
  });

  it("is none while Shielded syncs: the wait is the reason, not a figure not yet read", () => {
    expect(sourceBound("shielded", { ...pools, shielded: { active: true, syncing: true, wait: "syncing", duffs: 125_000_000 } })).toBeNull();
  });

  it("is none from Platform: its figure is what a withdrawal can take, and a Shield's Max can come to more", () => {
    // The engine's withdrawal keeps back its fee bound and caps at 500 DASH; a Shield keeps back twice its pool fee:
    // with Platform showing 0.40, a Shield's Max can be 0.40 and 74,800 duffs. Only the quote can say.
    expect(sourceBound("platform", pools)).toBeNull();
  });
});
