import { afterEach, expect, it, vi } from "vitest";
import type { PurchaseIntent, PurchaseMove, Utxo } from "../../api/generated/types";
import { walletRemoved } from "../../api/walletRemoved";
import { appError, WALLET_A } from "../../onboarding/testWorld";
import { ALONE, JOINT } from "./paymentMoves";
import { resetAsides } from "./shieldedAlone";
import { dismissUnsent, readUnsent } from "./unsentPayment";

type Kept = PurchaseMove & Pick<PurchaseIntent, "provider" | "order">;
const now = () => Math.floor(Date.now() / 1000);
const move = (address: string, over: Partial<Kept> = {}): Kept => ({ ...ALONE, duffs: 1_000_000, id: address, address, at: now(), brings: 1_200_000, arriving: true, maybePaid: false, ...over });
const coin = (address: string, spendable = true) => ({ outpoint: { txid: "ab".repeat(32), vout: 0 }, address, amount: 1_200_000, spendable, confirmations: 1, dustLocked: false, receivedUnconfirmed: false }) as Utxo;

const api = (kept: Kept[], coins: Utxo[] = [], over: object = {}) => ({
  purchaseMoves: vi.fn(async (_w: string, provider: string, order: string) => kept.filter((m) => m.provider === provider && m.order === order)),
  utxos: vi.fn(async () => coins),
  spendUnconfirmedChange: vi.fn(async () => true),
  ...over,
});

afterEach(() => {
  resetAsides();
});

it("says where the Dash of a payment that was not sent is: on its way, then there", async () => {
  for (const of of [ALONE, JOINT]) {
    expect(await readUnsent(api([move("yA", of)]), WALLET_A)).toEqual({ addresses: ["yA"], coming: true });
    expect(await readUnsent(api([move("yA", { ...of, arriving: false })], [coin("yA")]), WALLET_A)).toEqual({ addresses: ["yA"], coming: false });
  }
});

it("says nothing where nothing moved, its Dash was spent, or it never came within a day", async () => {
  expect(await readUnsent(api([]), WALLET_A)).toBeNull();
  expect(await readUnsent(api([move("yA", { arriving: false })]), WALLET_A)).toBeNull();
  expect(await readUnsent(api([move("yA", { at: now() - 25 * 3_600 })]), WALLET_A)).toBeNull();
});

it("never says 'not sent' of a payment that may have been", async () => {
  // Signed and marked as sent: its coin is the payment's, whether or not the wallet heard of it.
  expect(await readUnsent(api([move("yA", { arriving: false })], [coin("yA", false)]), WALLET_A)).toBeNull();
  expect(await readUnsent(api([move("yA", { arriving: false, maybePaid: true })], [coin("yA")]), WALLET_A)).toBeNull();
  // Of both balances: the payment may have taken other coins of the Dash wallet.
  expect(await readUnsent(api([move("yA", { ...JOINT, arriving: false, maybePaid: true })], [coin("yA")]), WALLET_A)).toBeNull();
});

it("says nothing while its moves can't be read", async () => {
  await expect(readUnsent(api([], [], { purchaseMoves: vi.fn().mockRejectedValue(appError("storage")) }), WALLET_A)).rejects.toBeDefined();
});

it("stays away once put away, and says so of the next one", async () => {
  dismissUnsent(WALLET_A, { addresses: ["yGone"], coming: false });
  expect(await readUnsent(api([move("yGone")]), WALLET_A)).toBeNull();
  expect(await readUnsent(api([move("yGone"), move("yNew")]), WALLET_A)).toEqual({ addresses: ["yNew"], coming: true });
  expect(await readUnsent(api([move("yGone")]), "another")).not.toBeNull();
});

it("a removed wallet's are forgotten with it", async () => {
  dismissUnsent("removed", { addresses: ["yGone"], coming: false });
  dismissUnsent("other", { addresses: ["yGone"], coming: false });
  walletRemoved("removed");
  expect(await readUnsent(api([move("yGone")]), "removed")).not.toBeNull();
  expect(await readUnsent(api([move("yGone")]), "other")).toBeNull();
});
