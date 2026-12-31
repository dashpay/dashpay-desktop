// PSBT, by parity ID (the Swift `PSBTAndToolsTests` PSBT cases, ported).

import { describe, expect, it, vi } from "vitest";
import type { LockStatus, PsbtAnalysis } from "../api/generated/types";
import { bytesToBase64, textToBase64 } from "../app/files";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { GrantModel } from "./grant";
import { BroadcastLog, PsbtModel, psbtErrorText, psbtOfFile, PsbtText } from "./psbt";
import { fakeVault } from "./testApi";

const UNSIGNED = "cHNidP8BAHUCAAAAAQ==";
const SIGNED = "cHNidP8BAHUCAAAAAg==";
const TXID = "ab".repeat(32);

const analysis = (patch: Partial<PsbtAnalysis> = {}): PsbtAnalysis => ({
  outputs: [
    { address: "yPayee000000000000000000000000001", amount: 150_000_000, isMine: false },
    { address: "yChange00000000000000000000000002", amount: 1_000, isMine: true },
  ],
  fee: 226,
  total: 150_000_226,
  unsignedInputs: 2,
  status: "needsSignatures",
  signability: "canSign",
  externalSent: 150_000_000,
  finalizedTxid: null,
  unsignedTxid: "cd".repeat(32),
  ...patch,
});

/** Unencrypted by default: no passphrase prompt. */
const TEST_DASH = { chain: "test", amountUnit: "DASH" } as const;

function psbt(lock: Partial<LockStatus> = { encrypted: false }, walletId: string | null = WALLET_A) {
  const vault = fakeVault(lock);
  const byPsbt: Record<string, PsbtAnalysis> = {
    [UNSIGNED]: analysis(),
    [SIGNED]: analysis({ unsignedInputs: 0, status: "complete" }),
  };
  const saved: [string, string, string][] = [];
  const api = {
    analyzePsbt: vi.fn(async (_: string | null, p: string) => {
      const a = byPsbt[p];
      if (!a) throw appError("psbt.invalid");
      return a;
    }),
    trezorSignPsbt: vi.fn(async () => SIGNED),
    signPsbt: vi.fn(async (_: string, p: string, grantId: string) => {
      void grantId;
      return p === UNSIGNED ? SIGNED : p;
    }),
    broadcastPsbt: vi.fn(async () => TXID),
    saveFileAs: vi.fn(async (purpose: string, name: string, data: string): Promise<string | null> => {
      saved.push([purpose, name, data]);
      return `/home/u/${name}`;
    }),
  };
  const grants = new GrantModel(vault.api);
  return { m: new PsbtModel(api, grants, walletId, TEST_DASH), api, vault, grants, byPsbt, saved };
}

describe("PSBT (QT-076…079)", () => {
  it("explains why a rescan blocks signing and allows a retry", async () => {
    for (const [error, text] of [
      [appError("rescan_in_progress"), "The wallet is catching up with the network. Try again once it has finished."],
      [appError("rescan_interrupted"), "A rescan was interrupted. Run it again first."],
      [appError("tx_action_refused", { kind: "txAction", refusal: "rescanFirst", walletId: null }), "Your Dash is held until a check finishes. Run Rescan from the wallet's birth in Repair."],
    ] as const) {
      const { m, api } = psbt();
      api.signPsbt.mockRejectedValueOnce(error);
      await m.loadText(UNSIGNED);
      await m.sign();
      expect(m.error).toBe(text);
      await m.sign();
      expect(m.error).toBeNull();
      expect(m.psbt).toBe(SIGNED);
    }
  });

  it("rechecks Trezor coins before authorization when a loaded payment goes stale", async () => {
    const { m, byPsbt, api, vault } = psbt();
    byPsbt[UNSIGNED] = analysis({ signability: "trezor" });
    await m.loadText(UNSIGNED);
    expect(m.canSignOnDevice).toBe(true);
    byPsbt[UNSIGNED] = analysis({ signability: "watchOnly" });
    await m.sign(true);
    expect(m.canSignOnDevice).toBe(false);
    expect(vault.calls.authorize).toEqual([]);
    expect(api.trezorSignPsbt).not.toHaveBeenCalled();
  });

  it("does not authorize a Trezor payment cancelled during reanalysis, even after a new grant model mounts", async () => {
    const { m, byPsbt, api, vault, grants } = psbt();
    byPsbt[UNSIGNED] = analysis({ signability: "trezor" });
    await m.loadText(UNSIGNED);
    const signing = m.sign(true);
    grants.cancel();
    m.grants = new GrantModel(vault.api);
    await signing;
    expect(vault.calls.authorize).toEqual([]);
    expect(api.trezorSignPsbt).not.toHaveBeenCalled();
    expect(m.psbt).toBe(UNSIGNED);
    expect(m.step).toBe("ready");
  });

  it("keeps the unsigned payment on a device refusal and requires a fresh grant for retry", async () => {
    const { m, byPsbt, api } = psbt();
    byPsbt[UNSIGNED] = analysis({ signability: "trezor" });
    await m.loadText(UNSIGNED);
    api.trezorSignPsbt.mockRejectedValueOnce(appError("hardware", { kind: "hardware", reason: "cancelled" }));
    await m.sign(true);
    expect(m.psbt).toBe(UNSIGNED);
    expect(m.canBroadcast).toBe(false);
    expect(m.error).toContain("Trezor request cancelled");
    await m.sign(true);
    expect(api.trezorSignPsbt).toHaveBeenLastCalledWith(WALLET_A, UNSIGNED, "grant-2");
    expect(api.signPsbt).not.toHaveBeenCalled();
  });

  it("requires a separate device action and never signs locally or broadcasts automatically", async () => {
    const { m, byPsbt, api } = psbt();
    byPsbt[UNSIGNED] = analysis({ signability: "trezor" });
    await m.loadText(UNSIGNED);
    await m.sign();
    expect(api.trezorSignPsbt).not.toHaveBeenCalled();
    await m.sign(true);
    expect(api.trezorSignPsbt).toHaveBeenCalledWith(WALLET_A, UNSIGNED, "grant-1");
    expect(api.signPsbt).not.toHaveBeenCalled();
    expect(api.broadcastPsbt).not.toHaveBeenCalled();
    expect(m.canBroadcast).toBe(true);
  });

  it("QT077_createUnsignedCopiesBase64AndOffersSave", async () => {
    const { m } = psbt();
    await m.loadUnsigned(UNSIGNED, true);
    expect(m.step).toBe("ready");
    expect(m.psbt).toBe(UNSIGNED);
    expect(m.message).toBe(PsbtText.unsignedCopied);
  });

  it("QT077_aFailedCopyDoesNotSayCopied", async () => {
    const { m } = psbt();
    await m.loadUnsigned(UNSIGNED, false);
    expect(m.step).toBe("ready");
    expect(m.message).toBeNull();
  });

  it("QT078_loadFromClipboardNeedsBase64", async () => {
    const { m, api } = psbt();
    await m.loadText("not base64!");
    expect(m.error).toBe(PsbtText.pasteInvalid);
    await m.loadText("   ");
    expect(m.error).toBe(PsbtText.pasteInvalid);
    expect(api.analyzePsbt).not.toHaveBeenCalled();
    await m.loadText("bm90IGEgcHNidA==");
    expect(m.error).toBe(PsbtText.loadFailed(PsbtText.invalid));
    expect(m.step).toBe("empty");
    await m.loadText(` ${UNSIGNED.slice(0, 8)}\n${UNSIGNED.slice(8)} `);
    expect(m.psbt).toBe(UNSIGNED);
    expect(m.error).toBeNull();
  });

  it("QT078_fileIsBinaryOrBase64Text", async () => {
    const binary = bytesToBase64(new Uint8Array([0x70, 0x73, 0x62, 0x74, 0xff, 0x01, 0x00]));
    expect(psbtOfFile({ name: "a.psbt", data: binary })).toBe(binary);
    expect(psbtOfFile({ name: "a.txt", data: textToBase64(`${UNSIGNED}\n`) })).toBe(UNSIGNED);
    const { m } = psbt();
    await m.loadFile({ name: "a.txt", data: textToBase64(UNSIGNED) });
    expect(m.step).toBe("ready");
  });

  it("QT078_tooLargeFileIsRefusedByTheEngineRule", () => {
    const { m } = psbt();
    m.fileFailed(appError("app.file_too_large"));
    expect(m.error).toBe(PsbtText.loadFailed(PsbtText.tooLarge));
    m.fileFailed(appError("app.file_read"));
    expect(m.error).toBe(PsbtText.loadFailed("The file could not be read."));
  });

  it("QT079_dialogLinesAndStatusFollowDashQt", async () => {
    const { m, byPsbt } = psbt();
    await m.loadText(UNSIGNED);
    expect(m.lines).toEqual([
      " * Sends 1.50 tDASH to yPayee000000000000000000000000001",
      " * Sends 0.00001 tDASH to yChange00000000000000000000000002 (own address)",
      "Pays transaction fee: 0.00000226 tDASH",
      "Total amount: 1.50000226 tDASH",
      "Transaction has 2 unsigned inputs.",
    ]);
    expect(m.status).toBe(PsbtText.needsSignatures);
    expect(m.suggestedFileName).toBe("yPayee000000000000000000000000001-1.50 tDASH.psbt");
    for (const [signability, but] of [
      ["noWallet", PsbtText.noWallet],
      ["watchOnly", PsbtText.cannotSign],
      ["noMatchingKeys", PsbtText.noMatchingKeys],
    ] as const) {
      byPsbt[UNSIGNED] = analysis({ signability });
      await m.loadText(UNSIGNED);
      expect(m.status).toBe(`${PsbtText.needsSignatures} ${but}`);
      expect(m.canSign).toBe(false);
      expect(m.canSignOnDevice).toBe(false);
    }
    // Signed but not finalized: the engine still counts the input; complete says no line (D26).
    byPsbt[UNSIGNED] = analysis({ unsignedInputs: 1, status: "complete" });
    await m.loadText(UNSIGNED);
    expect(m.lines.some((l) => l.includes("unsigned inputs"))).toBe(false);
    byPsbt[UNSIGNED] = analysis({ outputs: [{ address: null, amount: 5, isMine: false }], fee: null, total: null, status: "missingInputInfo" });
    await m.loadText(UNSIGNED);
    expect(m.lines).toEqual([" * Sends 0.00000005 tDASH to unknown address", PsbtText.feeUnknown, "Transaction has 2 unsigned inputs."]);
    expect(m.status).toBe(PsbtText.missingInputInfo);
  });

  it("suggests the same save name in every language, translating only the on-screen lines", async () => {
    const { m, byPsbt } = psbt();
    byPsbt[UNSIGNED] = analysis({ outputs: [{ address: null, amount: 5, isMine: false }, ...analysis().outputs] });
    await m.loadText(UNSIGNED);
    const english = m.suggestedFileName;
    const line = m.lines[0];
    expect(english).toBe("unknown address-0.00000005 tDASH - yPayee000000000000000000000000001-1.50 tDASH.psbt");
    for (const language of ["en-XA", "ar-XB"]) {
      ui.set({ prefs: { ...DEFAULT_PREFS, language } });
      try {
        expect(m.suggestedFileName, language).toBe(english);
        expect(m.lines[0], language).not.toBe(line);
      } finally {
        ui.set({ prefs: DEFAULT_PREFS });
      }
    }
  });

  it("QT079_signNeedsASpendGrantCoveringTheOutflow", async () => {
    // Payment authentication is on: an unlocked encrypted wallet still asks.
    const { m, vault, api, grants } = psbt({ encrypted: true, state: "unlocked" });
    await m.loadText(UNSIGNED);
    expect(m.canSign).toBe(true);
    const signing = m.sign();
    await vi.waitFor(() => expect(grants.pending).not.toBeNull());
    await grants.submit("pw");
    await signing;
    expect(vault.calls.authorize[0]).toMatchObject({ purpose: { kind: "payment", maxDuffs: 150_000_226, to: { kind: "psbt", psbt: UNSIGNED } }, walletId: WALLET_A, credential: { kind: "passphrase" } });
    expect(api.signPsbt).toHaveBeenCalledWith(WALLET_A, UNSIGNED, "grant-1");
    expect(m.psbt).toBe(SIGNED);
    expect(m.message).toBe(PsbtText.signedComplete);
    expect(m.status).toBe(PsbtText.complete);
    expect(m.canBroadcast).toBe(true);
  });

  it("QT079_signReportsPartialAndNone", async () => {
    const { m, byPsbt, api } = psbt();
    byPsbt[SIGNED] = analysis({ unsignedInputs: 1 });
    await m.loadText(UNSIGNED);
    await m.sign();
    expect(m.message).toBe(PsbtText.signedPartially(1));
    api.signPsbt.mockResolvedValueOnce(SIGNED);
    await m.sign();
    expect(m.message).toBe(PsbtText.couldNotSign);
  });

  it("QT079_aFailedReadBackKeepsTheSignaturesAndActsOnNothingStale", async () => {
    const { m, api } = psbt();
    await m.loadText(UNSIGNED);
    api.analyzePsbt.mockRejectedValueOnce(appError("psbt.invalid"));
    await m.sign();
    expect(m.psbt).toBe(SIGNED);
    expect(m.analysis).toBeNull();
    expect(m.canSign).toBe(false);
    expect(m.canBroadcast).toBe(false);
    expect(m.error).not.toBeNull();
  });

  it("QT079_failedSignRevokesTheGrantAndLockedSaysSo", async () => {
    const { m, api, vault } = psbt();
    api.signPsbt.mockRejectedValueOnce(appError("vault.locked"));
    await m.loadText(UNSIGNED);
    await m.sign();
    expect(m.error).toBe("Cannot sign inputs while wallet is locked.");
    expect(vault.calls.revoked).toEqual(["grant-1"]);

    api.signPsbt.mockRejectedValueOnce(appError("psbt.coin_held"));
    await m.sign();
    expect(m.error).toBe("The wallet is holding one of this payment's coins, so it can't be signed now.");
    expect(m.step).toBe("ready");
  });

  it("QT079_cancelledPassphraseSignsNothing", async () => {
    const { m, grants, api } = psbt({ encrypted: true, state: "locked" });
    await m.loadText(UNSIGNED);
    const signing = m.sign();
    await vi.waitFor(() => expect(grants.pending).not.toBeNull());
    grants.cancel();
    await signing;
    expect(api.signPsbt).not.toHaveBeenCalled();
    expect(m.step).toBe("ready");
  });

  it("QT079_unknownFeeIsNotSigned", async () => {
    const { m, byPsbt, vault, api } = psbt();
    byPsbt[UNSIGNED] = analysis({ fee: null, total: null });
    await m.loadText(UNSIGNED);
    await m.sign();
    expect(m.error).toBe(PsbtText.noExternalAmount);
    expect(vault.calls.authorize).toEqual([]);
    expect(api.signPsbt).not.toHaveBeenCalled();
  });

  it("QT079_noWalletLoadedCannotSign", async () => {
    const { m } = psbt({}, null);
    await m.loadText(UNSIGNED);
    expect(m.canSign).toBe(false);
  });

  it("QT079_broadcastReportsTheTxidOrTheFailure", async () => {
    const ok = psbt();
    await ok.m.loadText(SIGNED);
    await ok.m.broadcast();
    expect(ok.m.step).toBe("broadcast");
    expect(ok.m.message).toBe(PsbtText.broadcastSucceeded(TXID));
    expect(ok.m.canBroadcast).toBe(false);

    const rejected = psbt();
    rejected.api.broadcastPsbt.mockRejectedValueOnce(appError("psbt.broadcast_rejected"));
    await rejected.m.loadText(SIGNED);
    await rejected.m.broadcast();
    expect(rejected.m.error).toBe(PsbtText.broadcastFailed("The network rejected the transaction."));
    expect(rejected.m.canBroadcast).toBe(true);

    // Rejected, with its sent mark kept (#1283): not sent, and not an unknown outcome.
    const held = psbt();
    held.api.broadcastPsbt.mockRejectedValueOnce(appError("send.held_until_restart"));
    await held.m.loadText(SIGNED);
    await held.m.broadcast();
    expect(held.m.error).toBe(
      PsbtText.broadcastFailed(
        "The network rejected the transaction, so it was not sent. Its saved copy couldn't be removed: after you restart DashPay Desktop it's listed as pending in Activity and holds its coins until you abandon it there.",
      ),
    );
    expect(held.m.earlier).not.toEqual({ kind: "unknown" });

    // A coin the wallet holds, or another payment spends: not sent, and it can be tried again.
    for (const [code, why] of [
      ["psbt.coin_held", "The wallet is holding one of this payment's coins, so it can't be sent now. If this payment is pending in Activity, use Resend there."],
      ["psbt.coin_spent", "Another payment already spent one of this payment's coins, so it can't be sent."],
      ["psbt.coin_in_use", "Another payment that isn't confirmed yet uses one of this payment's coins, so only one of them can go through. To send this one instead, abandon the other one in Activity first."],
      ["psbt.coin_in_use_no_abandon", "Another payment that isn't confirmed yet uses one of this payment's coins, so this one can't be sent now."],
      ["send.outpoint_unavailable", "A selected coin is no longer available. Choose the coins again."],
    ] as const) {
      const refused = psbt();
      refused.api.broadcastPsbt.mockRejectedValueOnce(appError(code));
      await refused.m.loadText(SIGNED);
      await refused.m.broadcast();
      expect(refused.m.error).toBe(PsbtText.broadcastFailed(why));
      expect(refused.m.earlier).not.toEqual({ kind: "unknown" });
      expect(refused.m.canBroadcast).toBe(true);
    }

    const unknown = psbt();
    unknown.api.broadcastPsbt.mockRejectedValueOnce(appError("psbt.broadcast_unknown"));
    await unknown.m.loadText(SIGNED);
    await unknown.m.broadcast();
    expect(unknown.m.earlier).toEqual({ kind: "unknown" });
    expect(unknown.m.notice).toBe(psbtErrorText(appError("psbt.broadcast_unknown")));
    expect(unknown.m.error).toBeNull();
    expect(unknown.m.canBroadcast).toBe(false);
    // Loading the same PSBT again offers no second broadcast either.
    await unknown.m.loadText(SIGNED);
    expect(unknown.m.canBroadcast).toBe(false);
    expect(unknown.api.broadcastPsbt).toHaveBeenCalledTimes(1);

    // The screen's models share one log: a later tab (a new model) remembers the broadcast too.
    const session = new BroadcastLog();
    const first = psbt();
    const sentBy = new PsbtModel(first.api, first.grants, WALLET_A, TEST_DASH, session);
    await sentBy.loadText(SIGNED);
    await sentBy.broadcast();
    const later = new PsbtModel(first.api, first.grants, WALLET_A, TEST_DASH, session);
    await later.loadText(SIGNED);
    expect(later.earlier).toEqual({ kind: "sent", txid: TXID });
    expect(later.notice).toBe(PsbtText.broadcastEarlier(TXID));
    expect(later.canBroadcast).toBe(false);
  });

  it("D40_aBroadcastIsPendingInEveryTabBeforeItsRequestGoesOut", async () => {
    const session = new BroadcastLog();
    const t = psbt();
    let answer!: (r: unknown) => void;
    t.api.broadcastPsbt.mockImplementation(() => new Promise<string>((ok, no) => (answer = (r) => (typeof r === "string" ? ok(r) : no(r)))));
    const first = new PsbtModel(t.api, t.grants, WALLET_A, TEST_DASH, session);
    await first.loadText(SIGNED);
    let heard = 0;
    session.subscribe(() => (heard += 1));
    const sending = first.broadcast();
    expect(session.get(analysis().unsignedTxid)).toEqual({ kind: "pending" });
    expect(heard).toBeGreaterThan(0);
    // The tab is switched away and back: a new model loads the payment mid-flight.
    const again = new PsbtModel(t.api, t.grants, WALLET_A, TEST_DASH, session);
    await again.loadText(SIGNED);
    expect(again.canBroadcast).toBe(false);
    expect(again.notice).toBe(PsbtText.broadcastPending);
    await again.broadcast();
    expect(t.api.broadcastPsbt).toHaveBeenCalledTimes(1);
    answer(TXID);
    await sending;
    expect(again.notice).toBe(PsbtText.broadcastEarlier(TXID));
    expect(again.canBroadcast).toBe(false);
    expect(first.notice).toBeNull();
    expect(first.message).toBe(PsbtText.broadcastSucceeded(TXID));

    // A refused broadcast leaves nothing pending: the payment can be broadcast again.
    const other = psbt();
    other.api.broadcastPsbt.mockImplementation(() => new Promise<string>((ok, no) => (answer = (r) => (typeof r === "string" ? ok(r) : no(r)))));
    const log = new BroadcastLog();
    const a = new PsbtModel(other.api, other.grants, WALLET_A, TEST_DASH, log);
    const b = new PsbtModel(other.api, other.grants, WALLET_A, TEST_DASH, log);
    await a.loadText(SIGNED);
    await b.loadText(SIGNED);
    const refused = a.broadcast();
    expect(b.canBroadcast).toBe(false);
    answer(appError("psbt.broadcast_rejected"));
    await refused;
    expect(b.canBroadcast).toBe(true);
    expect(b.notice).toBeNull();
  });

  it("D40_theSamePaymentEncodedDifferentlyIsNotBroadcastTwice", async () => {
    const session = new BroadcastLog();
    const t = psbt();
    // The same unsigned transaction and signatures, with an extra PSBT field.
    const annotated = "cHNidP8BAHUCAAAAAw==";
    const elsewhere = "cHNidP8BAHUCAAAABA==";
    t.byPsbt[annotated] = analysis({ unsignedInputs: 0, status: "complete" });
    t.byPsbt[elsewhere] = analysis({ unsignedInputs: 0, status: "complete", unsignedTxid: "ef".repeat(32) });
    const first = new PsbtModel(t.api, t.grants, WALLET_A, TEST_DASH, session);
    await first.loadText(SIGNED);
    await first.broadcast();
    const second = new PsbtModel(t.api, t.grants, WALLET_A, TEST_DASH, session);
    await second.loadText(annotated);
    expect(second.canBroadcast).toBe(false);
    expect(second.notice).toBe(PsbtText.broadcastEarlier(TXID));
    // Another payment is its own.
    await second.loadText(elsewhere);
    expect(second.canBroadcast).toBe(true);
  });

  it("QT079_copyAndClose", async () => {
    const { m } = psbt();
    await m.loadText(UNSIGNED);
    m.copied();
    expect(m.message).toBe(PsbtText.copied);
    m.close();
    expect([m.step, m.psbt, m.analysis, m.message]).toEqual(["empty", null, null, null]);
  });

  it("QT077_saveWritesTheBinaryPsbtThroughTheSaveDialog (D2: the OS asks before replacing)", async () => {
    const { m, api, saved } = psbt();
    await m.loadText(UNSIGNED);
    await m.save();
    expect(saved).toEqual([["psbt", "yPayee000000000000000000000000001-1.50 tDASH.psbt", UNSIGNED]]);
    expect(m.message).toBe(PsbtText.saved);
    m.copied();
    api.saveFileAs.mockResolvedValueOnce(null);
    await m.save();
    expect(m.message).toBe(PsbtText.copied);
    api.saveFileAs.mockRejectedValueOnce(appError("app.file_write"));
    await m.save();
    expect(m.error).toBe(PsbtText.saveFailed);
  });

  it("a failed load keeps the PSBT already open", async () => {
    const { m } = psbt();
    await m.loadText(UNSIGNED);
    await m.loadText("bm90IGEgcHNidA==");
    expect(m.step).toBe("ready");
    expect(m.psbt).toBe(UNSIGNED);
  });

  it("ignores new PSBTs and load errors while signing or broadcasting (#2446)", async () => {
    const OTHER = "cHNidP8BAHUCAAAAAw==";
    const { m, api, byPsbt } = psbt();
    byPsbt[OTHER] = analysis({ unsignedTxid: "ef".repeat(32) });

    // Signing in flight: late paste, unsigned handoff, file open and file error do nothing.
    await m.loadText(UNSIGNED);
    let finishSign: ((v: string) => void) | null = null;
    api.signPsbt.mockImplementationOnce(() => new Promise<string>((r) => (finishSign = r)));
    const signing = m.sign();
    expect(m.step).toBe("signing");
    const analyzeBefore = api.analyzePsbt.mock.calls.length;
    await m.loadText(OTHER);
    await m.loadUnsigned(OTHER, true);
    await m.loadFile({ name: "other.psbt", data: OTHER });
    m.fileFailed(appError("app.file_read"));
    expect(m.psbt).toBe(UNSIGNED);
    expect(m.step).toBe("signing");
    expect(m.error).toBeNull();
    expect(api.analyzePsbt.mock.calls.length).toBe(analyzeBefore);
    await vi.waitFor(() => expect(finishSign).not.toBeNull());
    finishSign!(SIGNED);
    await signing;
    expect(m.psbt).toBe(SIGNED);
    expect(m.step).toBe("ready");

    // Broadcasting in flight: late loads do nothing either.
    let finishBroadcast: ((txid: string) => void) | null = null;
    api.broadcastPsbt.mockImplementationOnce(() => new Promise<string>((r) => (finishBroadcast = r)));
    const broadcasting = m.broadcast();
    expect(m.step).toBe("broadcasting");
    await m.loadText(OTHER);
    await m.loadUnsigned(OTHER, false);
    m.fileFailed(appError("app.file_read"));
    expect(m.psbt).toBe(SIGNED);
    expect(m.step).toBe("broadcasting");
    expect(m.error).toBeNull();
    await vi.waitFor(() => expect(finishBroadcast).not.toBeNull());
    finishBroadcast!(TXID);
    await broadcasting;
    expect(m.step).toBe("broadcast");
  });
});
