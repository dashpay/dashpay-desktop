// Every coin held until a rescan: the engine refuses the coin list, Max and every spend with
// rescanFirst. The Dash wallet's empty states and refusals name the hold.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IpcBackend } from "../api/tauri";
import { routesToRepair, topUpErrorText } from "../dashpay/topup";
import { topUpSources, type SourceInputs } from "../dashpay/topupSource";
import { installFixture } from "../fixture";
import { FIXTURE_WALLET_ID as A } from "../fixture/scenarios";
import { t } from "../i18n";
import { appError } from "../onboarding/testWorld";
import { fundErrorText } from "../platform/fund";
import { sendErrorText } from "../screens/pay/model";
import { shieldedErrorText } from "../shielded/flow";
import { coreUnavailable, type Pools } from "./model";

const HELD = () => t("app.rescanHold.text");
const refused = appError("tx_action_refused", { kind: "txAction", refusal: "rescanFirst", walletId: null }, "Run Rescan from block 100 or earlier before spending.");
const fmt = (n: number | string) => String(n);

// The coin list's read was refused: no rows.
const pools = (patch: Partial<Pools> = {}): Pools => ({ core: 0, coreCoinRows: undefined, shielded: { active: true, syncing: false, duffs: 0 }, platform: null, ...patch });

const sources = (patch: Partial<SourceInputs>): SourceInputs => ({
  coreDuffs: undefined,
  platform: null,
  hold: null,
  shieldedDuffs: null,
  amount: fmt,
  discreet: false,
  ...patch,
});

beforeEach(() => {
  vi.stubGlobal("window", globalThis);
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

describe("Dash wallet coins held until a rescan", () => {
  it("Transfer (shield, Add to Platform) names the hold when the coin list is refused", () => {
    expect(coreUnavailable(pools({ rescanHold: true }), fmt)).toBe(HELD());
    expect(coreUnavailable(pools(), fmt)).toBeNull();
  });

  it("Transfer says how much is locked or held when nothing is free, and where to unlock what the person locked", () => {
    const row = { amount: 200, coinjoinDenominated: false, reserved: false, userLocked: false, dustLocked: false, masternodeHeld: false, coinjoinAccount: false, pendingUnproven: false, excluded: null, confirmations: 6, instantLocked: false };
    const said = (...coins: object[]) => coreUnavailable(pools({ coreCoinRows: coins.map((c) => ({ ...row, ...c })) as unknown as Pools["coreCoinRows"] }), fmt);
    const [locked, reserved, dust] = [{ userLocked: true }, { amount: 300, reserved: true }, { amount: 5, userLocked: true, dustLocked: true }];
    const UNLOCK = "You can unlock coins in Coin selection.";
    expect(said(locked)).toBe(`200 stays in your Dash wallet because it's locked or held. ${UNLOCK}`);
    expect(said(reserved)).toBe("300 stays in your Dash wallet because it's locked or held.");
    expect(said(locked, reserved, dust)).toBe(`500 stays in your Dash wallet because it's locked or held. ${UNLOCK}`);
    // One that dust protection keeps out is nothing at all.
    expect(said(dust)).toBe("Nothing in your Dash wallet to move yet.");
    expect(said({ excluded: "pendingUnproven" })).toBe("Your Dash is locked or held for another payment.");
    // What a masternode or a payment holds too can't be unlocked.
    for (const also of [{ masternodeHeld: true }, { reserved: true }]) expect(said({ ...locked, ...also })).toBe("200 stays in your Dash wallet because it's locked or held.");
    // Beside mixed coins it is still said; a coin on the CoinJoin account is none of it.
    expect(said(locked, { coinjoinDenominated: true })).toBe(said(locked));
    expect(said({ ...locked, coinjoinAccount: true })).toBe("No Dash is available to move yet.");
    // Dash that arrives comes first: it can move soon.
    expect(said(locked, { confirmations: 0 })).toBe("Your Dash is still confirming. You can move it in a moment.");
    expect(said({ coinjoinDenominated: true }, { confirmations: 0 })).toBe("Your Dash is still confirming. You can move it in a moment.");
  });

  it("the top-up's Dash wallet source names the hold, and its refusal routes to Repair", () => {
    expect(topUpSources(sources({ coreHeld: true }))[0]).toMatchObject({ source: "core", reason: HELD() });
    expect(topUpSources(sources({}))[0].reason).toBeNull();
    expect(topUpErrorText(refused, fmt)).toBe(HELD());
    expect(routesToRepair(refused)).toBe(true);
  });

  it("a send, Max, shield or Add to Platform refused until a rescan names the hold", () => {
    expect(sendErrorText(refused, "test")?.text).toBe(HELD());
    expect(shieldedErrorText(refused, fmt, fmt, "add")).toBe(HELD());
    expect(fundErrorText(refused, fmt, fmt)).toBe(HELD());
  });

  it("in the fixture, as in the engine: coins withheld, and the coin list and Max refused", async () => {
    const fixture = installFixture({ scenario: "coins-held-for-rescan" });
    const b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
    const balance = (await b.listWallets()).find((w) => w.walletId === A)?.balances;
    expect(balance?.withheld).toBeGreaterThan(0);
    expect(balance?.confirmed).toBe(0);
    const coins = await b.utxos(A, { includeLocked: true, fullyMixedOnly: false, minConfirmations: null }).catch((e: unknown) => e);
    expect(coins).toMatchObject({ code: "tx_action_refused", data: { kind: "txAction", refusal: "rescanFirst" } });
    const max = await b.maxSpendable(A, { kind: "any" }, { kind: "perKb", duffsPerKb: 1000 }).catch((e: unknown) => e);
    expect(sendErrorText(max, "test")?.text).toBe(HELD());
  });
});
