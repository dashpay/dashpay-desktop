// The R3 restore holds in the renderer (Q92 H1, H2 and the RESTORED money gate): a held coin is shown
// with MG's pendingUnproven line but never offered and never counted as spendable; restoredHint shows
// above the abandon confirm only while the payment holds its hold; while RESTORED is set the money
// gate's line stands in for Abandon, and the engine refuses it.

import { clearMocks } from "@tauri-apps/api/mocks";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import * as cmd from "../api/generated/commands";
import type { TxDetailExtrasInfo, Utxo } from "../api/generated/types";
import { BackendContext, keys } from "../api/queries";
import { setRestoreFinishing } from "../api/restoreGate";
import { isRestored } from "../api/storeOpen";
import { CoinTable } from "../components/coins";
import { display } from "../format/display";
import { coreSubtitle, homeBalance } from "../format/homeBalance";
import { installFixture } from "../fixture/index";
import { FIXTURE_WALLET_ID as W, RESTORE_HELD_TXID as P } from "../fixture/scenarios";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { t } from "../i18n";
import { CoinSelectionModel } from "../tools/coins";
import { notSelectable, outpointKey } from "./pay/model";
import { abandonHint, actionOffer, actionProblem, Actions } from "./TxDetailSheet";
import { payWithCoinsOffered } from "./tools/CoinSelection";

const PENDING_UNPROVEN =
  "This coin isn't spendable until the payment that sent it confirms.";
const RESTORED_HINT =
  "This payment was pending before the upgrade and hasn't confirmed since.";
const ALL_COINS = { includeLocked: true, fullyMixedOnly: false, minConfirmations: null };
const SHOWN = display({ unit: "dash", decimalDigits: 2 }, { kind: "testnet", dirName: "testnet", unitName: "tDASH" });
const escaped = (text: string) => text.replace(/&/g, "&amp;").replace(/'/g, "&#x27;").replace(/"/g, "&quot;");
const coinRow = (html: string, { outpoint }: Utxo) => new RegExp(`<tr data-testid="coin-${outpoint.txid.slice(0, 8)}-${outpoint.vout}"[^>]*>(.*?)</tr>`).exec(html)?.[1] ?? "";

beforeEach(() => vi.stubGlobal("window", globalThis));
afterEach(() => {
  ui.set({ theme: null, prefs: DEFAULT_PREFS });
  clearMocks();
  vi.unstubAllGlobals();
});

const coinsOf = () => cmd.utxos(W, ALL_COINS);
const heldCoin = async () => (await coinsOf()).find((u) => u.outpoint.txid === P)!;

describe("a coin a restored payment still holds (H1)", () => {
  it("is shown as Pending with MG's line as its tooltip and description, its checkbox off, in both coin tables and themes", async () => {
    installFixture({ scenario: "restore-holds" });
    const coins = await coinsOf();
    const held = coins.find((u) => u.outpoint.txid === P);
    expect(held).toBeDefined();
    expect(held!.pendingUnproven).toBe(true);
    expect(notSelectable(held!)).toBe("Pending");
    const DETAIL = { sort: { column: "amount" as const, ascending: false }, onSort: () => {}, groups: null, onToggleGroup: () => {}, actions: () => null };
    for (const detail of [undefined, DETAIL]) {
      const render = () => renderToStaticMarkup(createElement(CoinTable, { coins, shown: SHOWN, selected: new Set<string>(), onToggle: () => {}, detail }));
      const [light, dark] = (["light", "dark"] as const).map((theme) => {
        ui.set({ theme });
        return render();
      });
      expect(dark).toBe(light);
      const row = coinRow(light, held!);
      const id = /aria-describedby="([^"]+)"/.exec(row)?.[1];
      expect(id).toBeDefined();
      expect(row).toMatch(/<input type="checkbox"[^>]*disabled=""/);
      expect(row).toContain(`<span id="${id}" hidden="">${escaped(PENDING_UNPROVEN)}</span>`);
      expect(row).toContain(`<td title="${escaped(PENDING_UNPROVEN)}">Pending</td>`);
      for (const other of coins.filter((u) => u.outpoint.txid !== P)) {
        const plain = coinRow(light, other);
        expect(plain).not.toContain("aria-describedby");
        expect(plain).not.toContain(escaped(PENDING_UNPROVEN));
      }
    }
  });

  it("is never offered, even if the engine also called it spendable", async () => {
    installFixture({ scenario: "restore-holds" });
    const held = await heldCoin();
    const key = outpointKey(held.outpoint);
    const model = new CoinSelectionModel({ lockOutpoints: async () => null, unlockOutpoints: async () => null, coinSelectionSummary: async () => { throw new Error("no summary"); } } as never, W, coinsOf);
    model.setCoins([...(await coinsOf()).filter((u) => u !== held), { ...held, spendable: true } satisfies Utxo]);
    model.toggle(key);
    expect(model.selected).not.toContain(key);
    model.toggleAll();
    expect(model.selected.length).toBeGreaterThan(0);
    expect(model.selected).not.toContain(key);
    expect(notSelectable({ ...held, spendable: true })).toBe("Pending");
  });

  it("counts in Home's pending figure, never in the spendable one", async () => {
    installFixture({ scenario: "funded" });
    const before = (await cmd.balance(W))!;
    clearMocks();
    installFixture({ scenario: "restore-holds" });
    const held = await heldCoin();
    const b = (await cmd.balance(W))!;
    expect(b.unconfirmed).toBe(before.unconfirmed + held.amount);
    expect(b.restoreHeld).toBe(held.amount);
    const spendable = (await coinsOf()).filter((u) => notSelectable(u) === null && (u.confirmations > 0 || u.instantLocked)).reduce((n, u) => n + u.amount, 0);
    expect(b.confirmed).toBe(spendable);
    expect(homeBalance(b, "absent", "absent").pools.core).toBe(b.confirmed + before.unconfirmed);
    expect(coreSubtitle(b, (d) => String(d), "Dash")).toBe(
      `${t("home.core.pending", { amount: String(before.unconfirmed) })}${t("home.core.separator")}${t("home.core.pendingExcluded", { amount: String(held.amount) })}`,
    );
  });

  it("a coin the engine doesn't hold is offered", () => {
    const plain = { spendable: true, reserved: false, userLocked: false, isCoinbase: false, pendingUnproven: false } as Utxo;
    expect(notSelectable(plain)).toBeNull();
    expect(notSelectable({ ...plain, pendingUnproven: true })).toBe(t("components.coins.pendingUnproven.short"));
  });

  it("goes with the hold when the payment is abandoned", async () => {
    installFixture({ scenario: "funded" });
    const funded = (await cmd.balance(W))!;
    clearMocks();
    installFixture({ scenario: "restore-holds" });
    await cmd.abandonTransaction(W, P);
    expect((await coinsOf()).filter((u) => u.pendingUnproven)).toEqual([]);
    expect(await cmd.balance(W)).toMatchObject({ confirmed: funded.confirmed, unconfirmed: funded.unconfirmed, restoreHeld: 0, total: funded.total });
  });
});

describe("the abandon confirm of a payment from before a restore (H2)", () => {
  const extras = (over: Partial<TxDetailExtrasInfo>): TxDetailExtrasInfo => ({ canAbandon: true, totalDebit: 1, inputsUnresolved: false, restoreHeld: false, ...over }) as TxDetailExtrasInfo;

  it("starts with MG's restoredHint only while the payment holds its hold", () => {
    expect(abandonHint(extras({ restoreHeld: true }))).toBe(RESTORED_HINT);
    expect(abandonHint(extras({ restoreHeld: false }))).toBeNull();
    expect(abandonHint(extras({}))).toBeNull();
  });

  it("is told by the engine which payment holds it, and the hold ends with the abandon", async () => {
    installFixture({ scenario: "restore-holds" });
    const x = await cmd.txDetailExtras(W, P);
    expect(x.restoreHeld).toBe(true);
    expect(abandonHint(x)).toBe(RESTORED_HINT);
    const other = (await cmd.historyPage(W, { categories: [], text: null, sort: "newestFirst", cursor: null, limit: 5 })).rows.find((r) => r.txid !== P)!;
    expect(abandonHint(await cmd.txDetailExtras(W, other.txid))).toBeNull();
    await cmd.abandonTransaction(W, P);
    expect((await cmd.txDetailExtras(W, P)).restoreHeld).toBe(false);
  });
});

describe("the RESTORED money gate", () => {
  /** The sheet's actions with the extras read, and RESTORED as `useRestored` answered (`undefined`: not yet). */
  /** `null`: the network answered without `restored`, which the cache holds as `null` (not known). */
  const actions = (x: TxDetailExtrasInfo, restored: boolean | null | undefined) => {
    const client = new QueryClient();
    client.setQueryData(keys.txDetailExtras(W, P), x);
    if (restored !== undefined) client.setQueryData(keys.restored, restored);
    return renderToStaticMarkup(
      createElement(BackendContext.Provider, { value: {} as Backend }, createElement(QueryClientProvider, { client }, createElement(Actions, { walletId: W, txid: P }))),
    );
  };

  it("puts its line where Abandon was, and the engine refuses Abandon", async () => {
    installFixture({ scenario: "restore-holds-restored" });
    const n = isRestored(await cmd.activeNetwork());
    const x = await cmd.txDetailExtras(W, P);
    expect(n).toBe(true);
    expect(actionOffer(x.canAbandon, n)).toBe("gated");
    expect(actionOffer(x.canResend, n)).toBe("gated");
    const html = actions(x, n);
    expect(html).toContain(escaped(t("activity.abandon.restoredGate")));
    expect(html).not.toContain('data-testid="tx-abandon"');
    expect(html).not.toContain('data-testid="tx-resend"');
    const refusal = await cmd.abandonTransaction(W, P).catch((e: unknown) => e);
    expect(refusal).toMatchObject({ code: "tx_action_refused", data: { kind: "txAction", refusal: "restored" } });
    expect(actionProblem(refusal, "abandon")).toBe(t("activity.abandon.restoredGate"));
    await expect(cmd.resendTransaction(W, P)).rejects.toMatchObject({ data: { kind: "txAction", refusal: "restored" } });
    expect((await coinsOf()).some((u) => u.pendingUnproven)).toBe(true);
  });

  it("offers Abandon once RESTORED is cleared, the hold still there", async () => {
    installFixture({ scenario: "restore-holds" });
    const n = isRestored(await cmd.activeNetwork());
    const x = await cmd.txDetailExtras(W, P);
    expect(n).toBe(false);
    expect(actionOffer(x.canAbandon, n)).toBe("offer");
    const html = actions(x, n);
    expect(html).toContain('data-testid="tx-abandon"');
    expect(html).toContain('data-testid="tx-resend"');
    expect(html).not.toMatch(/<button[^>]*disabled=""/);
    expect(html).not.toContain("tx-restored-gate");
    await cmd.abandonTransaction(W, P);
  });

  it("shows Abandon and Resend disabled, with no gate line, until RESTORED is known", async () => {
    installFixture({ scenario: "restore-holds-restored" });
    const x = await cmd.txDetailExtras(W, P);
    expect(actionOffer(x.canAbandon, undefined)).toBe("waiting");
    const html = actions(x, undefined);
    expect(html).toMatch(/<button[^>]*data-testid="tx-abandon"[^>]*disabled=""|<button[^>]*disabled=""[^>]*data-testid="tx-abandon"/);
    expect(html).toMatch(/<button[^>]*data-testid="tx-resend"[^>]*disabled=""|<button[^>]*disabled=""[^>]*data-testid="tx-resend"/);
    expect(html).not.toContain("tx-restored-gate");
    expect(html).not.toContain("tx-action-note");
    await expect(cmd.abandonTransaction(W, P)).rejects.toMatchObject({ data: { kind: "txAction", refusal: "restored" } });
  });

  it("keeps Abandon and Resend disabled while Finish without Dash Platform runs, though the closed session reads clear", async () => {
    installFixture({ scenario: "restore-holds" });
    const x = await cmd.txDetailExtras(W, P);
    setRestoreFinishing(true);
    try {
      const html = actions(x, false);
      expect(html).toMatch(/<button[^>]*data-testid="tx-abandon"[^>]*disabled=""|<button[^>]*disabled=""[^>]*data-testid="tx-abandon"/);
      expect(html).toMatch(/<button[^>]*data-testid="tx-resend"[^>]*disabled=""|<button[^>]*disabled=""[^>]*data-testid="tx-resend"/);
      expect(html).not.toContain("tx-restored-gate");
    } finally {
      setRestoreFinishing(false);
    }
    expect(actions(x, false)).not.toMatch(/<button[^>]*disabled=""/);
  });

  it("keeps Abandon and Resend disabled, with no gate line, when the network answered without restored", async () => {
    installFixture({ scenario: "restore-holds" });
    const x = await cmd.txDetailExtras(W, P);
    const html = actions(x, null);
    expect(html).toMatch(/<button[^>]*data-testid="tx-abandon"[^>]*disabled=""|<button[^>]*disabled=""[^>]*data-testid="tx-abandon"/);
    expect(html).toMatch(/<button[^>]*data-testid="tx-resend"[^>]*disabled=""|<button[^>]*disabled=""[^>]*data-testid="tx-resend"/);
    expect(html).not.toContain("tx-restored-gate");
    expect(actions(x, false)).not.toMatch(/<button[^>]*disabled=""/);
  });

  it("offers Pay with these coins only once RESTORED is known to be clear", () => {
    expect(payWithCoinsOffered(false)).toBe(true);
    expect(payWithCoinsOffered(true)).toBe(false);
    expect(payWithCoinsOffered(undefined)).toBe(false);
  });

  it("offers nothing for an action the engine says doesn't apply", () => {
    expect(actionOffer(false, true)).toBe("none");
    expect(actionOffer(false, false)).toBe("none");
    expect(actionOffer(false, undefined)).toBe("none");
  });

  it("names the funds pause for a payment that can only be resent", () => {
    const x = { canAbandon: false, canResend: true, totalDebit: 1, inputsUnresolved: false } as TxDetailExtrasInfo;
    const html = actions(x, true);
    expect(html).toContain(escaped(t("storeUpgrade.restore.banner")));
    expect(html).not.toContain('data-testid="tx-resend"');
  });
});
