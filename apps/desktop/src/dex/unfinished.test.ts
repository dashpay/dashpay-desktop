import { describe, expect, it } from "vitest";
import type { DexOrder, DexOrderStatus } from "../api/generated/types";
import { t } from "../i18n";
import { removeQuestionKey } from "../settings/wallets";
import { reachKey, swapDetails, swapUnfinished } from "./unfinished";

const NOW = 1_700_000_000;
const order = (over: Partial<DexOrder>): DexOrder => ({
  id: "ab".repeat(32), direction: "sell", provider: "maya", assetId: "BTC.BTC", symbol: "BTC", chain: "BTC",
  fromAmount: "1.5", expectedToAmount: "0.00051", actualToAmount: null, toAddress: "bc1qdest", refundAddress: "Xrefund",
  depositAddress: "Xdeposit", depositMemo: "=:b:bc1qdest:49000/1/0", dashTxid: "ab".repeat(32), outboundTxHash: null,
  explorerUrl: "https://www.mayascan.org/tx/AB", refundReason: null, status: "pending", createdAt: NOW, expiresAt: NOW + 60, updatedAt: NOW, ...over,
});

describe("unfinished swaps", () => {
  it("counts a swap until the provider said it is over, however long ago that was asked", () => {
    const open = (direction: DexOrder["direction"], over: Partial<DexOrder> = {}) =>
      (["awaitingDeposit", "pending", "swapping", "incomplete", "expired", "completed", "refunded", "failed"] satisfies DexOrderStatus[])
        .filter((status) => swapUnfinished(order({ direction, status, ...over }), NOW));
    expect(open("sell")).toEqual(["awaitingDeposit", "pending", "swapping", "incomplete", "expired", "failed"]);
    expect(open("buy")).toEqual(["awaitingDeposit", "pending", "swapping", "incomplete", "failed"]);
    expect(open("buy", { expiresAt: NOW - 14 * 86_400 }), "a purchase past its window may have been paid").toContain("awaitingDeposit");
    expect(open("sell", { updatedAt: NOW - 31 * 86_400 }), "a failure from long ago is not asked about").not.toContain("failed");
  });

  it("copies what following the swap, or asking about it, takes, and leaves out what it doesn't have", () => {
    expect(swapDetails(order({})).split("\n")).toEqual([
      "Swap: 1.5 DASH → 0.00051 BTC",
      "Date: 2023-11-14 22:13 UTC",
      "Swapped by: Maya Protocol",
      "Deposit address: Xdeposit",
      "Memo: =:b:bc1qdest:49000/1/0",
      `Dash transaction: ${"ab".repeat(32)}`,
      "Destination: bc1qdest",
      "Refund address: Xrefund",
      "View on explorer: https://www.mayascan.org/tx/AB",
    ]);
    expect(swapDetails(order({ provider: "near", depositMemo: null, refundAddress: null }))).not.toMatch(/Memo|Refund|Destination transaction|null/);
    const paid = swapDetails(order({ direction: "buy", symbol: "USDC", chain: "ETH", fromAmount: "25", outboundTxHash: "cd".repeat(32) }));
    expect(paid, "which network the coin is on").toContain("Swap: 25 USDC (ETH) → 0.00051 DASH");
    expect(paid).toContain(`Destination transaction: ${"cd".repeat(32)}`);
  });

  it("names the way back the wallet's own Remove question names", () => {
    const wallet = (w: Partial<Parameters<typeof removeQuestionKey>[0]>) => ({ walletId: "w", watchOnly: false, trezor: false, hasMnemonic: true, legacyIssued: false, ...w });
    const phrase = wallet({}), keys = wallet({ hasMnemonic: false }), core = wallet({ legacyIssued: true }), unknown = wallet({ hasMnemonic: null, legacyIssued: null });
    const said = (wallets: Parameters<typeof reachKey>[0], phraseOnly: boolean) => {
      const key = reachKey(wallets, phraseOnly);
      return key && t(key).replace("Any Dash that still arrives here needs ", "");
    };
    // A computer, or a phone whose wallet opens with a typed passphrase: its backup files open elsewhere too.
    expect(said([phrase], false)).toBe("the recovery phrase or a backup.");
    expect(said([keys], false)).toBe("a backup made before, or the file or keys you added its wallet with.");
    expect(said([core], false)).toBe("a backup made before, or the file or keys you added its wallet with.");
    expect(said([phrase, keys], false)).toBe("a backup made before, or the file or keys you added its wallet with.");
    // A wallet the phone's PIN, biometric or lock protects: no backup file is a way back.
    expect(said([phrase], true)).toBe("the recovery phrase.");
    for (const w of [keys, core]) expect(said([w], true)).toBe("the file or keys you added the wallet with.");
    for (const ws of [[phrase, keys], [unknown]]) expect(said(ws, true)).toBe("its wallet's recovery phrase. A wallet its phrase can't fully bring back needs the file or keys you added it with.");
    for (const only of [true, false]) {
      expect(reachKey([wallet({ watchOnly: true }), wallet({ trezor: true })], only)).toBeNull();
      expect(reachKey([], only)).toBeNull();
      expect(reachKey([wallet({ watchOnly: true }), phrase], only), "one that only watches changes nothing").toBe(reachKey([phrase], only));
      // The Remove question and this line speak of a backup together, or neither does.
      for (const w of [phrase, keys, core, unknown]) expect(/backup/.test(said([w], only)!), JSON.stringify([w, only])).toBe(/backup/.test(t(removeQuestionKey(w, only), { name: "Main" })));
    }
  });
});
