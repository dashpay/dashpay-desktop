import { describe, expect, it } from "vitest";
import type { WalletSummary } from "../../api/generated/types";
import type { WalletDashPayInfo } from "../../api/queries";
import { otherWalletPayees, walletChipSubtitle, walletMatches, walletPayeeOf, walletRowReason } from "./wallet";

const summary = (patch: Partial<WalletSummary> = {}): WalletSummary => ({
  walletId: "a1".repeat(32),
  name: "Wallet 1",
  customName: null,
  dpnsUsername: null,
  watchOnly: false,
  trezor: false,
  hasMnemonic: true,
  account: null,
  restored: false,
  canHaveAccounts: true,
  legacyIssued: false,
  raisedLookahead: false,
  hd: true,
  birthHeight: 0,
  createdAt: null,
  balances: null,
  ...patch,
});

describe("wallet recipient model", () => {
  it("uses wallet display-name priority and adds @username subtitle only when hidden by a custom name", () => {
    const customOnly = walletPayeeOf(summary({ customName: "Savings", name: "Savings" }));
    expect(customOnly).toMatchObject({ name: "Savings", sub: null, letters: "S", identity: null, watchOnly: false });

    const dpnsOnly = walletPayeeOf(summary({ name: "Wallet 1", customName: null, dpnsUsername: "alice" }));
    expect(dpnsOnly).toMatchObject({ name: "alice.dash", sub: null, letters: "A" });

    const customWithDpns = walletPayeeOf(
      summary({ walletId: "b2".repeat(32), name: "Treasury", customName: "Treasury", dpnsUsername: "bob" }),
      { identity: "id-bob", mainName: "bob" },
    );
    expect(customWithDpns).toMatchObject({ name: "Treasury", sub: "@bob", letters: "T", identity: "id-bob" });

    const liveDpns = walletPayeeOf(
      summary({ name: "Wallet 2", customName: null, dpnsUsername: null }),
      { identity: "id-carol", mainName: "carol" },
    );
    expect(liveDpns).toMatchObject({ name: "carol.dash", sub: null, letters: "C", identity: "id-carol" });
  });

  it("lists every other loaded wallet excluding the active wallet and preserves order", () => {
    const a = summary({ walletId: "a1".repeat(32), name: "Main", customName: "Main" });
    const b = summary({ walletId: "b2".repeat(32), name: "Savings", customName: "Savings" });
    const c = summary({ walletId: "c3".repeat(32), name: "Cold Storage", customName: "Cold Storage", watchOnly: true });
    const dashPay = new Map<string, WalletDashPayInfo>([[b.walletId, { identity: "id-b", mainName: "alice" }]]);

    const others = otherWalletPayees([a, b, c], a.walletId, dashPay);
    expect(others.map((w) => [w.walletId, w.name, w.sub, w.identity, w.watchOnly])).toEqual([
      [b.walletId, "Savings", "@alice", "id-b", false],
      [c.walletId, "Cold Storage", null, null, true],
    ]);
  });

  it("knows an account of the same wallet, also while that wallet is closed", () => {
    const of = (walletId: string, index: number) => summary({ walletId: walletId.repeat(32), name: `Account ${index + 1}`, account: { walletId: "a1".repeat(32), index, walletName: "Wallet 1" } });
    const [wallet, second, third, other] = [summary(), of("b2", 1), of("c3", 2), summary({ walletId: "d4".repeat(32) })];
    const linked = (wallets: WalletSummary[], from: WalletSummary) => otherWalletPayees(wallets, from.walletId).map((w) => w.sameWallet);
    expect(linked([wallet, second, third, other], wallet)).toEqual([true, true, false]);
    expect(linked([second, third, other], second)).toEqual([true, false]);
    expect(linked([second, third, other], other)).toEqual([false, false]);
  });

  it("matches by display name, bare DPNS username, or @username subtitle, ranking prefix matches first", () => {
    const payees = [
      walletPayeeOf(summary({ walletId: "11".repeat(32), name: "My Savings", customName: "My Savings" })),
      walletPayeeOf(summary({ walletId: "22".repeat(32), name: "Savings", customName: "Savings" })),
      walletPayeeOf(summary({ walletId: "33".repeat(32), name: "Vault", customName: "Vault", dpnsUsername: "savant" })),
      walletPayeeOf(summary({ walletId: "44".repeat(32), name: "Wallet 4", customName: null, dpnsUsername: "alice" })),
    ];

    expect(walletMatches(payees, "sav").map((w) => w.name)).toEqual(["Savings", "Vault", "My Savings"]);
    expect(walletMatches(payees, "@alice").map((w) => w.name)).toEqual(["alice.dash"]);
    expect(walletMatches(payees, "@savant").map((w) => w.name)).toEqual(["Vault"]);
    expect(walletMatches(payees, "   ")).toEqual([]);
    expect(walletMatches(payees, "unknown")).toEqual([]);
  });

  it("formats chip subtitle and watch-only row note", () => {
    expect(walletChipSubtitle({ sub: null, watchOnly: false })).toBe("My wallet");
    expect(walletChipSubtitle({ sub: "@alice", watchOnly: false })).toBe("My wallet · @alice");
    expect(walletChipSubtitle({ sub: null, watchOnly: true })).toBe("My wallet · Watch-only");
    expect(walletChipSubtitle({ sub: "@alice", watchOnly: true })).toBe("My wallet · Watch-only · @alice");
    expect(walletRowReason({ watchOnly: false })).toBeNull();
    expect(walletRowReason({ watchOnly: true })).toBe("Watch-only");
  });
});
