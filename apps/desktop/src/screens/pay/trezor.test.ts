import { afterEach, expect, it, vi } from "vitest";
import type { PsbtAnalysis } from "../../api/generated/types";
import { RESCAN_HOLD_TEXT } from "../../app/rescanHold";
import { refusedForEarlier } from "../../shielded/flow";
import { SESSION_BROADCASTS } from "../../tools/psbt";
import { confirmedOf, recipientOf } from "./model";
import { sendOnTrezor } from "./trezor";

const amount = 50_000_000;
const fee = 226;
const confirmed = confirmedOf(
  recipientOf({ address: "payee", amount, subtractFee: false, label: "", message: "" }),
  { fee, sizeBytes: 226, inputCount: 1, change: 5000, totalSent: amount, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: false },
  { kind: "auto" },
);
const before: PsbtAnalysis = {
  unsignedTxid: "ab".repeat(32), finalizedTxid: null, status: "needsSignatures", signability: "trezor", unsignedInputs: 1,
  outputs: [{ address: "payee", amount, isMine: false }, { address: "change", amount: 5000, isMine: true }],
  total: amount + fee, fee, externalSent: amount,
};
const after: PsbtAnalysis = {
  ...before, status: "complete", unsignedInputs: 0, signability: "watchOnly", finalizedTxid: "cd".repeat(32),
};

function payment() {
  const controller = new AbortController();
  const api = {
    analyzePsbt: vi.fn(async (_wallet: string, psbt: string) => psbt === "signed" ? after : before),
    trezorSignPsbt: vi.fn(async () => "signed"),
    broadcastPsbt: vi.fn(async () => after.finalizedTxid!),
    revokeGrant: vi.fn(async () => null),
  };
  const broadcasting = vi.fn();
  const send = () => sendOnTrezor({
    api, walletId: "wallet", grantId: "grant", confirmed, create: async () => ({ psbt: "draft", broadcast: api.broadcastPsbt }),
    signal: controller.signal, stage: vi.fn(), broadcasting,
    stopped: (e) => (refusedForEarlier(e) ? { kind: "failed", text: "earlier", review: true } : null),
  });
  return { api, send, controller, broadcasting };
}

afterEach(() => SESSION_BROADCASTS.set(before.unsignedTxid, null));

it("submits the approved payment once and shares its status with Tools", async () => {
  const { api, send, broadcasting } = payment();
  expect(await send()).toEqual({ kind: "sent", amount, fee, txid: after.finalizedTxid });
  expect(broadcasting).toHaveBeenCalledWith({ amount, fee });
  expect(api.broadcastPsbt).toHaveBeenCalledWith("signed");
  expect(SESSION_BROADCASTS.get(before.unsignedTxid)).toEqual({ kind: "sent", txid: after.finalizedTxid });
  await send();
  expect(api.trezorSignPsbt).toHaveBeenCalledOnce();
  expect(api.broadcastPsbt).toHaveBeenCalledOnce();
});

it.each<Partial<PsbtAnalysis>>([
  { signability: "watchOnly" }, { status: "missingInputInfo" }, { total: null }, { total: amount + fee + 1 },
  { fee: fee + 1 }, { unsignedInputs: 2 }, { outputs: [before.outputs[0], { ...before.outputs[1], isMine: false }] },
])("refuses a changed or ineligible draft before signing (%j)", async (patch) => {
  const { api, send } = payment();
  api.analyzePsbt.mockResolvedValueOnce({ ...before, ...patch });
  expect(await send()).toEqual(expect.any(String));
  expect(api.trezorSignPsbt).not.toHaveBeenCalled();
  expect(api.broadcastPsbt).not.toHaveBeenCalled();
  expect(api.revokeGrant).toHaveBeenCalledWith("grant");
});

it.each<Partial<PsbtAnalysis>>([
  { unsignedTxid: "other" }, { finalizedTxid: null }, { status: "needsSignatures" }, { unsignedInputs: 1 },
  { total: amount }, { fee: fee + 1 }, { outputs: [{ ...after.outputs[0], address: "other" }, after.outputs[1]] },
])("discards a different or incomplete signed payment (%j)", async (patch) => {
  const { api, send } = payment();
  api.analyzePsbt.mockResolvedValueOnce(before).mockResolvedValueOnce({ ...after, ...patch });
  expect(await send()).toEqual(expect.any(String));
  expect(api.trezorSignPsbt).toHaveBeenCalledOnce();
  expect(api.broadcastPsbt).not.toHaveBeenCalled();
});

it("drops a completed signature if the review closed during the last check", async () => {
  const { api, controller, send } = payment();
  api.analyzePsbt.mockResolvedValueOnce(before).mockImplementationOnce(async () => {
    controller.abort();
    return after;
  });
  await send();
  expect(api.broadcastPsbt).not.toHaveBeenCalled();
});

it("respects a broadcast started in Tools during device confirmation", async () => {
  const { api, send } = payment();
  api.trezorSignPsbt.mockImplementationOnce(async () => {
    SESSION_BROADCASTS.set(before.unsignedTxid, { kind: "pending" });
    return "signed";
  });
  await send();
  expect(api.broadcastPsbt).not.toHaveBeenCalled();
});

it("a lost broadcast reply shows the signed txid and offers no retry", async () => {
  const { api, send } = payment();
  api.broadcastPsbt.mockRejectedValueOnce(new Error("IPC"));
  expect(await send()).toMatchObject({ kind: "unknown", txid: after.finalizedTxid, retry: false });
  expect(SESSION_BROADCASTS.get(before.unsignedTxid)).toEqual({ kind: "unknown" });
  await send();
  expect(api.broadcastPsbt).toHaveBeenCalledOnce();
});

it("never reports success for a receipt belonging to a different payment", async () => {
  const { api, send } = payment();
  api.broadcastPsbt.mockResolvedValueOnce("ef".repeat(32));
  expect(await send()).toMatchObject({ kind: "unknown", txid: after.finalizedTxid, retry: false });
  expect(SESSION_BROADCASTS.get(before.unsignedTxid)).toEqual({ kind: "unknown" });
});

it.each(["psbt.no_peers", "send.cancelled", "app.unknown_handle"])("a definite refusal releases the broadcast entry (%s)", async (code) => {
  const { api, send } = payment();
  api.broadcastPsbt.mockRejectedValueOnce({ code, message: "", data: null });
  expect(await send()).toMatchObject({ kind: "failed" });
  expect(SESSION_BROADCASTS.get(before.unsignedTxid)).toBeNull();
});

it.each(["psbt.invalid", "psbt.coin_held", "send.outpoint_unavailable"])("a coin that is gone is named (%s)", async (code) => {
  const { api, send } = payment();
  api.broadcastPsbt.mockRejectedValueOnce({ code, message: "", data: { kind: "notDispatched" } });
  expect(await send()).toMatchObject({ kind: "failed", text: "A selected coin is no longer available. Choose the coins again." });
});

it.each(["storage", "psbt.invalid", "psbt.coin_held", "psbt.coin_spent", "psbt.coin_in_use", "psbt.coin_in_use_no_abandon", "send.outpoint_unavailable"])("a local refusal releases the entry for a fresh review (%s)", async (code) => {
  const { api, send } = payment();
  api.broadcastPsbt.mockRejectedValueOnce({ code, message: "", data: { kind: "notDispatched" } });
  expect(await send()).toMatchObject({ kind: "failed" });
  expect(SESSION_BROADCASTS.get(before.unsignedTxid)).toBeNull();
  expect(await send()).toMatchObject({ kind: "sent" });
  expect(api.trezorSignPsbt).toHaveBeenCalledTimes(2);
});

it.each(["shielded.earlier_open", "shielded.earlier_arrived"])("one stopped for an earlier payment is reviewed again (%s)", async (code) => {
  const { api, send } = payment();
  api.broadcastPsbt.mockRejectedValueOnce({ code, message: "", data: { kind: "txid", txid: "ef".repeat(32) } });
  expect(await send()).toEqual({ kind: "failed", text: "earlier", review: true });
  expect(SESSION_BROADCASTS.get(before.unsignedTxid)).toBeNull();
  expect(await send()).toMatchObject({ kind: "sent" });
});

it.each(["storage", "psbt.broadcast_unknown"])("an ambiguous error keeps the duplicate guard (%s)", async (code) => {
  const { api, send } = payment();
  api.broadcastPsbt.mockRejectedValueOnce({ code, message: "", data: null });
  expect(await send()).toMatchObject({ kind: "unknown", retry: false });
  expect(SESSION_BROADCASTS.get(before.unsignedTxid)).toEqual({ kind: "unknown" });
});

it("a rescan hold before submission explains recovery and releases the duplicate guard", async () => {
  const { api, send } = payment();
  api.broadcastPsbt.mockRejectedValueOnce({
    code: "tx_action_refused", message: "", data: { kind: "txAction", refusal: "rescanFirst", walletId: null },
  });
  expect(await send()).toEqual({ kind: "failed", text: RESCAN_HOLD_TEXT.text });
  expect(SESSION_BROADCASTS.get(before.unsignedTxid)).toBeNull();
  expect(await send()).toMatchObject({ kind: "sent" });
  expect(api.trezorSignPsbt).toHaveBeenCalledTimes(2);
});
