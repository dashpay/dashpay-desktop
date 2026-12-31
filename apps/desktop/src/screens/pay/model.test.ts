import { describe, expect, it } from "vitest";
import { errorMessage } from "../../api/errorText";
import { ERROR_CODES } from "../../api/generated/commands";
import type { AppError, CoinJoinStatus, Utxo, LockStatus, PreparedTxSummary, PsbtAnalysis } from "../../api/generated/types";
import {
  acceptAndPayValue,
  addressProblem,
  authRefusal,
  availableLabel,
  broadcastFailure,
  changePolicy,
  coinSource,
  confirmActions,
  contactConfirmActions,
  fundedPromise,
  contactDataText,
  contactsUpdatingNotice,
  estimateRefusal,
  failureText,
  firstBroadcastNotSent,
  NOT_SENT_KEY,
  movedNote,
  notSentOutcome,
  contactPrepareNotSent,
  paysWithUnmixed,
  pendingRefusal,
  pendingRefusalLine,
  PAY_CHECKING,
  PAY_INCOMPLETE,
  PAY_INCOMPLETE_CONTACT,
  reviewBlockedReason,
  confirmedOf,
  credentialPrompt,
  DEFAULT_ADVANCED,
  feeMode,
  keepsPromise,
  receivesChanged,
  MIXED_INPUT_WARNING,
  MIXED_LEFT_OVER_WARNING,
  mixedSendNotes,
  unsignedKeepsPromise,
  outpointKey,
  outpointOf,
  recipientOf,
  selectAllCoins,
  notShieldable,
  mixedFeeText,
  sendErrorText,
  settleNotSent,
  multiRecipientPay,
  receivedAmounts,
  withSubtractFee,
  contactRefusal,
  orderNotSent,
  orderNotSentOutcome,
  PayFundingRefused,
} from "./model";
import { t } from "../../i18n";
import { productName } from "../../i18n/deviceCopy";
import { en } from "../../i18n/en";

const err = (code: AppError["code"], data: AppError["data"] = null): AppError => ({ code, message: code, data });
const lock = (over: Partial<LockStatus> = {}): LockStatus => ({
  state: "unlocked",
  encrypted: true,
  quickUnlockEnrolled: false,
  failedAttempts: 0,
  retryAfterSecs: null,
  walletsWithSecrets: [],
  ...over,
});
const PAYEE = "yXdjeVZqmWp4ZcVJ2Hh8hcFhUzFE8wD1Cd";
const recipient = recipientOf({ address: PAYEE, amount: 50_000_000, subtractFee: false, label: "  Alice ", message: " " });
const estimate = { fee: 226, sizeBytes: 226, inputCount: 1, change: 10, totalSent: 50_000_000, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: false };
const confirmed = confirmedOf(recipient, estimate, { kind: "auto" });

const summary = (over: Partial<PreparedTxSummary> = {}): PreparedTxSummary => ({
  txid: "ab".repeat(32),
  fee: 226,
  feeRatePerKb: 1000,
  sizeBytes: 226,
  inputs: [{ outpoint: { txid: "cd".repeat(32), vout: 0 }, address: null, amount: 50_000_236 }],
  outputs: [
    { address: PAYEE, amount: 50_000_000, isChange: false, label: null, isMine: false },
    { address: "yChange", amount: 10, isChange: true, label: null, isMine: true },
  ],
  totalSent: 50_000_000,
  totalDebit: 50_000_226,
  externalSent: 50_000_000,
  waitsForIncoming: false, spendsFullyMixed: false,
  ...over,
});

describe("the form's draft", () => {
  it("trims label and message to null", () => {
    expect(recipient).toEqual({ address: PAYEE, amount: 50_000_000, subtractFeeFromAmount: false, label: "Alice", message: null });
  });

  it("maps the Advanced panel to the draft's source and fee", () => {
    expect(coinSource(DEFAULT_ADVANCED)).toEqual({ kind: "any" });
    expect(coinSource({ ...DEFAULT_ADVANCED, coins: "mixed" })).toEqual({ kind: "fullyMixedOnly" });
    const key = outpointKey({ txid: "ab".repeat(32), vout: 3 });
    expect(outpointOf(key)).toEqual({ txid: "ab".repeat(32), vout: 3 });
    expect(coinSource({ ...DEFAULT_ADVANCED, coins: "selected", selected: [key] })).toEqual({ kind: "outpoints", outpoints: [outpointOf(key)] });
    expect(feeMode(DEFAULT_ADVANCED)).toEqual({ kind: "recommended", targetBlocks: 6 });
    // A custom rate that does not parse yet holds the payment.
    expect(feeMode({ ...DEFAULT_ADVANCED, fee: { kind: "custom", duffsPerKb: null } })).toBeNull();
    expect(feeMode({ ...DEFAULT_ADVANCED, fee: { kind: "custom", duffsPerKb: 5000 } })).toEqual({ kind: "perKb", duffsPerKb: 5000 });
  });

  it("holds the payment while the custom change address is empty", () => {
    expect(changePolicy(DEFAULT_ADVANCED)).toEqual({ kind: "auto" });
    expect(changePolicy({ ...DEFAULT_ADVANCED, changeAddress: "  " })).toBeNull();
    expect(changePolicy({ ...DEFAULT_ADVANCED, changeAddress: " yChange " })).toEqual({ kind: "address", address: "yChange" });
  });

  it("explains addresses it cannot pay", () => {
    expect(addressProblem({ kind: "core", scriptHash: false })).toBeNull();
    // Paid from the Platform balance (PayFromPlatform), not refused.
    expect(addressProblem({ kind: "platform" })).toBeNull();
    expect(addressProblem({ kind: "shielded" })).toMatch(/shielded address/);
    expect(addressProblem({ kind: "invalid", problem: { kind: "invalidBase58Prefix" } })).toBe("This address is not valid on this network.");
    expect(addressProblem({ kind: "invalid", problem: { kind: "invalidBase58Length" } })).toMatch(/not valid/);
  });
});

describe("the engine's refusals", () => {
  it("puts dash-qt's text on the field it is about", () => {
    expect(sendErrorText(err("send.dust_amount"), "test")).toMatchObject({ field: "amount" });
    expect(sendErrorText(err("send.invalid_address", { kind: "recipient", index: 0 }), "test")).toMatchObject({ field: "address" });
    expect(sendErrorText(err("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 374, available: 1 }), "test")?.text).toBe(
      "The total exceeds your balance when the 0.00000374 tDASH transaction fee is included.",
    );
    expect(sendErrorText(err("send.absurd_fee"), "test")).toEqual({ text: "The fee is absurdly high.", field: null });
    // 0.1.x-bal §1: the engine refuses a payment while a replay runs.
    // A replay ends by itself and needs no Repair; a stopped rescan does.
    const running = sendErrorText(err("rescan_in_progress"), "test");
    expect(running).toEqual({ text: "The wallet is catching up. You can send once it's done.", field: null });
    expect(running?.text).not.toMatch(/Repair|Rescan/);
    expect(sendErrorText(err("rescan_interrupted"), "test")).toEqual({
      text: "The last check was interrupted. Finish it in Repair ▸ Rescan before sending.",
      field: null,
    });
    expect(sendErrorText(err("wallet_not_found"), "test")).toBeNull();
    expect(sendErrorText(new Error("x"), "test")).toBeNull();
  });

  it("names what a normal payment can spend when the amount is over it, and where mixed coins are", () => {
    const over = err("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 65_276_809 });
    const plain = "The amount exceeds your balance.";
    const base = "The amount exceeds the 0.65276809 tDASH a normal payment can spend.";
    const where = "To spend fully mixed coins, choose Advanced ▸ Fully mixed funds only (CoinJoin).";
    // No mixing or mixed coins, or another source: the refusal keeps its plain text.
    const none = { mixed: false, mixing: false, stalled: false };
    const stalledAlone =
      "Denominations this wallet cannot mix stay apart; choose Advanced ▸ Selected coins to spend them, which can link your coins.";
    const stalledAfterMixed = "Denominations this wallet cannot mix use Selected coins there, which can link your coins.";
    const stalledAfterMixing =
      "Denominations this wallet cannot mix use Advanced ▸ Selected coins, which can link your coins.";
    const finishingAlone =
      "Coins still mixing can't be sent yet. Once mixed, send them with Fully mixed funds only.";
    const finishingBeside = "Coins still being mixed can be spent that way once mixing finishes.";
    expect(sendErrorText(over, "test", "DASH")?.text).toBe(plain);
    expect(sendErrorText(over, "test", "DASH", none)?.text).toBe(plain);
    expect(sendErrorText(over, "test", "DASH", { ...none, mixed: true })).toMatchObject({ text: `${base} ${where}`, field: "amount" });
    expect(sendErrorText(over, "test", "DASH", { ...none, mixed: true, mixing: true })?.text).toBe(`${base} ${where} ${finishingBeside}`);
    expect(sendErrorText(over, "test", "DASH", { ...none, mixing: true })?.text).toBe(`${base} ${finishingAlone}`);
    expect(sendErrorText(over, "test", "DASH", { ...none, stalled: true })?.text).toBe(`${base} ${stalledAlone}`);
    expect(sendErrorText(over, "test", "DASH", { ...none, mixed: true, stalled: true })?.text).toBe(`${base} ${where} ${stalledAfterMixed}`);
    expect(sendErrorText(over, "test", "DASH", { ...none, mixing: true, stalled: true })?.text).toBe(`${base} ${finishingAlone} ${stalledAfterMixing}`);
    // Without the engine's figure there is nothing to name.
    expect(sendErrorText(err("send.amount_exceeds_balance"), "test", "DASH", { ...none, mixed: true })?.text).toBe(plain);
  });

  it("says funds are still confirming only when waiting would cover a normal payment, never over unmixable denominations", () => {
    const over = err("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 0 });
    const withFee = err("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 374, available: 5_000_000 });
    const none = { mixed: false, mixing: false, stalled: false };
    const fmt = (duffs: number) => `${duffs} duffs`;
    const confirming = "20000000 duffs is still confirming. Try again in a few minutes.";
    expect(pendingRefusal(over, 5_000_000, 20_000_000, none, fmt)).toBe(confirming);
    expect(pendingRefusal(over, 5_000_000, 20_000_000, undefined, fmt)).toBe(confirming);
    expect(pendingRefusal(over, 5_000_000, 20_000_000, { ...none, mixed: true, mixing: true }, fmt)).toBe(confirming);
    // Denominations this wallet cannot mix: Selected coins spends them, waiting does not.
    expect(pendingRefusal(over, 5_000_000, 20_000_000, { ...none, stalled: true }, fmt)).toBeNull();
    expect(pendingRefusal(over, 5_000_000, 20_000_000, { ...none, mixed: true, stalled: true }, fmt)).toBeNull();
    // Nothing confirming, or more than it would cover: the refusal keeps its own text.
    expect(pendingRefusal(over, 5_000_000, 0, none, fmt)).toBeNull();
    expect(pendingRefusal(over, 30_000_000, 20_000_000, none, fmt)).toBeNull();
    // The fee counts toward what is needed.
    expect(pendingRefusal(withFee, 24_999_626, 20_000_000, none, fmt)).toBe(confirming);
    expect(pendingRefusal(withFee, 24_999_627, 20_000_000, none, fmt)).toBeNull();
    expect(pendingRefusal(err("send.amount_exceeds_balance"), 5_000_000, 20_000_000, none, fmt)).toBeNull();
    expect(pendingRefusal(new Error("no"), 5_000_000, 20_000_000, none, fmt)).toBeNull();
  });

  it("labels Available with the coin source it counts", () => {
    expect(availableLabel("any")).toBe("Available");
    expect(availableLabel("mixed")).toBe("Available (fully mixed)");
    expect(availableLabel("selected")).toBe("Available (selected coins)");
  });

  it("says why a fully mixed payment's fee is absurd: no change, the rest is fee (MX-FEE)", () => {
    const mixed = { recipient, source: { kind: "fullyMixedOnly" } } as const;
    const absurd = err("send.absurd_fee", { kind: "fee", fee: 10_000_200, available: null });
    expect(mixedFeeText(absurd, mixed, "test")).toBe("Mixed coins are spent whole, so the 0.100002 tDASH left over goes to fees.");
    expect(mixedFeeText(err("send.absurd_fee"), mixed, "test")).toBe("Mixed coins are spent whole, so what's left over goes to fees.");
    // Not for other coins, a payment already subtracting the fee, or another refusal.
    expect(mixedFeeText(absurd, { ...mixed, source: { kind: "any" } }, "test")).toBeNull();
    expect(mixedFeeText(absurd, { ...mixed, recipient: withSubtractFee(recipient) }, "test")).toBeNull();
    expect(mixedFeeText(err("send.dust_amount"), mixed, "test")).toBeNull();
    expect(withSubtractFee(recipient)).toEqual({ ...recipient, subtractFeeFromAmount: true });
  });

  it("is not sent only when the engine released a first attempt (E0-13 D8)", () => {
    const held = { txid: "ab".repeat(32), draft: 1, prepared: 2, amount: 5, fee: 1 };
    expect(broadcastFailure(err("send.broadcast_unknown"), "test", held, true)).toMatchObject({ kind: "unknown", retry: true, ...held });
    expect(broadcastFailure(err("send.broadcast_rejected", { kind: "reason", reason: "bad-txns" }), "test", held, true)).toEqual({
      kind: "failed",
      text: "The Dash network refused this payment. You can change it and send again.",
      error: "send.broadcast_rejected: bad-txns",
    });
    for (const code of ["send.no_peers", "send.prepared_tx_spent", "send.cancelled", "app.unknown_handle"] as const)
      expect(broadcastFailure(err(code), "test", held, true).kind).toBe("failed");
    // Its record not written: refused before the hand-off, and a retry would be refused too.
    expect(broadcastFailure(err("storage"), "test", held, true)).toEqual({
      kind: "failed",
      text: "This wallet could not record the payment. Try again.",
      error: "storage",
    });
    expect(broadcastFailure(err("storage"), "test", held, false)).toMatchObject({ kind: "unknown", retry: true });
    // A code the renderer does not know may come after the bytes left: unknown, never abandoned.
    expect(broadcastFailure(err("internal"), "test", held, true)).toMatchObject({ kind: "unknown", retry: true });
    // A retry for a gift card order whose company refuses to answer for it: the first payment may have gone all the same.
    for (const [e, text] of [
      [{ ...err("invalid_argument"), message: "Bitrefill declined the request. Check the details and try again." }, orderNotSent()],
      [err("uri.payment_request_expired"), orderNotSent()],
      [{ ...err("invalid_argument"), message: "A payment was already started for this Bitrefill order." }, "A payment for this order was already started. Check Activity before you pay again."],
      [err("send.no_peers"), failureText(err("send.no_peers"), "test")],
    ] as const) expect(broadcastFailure(e, "test", held, false, "DASH", false, true)).toMatchObject({ kind: "unknown", retry: true, text });
  });

  it("B-29: every code a payment is not sent with reads one sentence that never repeats the title, its code under Details", () => {
    const held = { txid: "ab".repeat(32), draft: 1, prepared: 2, amount: 5, fee: 1 };
    const title = t("pay.result.title.failed");
    const general = t("pay.result.notSent.general");
    const repeats = /not sent|nothing was sent/i;
    const notSent = Object.keys(NOT_SENT_KEY) as AppError["code"][];
    // Every code the first broadcast classes as not sent has its own sentence.
    for (const code of ["send.held_until_restart", "app.unknown_handle", "send.no_peers", "send.broadcast_rejected", "send.prepared_tx_spent", "send.cancelled", "storage", "contact.payment_locked"] as const) {
      expect(firstBroadcastNotSent(err(code), true), code).toBe(true);
      expect(notSent, code).toContain(code);
    }
    for (const code of notSent) {
      const outcome = notSentOutcome(err(code));
      expect(outcome.text, code).not.toBe(general);
      expect(outcome.text, code).not.toMatch(repeats);
      expect(outcome.text, code).not.toContain(title);
      expect(outcome.text, code).toMatch(/^[A-Z].*\.$/);
      expect(outcome.error, code).toBe(code);
      if (firstBroadcastNotSent(err(code), true)) expect(broadcastFailure(err(code), "test", held, true, "DASH", true), code).toEqual({ kind: "failed", text: outcome.text, error: code });
    }
    // Another code reads the general sentence; the node's reason goes with its code; a non-error has no code.
    expect(notSentOutcome(err("invalid_argument"))).toEqual({ kind: "failed", text: general, error: "invalid_argument" });
    expect(notSentOutcome(err("send.broadcast_rejected", { kind: "reason", reason: "min relay fee not met" })).error).toBe("send.broadcast_rejected: min relay fee not met");
    expect(notSentOutcome(new Error("x"))).toEqual({ kind: "failed", text: general });
    // A contact payment's prepare that failed with no words of its own: no money was sent; a code with its
    // own sentence keeps it (an earlier payment to the contact may have gone), and a broadcast never reads so.
    const contactSaid = (e: AppError) => () => contactRefusal(e, "test");
    expect(notSentOutcome(err("internal"), contactSaid(err("internal")), contactPrepareNotSent()).text).toBe("No money was sent. Try again.");
    expect(notSentOutcome(err("invalid_argument"), contactSaid(err("invalid_argument")), contactPrepareNotSent()).text).toBe("No money was sent. Try again.");
    expect(notSentOutcome(err("contact.payment_locked"), contactSaid(err("contact.payment_locked")), contactPrepareNotSent()).text).toBe(
      "Another payment to this contact may have been sent. Try again once it's settled.",
    );
    expect(broadcastFailure(err("send.broadcast_unknown"), "test", held, true, "DASH", true)).toMatchObject({ kind: "unknown", text: "The payment may have been sent: the network did not answer in time." });
    expect(notSentOutcome(err("send.tx_too_large"), contactSaid(err("send.tx_too_large")), contactPrepareNotSent()).text).toBe("The transaction is too large. Send a smaller amount, or choose fewer coins.");
    // An internal error never headlines its engine message, even where the caller has words for others.
    const internal = { ...err("internal"), message: "internal error: Invalid identity data: No DashpayExternalAccount found for contact abc" };
    expect(notSentOutcome(internal, () => failureText(internal, "test", "DASH", true))).toEqual({ kind: "failed", text: general, error: `internal: ${internal.message}` });
    // A gift card's or a swap's refusal says why, in the app's words; one that says nothing reads the general sentence.
    const started = { ...err("invalid_argument"), message: "A payment was already started for this gift card order." };
    expect(notSentOutcome(started, () => failureText(started, "test"))).toEqual({ kind: "failed", text: "A payment for this order was already started. Check Activity before you pay again.", error: "invalid_argument" });
    expect(notSentOutcome(err("wallet"), () => failureText(err("wallet"), "test"))).toEqual({ kind: "failed", text: general, error: "wallet" });
    // An order with no sentence of its own may have been paid before: never "try again".
    expect(notSentOutcome(err("invalid_argument"), () => failureText(err("invalid_argument"), "test"), orderNotSent()).text).toBe("Check the order before you pay again.");
    expect(notSentOutcome(err("uri.payment_request_expired"), () => "unused").text).toBe("This payment request has expired.");
    // A phone names the app as it is called there.
    expect(productName(notSentOutcome(err("send.held_until_restart")).text, "en", true)).toBe(
      "Its coins stay reserved until you restart DashPay. Then abandon it in Activity to get them back.",
    );
    // The review's line keeps its own words.
    expect(failureText(err("send.no_peers"), "test")).toBe("No connection to the Dash network. The payment was not sent.");
  });

  it("never shows the engine's own words, whatever the code", () => {
    const held = { txid: "ab".repeat(32), draft: 1, prepared: 2, amount: 5, fee: 1 };
    for (const code of ERROR_CODES) {
      const e = { code, message: "raw engine words", data: null } as AppError;
      const said = [false, true].flatMap((contact) => [failureText(e, "test", "DASH", contact), estimateRefusal(e, contact, null).general ?? ""]);
      said.push(errorMessage(e), notSentOutcome(e, () => failureText(e, "test")).text, (broadcastFailure(e, "test", held, true) as { text: string }).text);
      for (const text of said) expect(text, code).not.toContain("raw engine");
      expect(failureText(e, "test"), code).toMatch(/^[A-Z]/);
    }
    expect(failureText(new Error("raw engine words"), "test")).toBe("Something went wrong.");
    expect(failureText(err("app.device_unlock_key_lost"), "test")).toBe("Restore this wallet with its recovery phrase to open it again.");
  });

  it("reports a payment not sent even when its abandon is refused", async () => {
    const shown: string[] = [];
    await settleNotSent(() => Promise.reject(err("send.held_until_restart")), () => shown.push("refused"));
    let abandoned = false;
    await settleNotSent(
      async () => {
        abandoned = true;
      },
      () => shown.push("abandoned"),
    );
    await settleNotSent(null, () => shown.push("released"));
    expect(shown).toEqual(["refused", "abandoned", "released"]);
    expect(abandoned).toBe(true);
  });

  it("says a payment not sent whose coins stay reserved needs a restart, with no retry", () => {
    const held = { txid: "ab".repeat(32), draft: 1, prepared: 2, amount: 5, fee: 1 };
    const text =
      "Not sent, but its coins stay reserved until you restart DashPay Desktop. Then abandon it in Activity to get them back.";
    expect(sendErrorText(err("send.held_until_restart"), "test")).toEqual({ text, field: null });
    const result = "Its coins stay reserved until you restart DashPay Desktop. Then abandon it in Activity to get them back.";
    for (const first of [true, false]) expect(broadcastFailure(err("send.held_until_restart"), "test", held, first)).toEqual({ kind: "failed", text: result, error: "send.held_until_restart" });
  });

  it("never turns an unknown payment into not sent on a retry", () => {
    const held = { txid: "ab".repeat(32), draft: 1, prepared: 2, amount: 5, fee: 1 };
    expect(broadcastFailure(err("send.no_peers"), "test", held, false)).toMatchObject({ kind: "unknown", retry: true });
    expect(broadcastFailure(err("send.broadcast_rejected"), "test", held, false)).toMatchObject({ kind: "unknown", retry: true });
    // The handle went with the draft (a lock closed it): still unknown, nothing to retry.
    expect(broadcastFailure(err("app.unknown_handle"), "test", held, false)).toMatchObject({ kind: "unknown", retry: false });
  });
});

describe("a phone's amount line for each refusal of the amount (funds ruling)", () => {
  const none = { mixed: false, mixing: false, stalled: false };
  const lineOf = (e: unknown, mix?: typeof none) => sendErrorText(e, "test", "DASH", mix)?.line;
  it("says each refusal in one short line, true by itself", () => {
    // The engine also refuses an amount past the money supply: never "more than 0" for its code.
    expect(lineOf(err("send.invalid_amount"))).toEqual({ line: "Not a valid amount" });
    expect(lineOf(err("send.dust_amount"))).toEqual({ line: "Too small to send" });
    expect(lineOf(err("send.amount_too_small_after_fee"))).toEqual({ line: "Too small to cover the fee" });
    expect(lineOf(err("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 1 }))).toEqual({ line: "More than you can send" });
    expect(lineOf(err("send.amount_with_fee_exceeds_balance"))).toEqual({ line: "Not enough left for the fee" });
    // The fee that refuses the amount is said on the line, as the window's sentence says it (funds review).
    expect(lineOf(err("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 374, available: 1 }))).toEqual({ line: "Not enough left for the 0.00000374 tDASH fee" });
    expect(sendErrorText(err("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 192, available: 100_000_000 }), "test", "mDASH")?.line).toEqual({ line: "Not enough left for the 0.00192 mtDASH fee" });
    expect(lineOf(err("send.insufficient_mixed_funds", { kind: "duffs", needed: null, available: 65_276_809 }))).toEqual({ line: "Only 0.65276809 tDASH mixed" });
  });

  it("keeps a normal payment's figure on the line and its hints for under Options", () => {
    const over = err("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 65_276_809 });
    const where = "To spend fully mixed coins, choose Advanced ▸ Fully mixed funds only (CoinJoin).";
    const beside = "Coins still being mixed can be spent that way once mixing finishes.";
    const alone = "Coins still mixing can't be sent yet. Once mixed, send them with Fully mixed funds only.";
    expect(lineOf(over, { ...none, mixed: true })).toEqual({ line: "At most 0.65276809 tDASH", hint: where });
    expect(lineOf(over, { ...none, mixing: true })).toEqual({ line: "At most 0.65276809 tDASH", hint: alone });
    expect(lineOf(over, { ...none, mixed: true, mixing: true })).toEqual({ line: "At most 0.65276809 tDASH", hint: `${where} ${beside}` });
  });

  it("says funds still pending with their figure, and when to try again", () => {
    const over = err("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 100 });
    const format = (d: number) => `${d / 1e8} tDASH`;
    expect(pendingRefusalLine(over, 150, 20_000_000, undefined, format)).toEqual({ line: "0.2 tDASH pending", hint: "Try again in a few minutes." });
    expect(pendingRefusalLine(over, 150, 0, undefined, format)).toBeNull();
  });

  it("uses none of the words a phone's refusal must not", () => {
    const lines = Object.values(en.pay.amountLine);
    for (const line of lines) expect(line, line).not.toMatch(/costs|confirming|dust threshold|CoinJoin|Denominations/i);
  });
});

describe("a contact payment's refusals over the contact's data (H-09)", () => {
  const UNCHECKED = "The wallet is still syncing, so nothing was sent. Try again in a few minutes.";
  const MISMATCH = "This contact's payment details couldn't be confirmed, so nothing was sent. Try again later.";

  it("says the wallet is still syncing, or that the contact's details don't match", () => {
    expect(contactDataText(err("platform.context_unavailable"))).toBe(UNCHECKED);
    expect(contactDataText(err("platform.trust_mismatch"))).toBe(MISMATCH);
    expect(contactDataText(err("platform.unavailable"))).toBeNull();
    expect(contactDataText(new Error("x"))).toBeNull();
  });

  it("speaks of the contact only for a contact payment", () => {
    expect(failureText(err("platform.context_unavailable"), "test", "DASH", true)).toBe(UNCHECKED);
    expect(failureText(err("platform.trust_mismatch"), "test", "DASH", true)).toBe(MISMATCH);
    expect(failureText(err("platform.context_unavailable"), "test")).toBe("The wallet is still syncing with Dash Platform. Try again shortly.");
    expect(failureText(err("platform.unavailable"), "test", "DASH", true)).toBe("Could not reach Dash Platform. Try again.");
  });
});

describe("a contact payment waiting for the contacts to be re-checked after a launch (H-09)", () => {
  const NOTICE = "The wallet is still syncing, so nothing was sent. Try again in a moment.";
  const MISMATCH = "This contact's payment details couldn't be confirmed, so nothing was sent. Try again later.";

  it("is a notice with Try again, not an error", () => {
    const notice = { kind: "updating", text: NOTICE };
    expect(contactsUpdatingNotice(err("platform.context_unavailable"), true)).toEqual(notice);
    expect(estimateRefusal(err("platform.context_unavailable"), true, null)).toEqual({ general: null, notice });
    // An accept that went through first is said first.
    expect(contactsUpdatingNotice(err("platform.context_unavailable"), true, "You and Erin are now contacts.")).toEqual({ kind: "updating", text: `You and Erin are now contacts. ${NOTICE}` });
  });

  it("says syncing only while the wallet syncs; once caught up it names no cause it cannot know", () => {
    const UNPAYABLE = "This contact can't be paid right now, so nothing was sent. Try again later.";
    expect(contactsUpdatingNotice(err("platform.context_unavailable"), true, null, false)).toEqual({ kind: "updating", text: UNPAYABLE });
    expect(estimateRefusal(err("platform.context_unavailable"), true, null, false)).toEqual({ general: null, notice: { kind: "updating", text: UNPAYABLE } });
    expect(failureText(err("platform.context_unavailable"), "test", "DASH", true, false)).toBe(UNPAYABLE);
    expect(failureText(err("platform.context_unavailable"), "test", "DASH", true, true)).toBe("The wallet is still syncing, so nothing was sent. Try again in a few minutes.");
  });

  it("keeps a mismatch an error", () => {
    expect(contactsUpdatingNotice(err("platform.trust_mismatch"), true)).toBeNull();
    expect(estimateRefusal(err("platform.trust_mismatch"), true, null)).toEqual({ general: MISMATCH, notice: null });
    expect(failureText(err("platform.trust_mismatch"), "test", "DASH", true)).toBe(MISMATCH);
  });

  it("leaves a payment to an address, and every other refusal, its own words", () => {
    expect(contactsUpdatingNotice(err("platform.context_unavailable"), false)).toBeNull();
    expect(estimateRefusal(err("platform.context_unavailable"), false, null)).toEqual({ general: "The wallet is still syncing with Dash Platform. Try again shortly.", notice: null });
    expect(failureText(err("platform.context_unavailable"), "test")).toBe("The wallet is still syncing with Dash Platform. Try again shortly.");
    expect(contactsUpdatingNotice(err("platform.unavailable"), true)).toBeNull();
    expect(estimateRefusal(err("uri.payment_request_expired"), false, null).general).toBe("This payment request has expired. The payment was not sent.");
    expect(estimateRefusal(err("send.dust_amount"), true, "Too small.")).toEqual({ general: "Too small.", notice: null });
  });
});

describe("the payment policy (E0-13 D11, U-03 D3)", () => {
  it("asks for the passphrase unless the signing window covers the amount", () => {
    const covered = { open: true, limitDuffs: 50_000_000, amount: 1_000 };
    expect(credentialPrompt(lock(), true, covered)).toBe("passphrase");
    // Not known yet: ask, never assume the weaker rule.
    expect(credentialPrompt(lock(), undefined, covered)).toBe("passphrase");
    expect(credentialPrompt(undefined, false, covered)).toBe("passphrase");
    expect(credentialPrompt(lock(), false, null)).toBe("passphrase");
    expect(credentialPrompt(lock(), false, { open: false, limitDuffs: 50_000_000, amount: 1_000 })).toBe("passphrase");
    expect(credentialPrompt(lock(), false, { open: true, limitDuffs: 50_000_000, amount: 50_000_001 })).toBe("passphrase");
    expect(credentialPrompt(lock(), false, covered)).toBe("none");
    expect(credentialPrompt(lock(), false, { open: true, limitDuffs: 50_000_000, amount: 50_000_000 })).toBe("none");
    expect(credentialPrompt(lock({ encrypted: false }), true, null)).toBe("none");
  });

  it("counts Accept and pay's quoted credits exactly, rounded up to whole duffs", () => {
    expect(acceptAndPayValue(1_000, { maxDuffs: 5, maxCredits: "1" })).toBe(1_006n);
    expect(acceptAndPayValue(0, { maxDuffs: 0, maxCredits: "150000000" })).toBe(150_000n);
    // Above 2^53 a Number rounds this to a whole number of duffs and drops the partial one.
    const credits = "9007199254741001";
    expect(Math.ceil(Number(credits) / 1000)).toBe(9_007_199_254_741);
    expect(acceptAndPayValue(0, { maxDuffs: 0, maxCredits: credits })).toBe(9_007_199_254_742n);
    // Past 2^53 duffs too: one duff over the window is still over.
    const limit = 2 ** 53;
    const over = { open: true, limitDuffs: limit, amount: acceptAndPayValue(limit, { maxDuffs: 0, maxCredits: "1" }) };
    expect(credentialPrompt(lock(), false, over)).toBe("passphrase");
    const at = { open: true, limitDuffs: limit, amount: acceptAndPayValue(limit, { maxDuffs: 0, maxCredits: "0" }) };
    expect(credentialPrompt(lock(), false, at)).toBe("none");
  });

  it("reads authorize's refusals", () => {
    expect(authRefusal(err("vault.credential_required"))).toEqual({ kind: "needsPassphrase" });
    expect(authRefusal(err("vault.quick_unlock_limit_exceeded"))).toEqual({ kind: "needsPassphrase" });
    expect(authRefusal(err("platform.unavailable")).kind).toBe("other");
    expect(authRefusal(err("vault.wrong_passphrase", { kind: "wrongPassphrase", failedAttempts: 3, retryAfterSecs: 30 }))).toEqual({
      kind: "wrongPassphrase",
      text: "The passphrase you entered was incorrect. 3 failed attempts.",
      waitSecs: 30,
    });
    expect(authRefusal(err("vault.throttled", { kind: "retryAfter", secs: 90 }))).toEqual({ kind: "wrongPassphrase", text: "Too many attempts.", waitSecs: 90 });
    expect(authRefusal(err("vault.wrong_passphrase", { kind: "wrongPassphrase", failedAttempts: 1, retryAfterSecs: null }))).toMatchObject({ waitSecs: 0 });
    expect(authRefusal(err("vault.no_vault")).kind).toBe("other");
    for (const code of ["app.device_unlock_cancelled", "app.device_unlock_locked_out", "app.device_unlock_required"] as const) {
      expect(authRefusal(err(code))).toMatchObject({ kind: "wrongPassphrase", waitSecs: 0 });
      expect((authRefusal(err(code)) as { text: string }).text).not.toBe("");
    }
  });

  it("a cancelled or failed phone prompt is a refusal the same button retries; a lost key is not", () => {
    // Nothing was authorized, no attempt counted: the review stays and asks again (docs/design/MOBILE-UNLOCK.md).
    for (const code of ["app.device_unlock_cancelled", "app.device_unlock_timeout", "app.device_unlock_locked_out", "app.device_unlock_failed"] as const)
      expect(authRefusal(err(code)), code).toMatchObject({ kind: "wrongPassphrase", waitSecs: 0 });
    expect(authRefusal(err("app.device_unlock_cancelled"))).toMatchObject({ text: "Cancelled. Nothing changed." });
    expect(authRefusal(err("app.device_unlock_key_lost")).kind).toBe("other");
    expect(authRefusal(err("app.device_unlock_not_protected")).kind).toBe("other");
  });
});

describe("a payment another balance funded first", () => {
  // The review: 50,000,000 with a fee of 226, the move's 275,191 and the 2,000 moved for the fee.
  const shown = confirmedOf(recipient, { ...estimate, fee: 226 + 275_191 + 2_000, change: null, sizeBytes: 0 }, { kind: "auto" });
  const fresh = { ...estimate, fee: 374, sizeBytes: 374, inputCount: 2, change: 1_852 };

  it("is signed against the Dash wallet's own estimate of the reviewed payment", () => {
    const kept = fundedPromise(shown, fresh, 275_191)!;
    expect(kept.estimate).toEqual(fresh);
    expect(kept.total).toBe(50_000_374);
    expect([kept.recipient, kept.changeAddress, kept.more]).toEqual([shown.recipient, shown.changeAddress, shown.more]);
    const input = summary().inputs[0];
    const signed = summary({
      fee: 374,
      sizeBytes: 374,
      inputs: [input, { ...input, outpoint: { ...input.outpoint, vout: 1 } }],
      outputs: [summary().outputs[0], { ...summary().outputs[1], amount: 1_852 }],
      totalDebit: 50_000_374,
    });
    expect(keepsPromise(kept, signed)).toBe(true);
    // The review's own figures are no longer the promise: its fee held the move's cost.
    expect(keepsPromise(shown, signed)).toBe(false);
    expect(keepsPromise(kept, { ...signed, spendsFullyMixed: true })).toBe(false);
  });

  it("is not the reviewed payment with another amount, or a fee above the review's less the move's cost", () => {
    expect(fundedPromise(shown, { ...fresh, totalSent: 50_000_001 }, 275_191)).toBeNull();
    expect(fundedPromise(shown, { ...fresh, fee: 2_226 }, 275_191)).not.toBeNull();
    // The move's cost is Shielded's to pay: the payment's fee may not take its place.
    expect(fundedPromise(shown, { ...fresh, fee: 2_227 }, 275_191)).toBeNull();
    expect(fundedPromise(shown, { ...fresh, fee: 277_417 }, 275_191)).toBeNull();
  });

  it("spends no fully mixed coin and waits for no incoming payment the review did not name", () => {
    expect(fundedPromise(shown, { ...fresh, spendsFullyMixed: true }, 275_191)).toBeNull();
    expect(fundedPromise(shown, { ...fresh, waitsForIncoming: true }, 275_191)).toBeNull();
    const said = confirmedOf(recipient, { ...shown.estimate, spendsFullyMixed: true }, { kind: "auto" });
    // The review's word stays the promise: a signed plan is judged against it, whatever the fresh estimate said.
    expect(fundedPromise(said, fresh, 275_191)!.estimate.spendsFullyMixed).toBe(true);
    expect(fundedPromise(said, { ...fresh, spendsFullyMixed: true }, 275_191)!.estimate.spendsFullyMixed).toBe(true);
    expect(fundedPromise(shown, fresh, 275_191)!.estimate.spendsFullyMixed).toBe(false);
  });
});

describe("the confirm sheet's promise (U-03 D2)", () => {
  it("is broken by a signed plan that waits for an incoming payment or spends fully mixed coins the review did not name", () => {
    expect(keepsPromise(confirmed, summary())).toBe(true);
    expect(keepsPromise(confirmed, summary({ waitsForIncoming: true }))).toBe(false);
    expect(keepsPromise(confirmed, summary({ spendsFullyMixed: true }))).toBe(false);
    const said = confirmedOf(recipient, { ...estimate, waitsForIncoming: true, spendsFullyMixed: true }, { kind: "auto" });
    expect(keepsPromise(said, summary({ waitsForIncoming: true, spendsFullyMixed: true }))).toBe(true);
    // Saying more than is then signed keeps it.
    expect(keepsPromise(said, summary())).toBe(true);
  });

  it("is broken by a payment re-planned with other coins of the same total", () => {
    // Ten 0.100001 denominations make the same total as one 1.00001: Send must not quietly spend
    // ten mixed coins where the sheet showed one.
    expect(keepsPromise(confirmed, summary())).toBe(true);
    const input = summary().inputs[0];
    const ten = Array.from({ length: 10 }, (_, vout) => ({ ...input, outpoint: { ...input.outpoint, vout }, amount: 5_000_023 }));
    expect(keepsPromise(confirmed, summary({ inputs: [...ten, { ...input, amount: 6 }] }))).toBe(false);
  });

  it("caps the grant at the amount plus the fee", () => {
    expect(confirmed.total).toBe(50_000_226);
  });

  it("counts the change in the cap when it goes to a custom address (D21)", () => {
    const custom = confirmedOf(recipient, estimate, { kind: "address", address: "yForeign" });
    expect(custom).toMatchObject({ changeAddress: "yForeign", total: 50_000_236 });
    const outputs = summary().outputs;
    const foreign = summary({ outputs: [outputs[0], { ...outputs[1], address: "yForeign", isMine: false }], totalDebit: 50_000_236 });
    expect(keepsPromise(custom, foreign)).toBe(true);
    expect(keepsPromise(confirmed, foreign)).toBe(false);
    // An output the sheet never showed, paid for by smaller change, within the total.
    const extra = { address: "yForeign2", amount: 5, isChange: false, label: null, isMine: false };
    expect(keepsPromise(custom, summary({ outputs: [outputs[0], extra, { ...outputs[1], address: "yForeign", amount: 5, isMine: false }], totalDebit: 50_000_236 }))).toBe(false);
    // Change somewhere the sheet did not show.
    expect(keepsPromise(custom, summary({ outputs: [outputs[0], { ...outputs[1], address: "yElse", isMine: false }], totalDebit: 50_000_236 }))).toBe(false);
  });

  it("holds when the signed transaction pays what the sheet showed", () => {
    expect(keepsPromise(confirmed, summary())).toBe(true);
  });

  it("refuses a fee/change trade that stays within the D21 cap (D23)", () => {
    const custom = confirmedOf(recipient, estimate, { kind: "address", address: "yForeign" });
    const outputs = summary().outputs;
    // 4 duffs moved from the custom change to the fee: same debit, same cap, a different payment.
    const traded = summary({ fee: 230, outputs: [outputs[0], { ...outputs[1], address: "yForeign", amount: 6, isMine: false }], totalDebit: 50_000_236 });
    expect(traded.totalDebit).toBeLessThanOrEqual(custom.total);
    expect(keepsPromise(custom, traded)).toBe(false);
  });

  it("refuses a different fee even with the total unchanged (D23)", () => {
    expect(keepsPromise(confirmed, summary({ fee: 230 }))).toBe(false);
    // And different wallet-owned change, as when the coins changed.
    const outputs = summary().outputs;
    expect(keepsPromise(confirmed, summary({ outputs: [outputs[0], { ...outputs[1], amount: 11 }] }))).toBe(false);
  });

  it("passes an exact match, also when the payment or the custom change stays in the wallet", () => {
    const outputs = summary().outputs;
    const custom = confirmedOf(recipient, estimate, { kind: "address", address: "yOwn" });
    expect(keepsPromise(custom, summary({ outputs: [outputs[0], { ...outputs[1], address: "yOwn", isMine: true }], totalDebit: 50_000_226 }))).toBe(true);
    // Paying one of the wallet's own addresses: only the fee leaves it.
    expect(keepsPromise(confirmed, summary({ outputs: [{ ...outputs[0], isMine: true }, outputs[1]], totalDebit: 226, externalSent: 0 }))).toBe(true);
    expect(keepsPromise(confirmed, summary({ outputs: [{ ...outputs[0], isMine: true }, outputs[1]], totalDebit: 50_000_226 }))).toBe(false);
  });

  it("#2870 a refused approval sends a payment less its fee back to its review, and no other", () => {
    const less = confirmedOf({ ...recipient, subtractFeeFromAmount: true }, estimate, { kind: "auto" });
    const refused = err("send.grant_invalid");
    expect(receivesChanged(refused, less)).toBe(true);
    expect(receivesChanged(refused, confirmedOf(recipient, estimate, { kind: "auto" }, [{ ...recipient, subtractFeeFromAmount: true }]))).toBe(true);
    expect(receivesChanged(refused, confirmed)).toBe(false);
    expect(receivesChanged(err("send.vault_locked"), less)).toBe(false);
  });

  it("fails when the payee, the amount or the debit differ", () => {
    const outputs = summary().outputs;
    expect(keepsPromise(confirmed, summary({ outputs: [{ ...outputs[0], address: "yOther" }, outputs[1]] }))).toBe(false);
    expect(keepsPromise(confirmed, summary({ outputs: [{ ...outputs[0], amount: 49_000_000 }, outputs[1]], totalSent: 49_000_000 }))).toBe(false);
    expect(keepsPromise(confirmed, summary({ totalDebit: 50_000_227 }))).toBe(false);
    expect(keepsPromise(confirmed, summary({ totalDebit: 50_000_225 }))).toBe(false);
    // A change output to the payee's address does not count as paying it.
    expect(keepsPromise(confirmed, summary({ outputs: [{ ...outputs[0], amount: 25_000_000 }, { ...outputs[1], address: PAYEE, amount: 25_000_000 }] }))).toBe(false);
  });

  it("allows exactly one zero-value OP_RETURN memo output only when hasSwapMemo is set", () => {
    const outputs = summary().outputs;
    const opReturn = { address: null, amount: 0, isChange: false, label: null, isMine: false };
    const withMemo = summary({ outputs: [outputs[0], opReturn, outputs[1]] });
    expect(keepsPromise(confirmed, withMemo)).toBe(false);
    expect(keepsPromise({ ...confirmed, hasSwapMemo: true }, withMemo)).toBe(true);
    expect(keepsPromise({ ...confirmed, hasSwapMemo: true }, summary())).toBe(false);
    expect(keepsPromise({ ...confirmed, hasSwapMemo: true }, summary({ outputs: [outputs[0], opReturn, opReturn, outputs[1]] }))).toBe(false);
  });
});

describe("Create Unsigned keeps the sheet's promise (U-05 D37)", () => {
  const unsigned = (over: Partial<PsbtAnalysis> = {}): PsbtAnalysis => ({
    outputs: [
      { address: PAYEE, amount: 50_000_000, isMine: false },
      { address: "yOwnChange", amount: 10, isMine: true },
    ],
    fee: 226,
    total: 50_000_226,
    unsignedInputs: 1,
    status: "needsSignatures",
    signability: "canSign",
    externalSent: 50_000_000,
    finalizedTxid: null,
    unsignedTxid: "cd".repeat(32),
    ...over,
  });
  const [pay, change] = unsigned().outputs;

  it("holds for the PSBT of the plan the sheet showed", () => {
    expect(unsignedKeepsPromise(confirmed, unsigned())).toBe(true);
    const custom = confirmedOf(recipient, estimate, { kind: "address", address: "yForeign" });
    expect(unsignedKeepsPromise(custom, unsigned({ outputs: [pay, { address: "yForeign", amount: 10, isMine: false }] }))).toBe(true);
    // Change somewhere other than the custom address the sheet showed.
    expect(unsignedKeepsPromise(custom, unsigned())).toBe(false);
    // No change: the payment alone.
    const whole = confirmedOf(recipient, { ...estimate, change: null }, { kind: "auto" });
    expect(unsignedKeepsPromise(whole, unsigned({ outputs: [pay] }))).toBe(true);
    expect(unsignedKeepsPromise(whole, unsigned())).toBe(false);
    // Subtract fee: the recipient gets the estimate's amount after the fee.
    const net = recipientOf({ address: PAYEE, amount: 50_000_000, subtractFee: true, label: "", message: "" });
    const lessFee = confirmedOf(net, { ...estimate, totalSent: 49_999_774 }, { kind: "auto" });
    expect(unsignedKeepsPromise(lessFee, unsigned({ outputs: [{ ...pay, amount: 49_999_774 }, change] }))).toBe(true);
    expect(unsignedKeepsPromise(lessFee, unsigned())).toBe(false);
    // Change sent back to the recipient's own address, as the sheet showed.
    const back = confirmedOf(recipient, estimate, { kind: "address", address: PAYEE });
    expect(unsignedKeepsPromise(back, unsigned({ outputs: [{ ...pay, amount: 10 }, pay] }))).toBe(true);
    expect(unsignedKeepsPromise(back, unsigned({ outputs: [pay, pay] }))).toBe(false);
  });

  it("refuses a plan that changed after the estimate: fee, change, amount, coins or outputs", () => {
    expect(unsignedKeepsPromise(confirmed, unsigned({ fee: 400, outputs: [pay, { ...change, amount: 1 }] }))).toBe(false);
    expect(unsignedKeepsPromise(confirmed, unsigned({ outputs: [pay] }))).toBe(false);
    // A subtract-fee payment that now pays less.
    expect(unsignedKeepsPromise(confirmed, unsigned({ outputs: [{ ...pay, amount: 49_999_000 }, change] }))).toBe(false);
    // Another coin (the fee estimate rounded to the same).
    expect(unsignedKeepsPromise(confirmed, unsigned({ unsignedInputs: 2 }))).toBe(false);
    expect(unsignedKeepsPromise(confirmed, unsigned({ outputs: [pay, change, { address: "yOther", amount: 5, isMine: false }] }))).toBe(false);
    expect(unsignedKeepsPromise(confirmed, unsigned({ outputs: [pay, { ...change, isMine: false }] }))).toBe(false);
    expect(unsignedKeepsPromise(confirmed, unsigned({ fee: null }))).toBe(false);
  });
});

describe("what the confirm sheet offers (P15)", () => {
  it("sends, under a credential, from a wallet that signs", () => {
    expect(confirmActions(false, false)).toEqual({ send: true, credential: true, unsignedFirst: false });
  });

  it("makes only a PSBT when Advanced asked for one, even from a wallet that signs", () => {
    expect(confirmActions(true, false)).toEqual({ send: false, credential: false, unsignedFirst: true });
  });

  it("makes only a PSBT from a watch-only wallet, asked or not", () => {
    expect(confirmActions(false, true)).toEqual({ send: false, credential: false, unsignedFirst: true });
    expect(confirmActions(true, true)).toEqual({ send: false, credential: false, unsignedFirst: true });
  });

  it("holds Send while the wallet is not known", () => {
    expect(confirmActions(false, undefined)).toEqual({ send: false, credential: false, unsignedFirst: false });
  });
});

describe("what a contact's confirm sheet offers (#82)", () => {
  it("sends, under a credential, from a wallet that signs", () => {
    expect(contactConfirmActions(false)).toEqual({ send: true, credential: true, unsignedFirst: false });
  });

  it("never turns into the unsigned review: a contact payment cannot make a PSBT", () => {
    expect(contactConfirmActions(true)).toEqual({ send: false, credential: false, unsignedFirst: false });
  });

  it("holds Send while the wallet is not known", () => {
    expect(contactConfirmActions(undefined)).toEqual({ send: false, credential: false, unsignedFirst: false });
  });
});

describe("why a payment cannot be reviewed yet (P15)", () => {
  it("gives no reason once it can", () => {
    expect(reviewBlockedReason(true, ["stale"], true)).toBeNull();
  });

  it("names the first field problem the form shows, not an incomplete form", () => {
    const wrongNetwork = "This is a Mainnet address. This wallet is on Testnet.";
    expect(reviewBlockedReason(false, [wrongNetwork, null, undefined, "general"], true)).toBe(wrongNetwork);
    expect(reviewBlockedReason(false, [null, undefined, "Enter a valid amount."], false)).toBe("Enter a valid amount.");
  });

  it("falls back to incomplete or still being checked", () => {
    expect(reviewBlockedReason(false, [null, undefined, ""], false)).toBe(PAY_INCOMPLETE);
    expect(reviewBlockedReason(false, [null], true)).toBe(PAY_CHECKING);
  });

  it("asks only for what is missing: both, the amount, or whom to pay", () => {
    expect(PAY_INCOMPLETE_CONTACT).toBe("Enter an amount first.");
    expect(PAY_INCOMPLETE).toBe("Enter an address and an amount first.");
    expect(reviewBlockedReason(false, [null], false, "contact")).toBe(PAY_INCOMPLETE_CONTACT);
    expect(reviewBlockedReason(false, [null], false, "address")).toBe(PAY_INCOMPLETE);
    expect(reviewBlockedReason(false, [null], false, "recipient")).toBe("Choose a recipient first.");
    expect(reviewBlockedReason(false, [null], true, "contact")).toBe(PAY_CHECKING);
  });
});

describe("mixedSendNotes (U-06b)", () => {
  const est = (inputCount: number, leftOver = 0) => ({ inputCount, leftOver });

  it("warns from 10 coins, as dash-qt does", () => {
    expect(MIXED_INPUT_WARNING).toBe(10);
    expect(mixedSendNotes("mixed", est(9), false)).toEqual({ inputCount: 9, manyCoins: false, leftOver: null, largeLeftOver: false });
    expect(mixedSendNotes("mixed", est(10), false)?.manyCoins).toBe(true);
    expect(mixedSendNotes("mixed", est(11), false)?.manyCoins).toBe(true);
    expect(mixedSendNotes("mixed", est(1), false)?.manyCoins).toBe(false);
  });

  it("names the left-over only when there is one", () => {
    expect(mixedSendNotes("mixed", est(2, 0), false)?.leftOver).toBeNull();
    expect(mixedSendNotes("mixed", est(2, 49_999_660), false)?.leftOver).toBe(49_999_660);
  });

  it("warns about a left-over from 0.01 DASH (#668)", () => {
    expect(MIXED_LEFT_OVER_WARNING).toBe(1_000_000);
    expect(mixedSendNotes("mixed", est(2, 999_999), false)?.largeLeftOver).toBe(false);
    expect(mixedSendNotes("mixed", est(2, 1_000_000), false)?.largeLeftOver).toBe(true);
    expect(mixedSendNotes("mixed", est(2), false)?.largeLeftOver).toBe(false);
  });

  it("leaves the left-over to the note while the 10% fee warning shows", () => {
    expect(mixedSendNotes("mixed", est(2, 1_000_000), true)).toEqual({ inputCount: 2, manyCoins: false, leftOver: 1_000_000, largeLeftOver: false });
  });

  it("says nothing for any other coin source", () => {
    expect(mixedSendNotes("any", est(11, 500), false)).toBeNull();
    expect(mixedSendNotes("selected", est(11, 500), false)).toBeNull();
  });
});

describe("paysWithUnmixed", () => {
  const status = (state: CoinJoinStatus["state"], fullyMixed: number) =>
    ({ state, balances: { fullyMixed }, amountAndRounds: { rounds: 4 } }) as unknown as CoinJoinStatus;
  const coin = (vout: number, denominated: boolean, rounds: number | null, amount = 100_000_000) =>
    ({ outpoint: { txid: "aa".repeat(32), vout }, amount, coinjoinDenominated: denominated, coinjoinRounds: rounds, spendable: true, confirmations: 3, assetLockSpendable: !denominated, reserved: false, userLocked: false, excluded: null, pendingUnproven: false, dustLocked: false, receivedUnconfirmed: false }) as unknown as Utxo;
  const key = (vout: number) => `${"aa".repeat(32)}:${vout}`;
  const coins = [coin(0, false, null), coin(1, true, 4), coin(2, true, 7), coin(3, true, 2), coin(4, true, null)];
  const selected = (...vouts: number[]) => ({ ...DEFAULT_ADVANCED, coins: "selected" as const, selected: vouts.map(key) });

  it("says Any available funds is unmixed only when the plain coins alone pay it: the engine plans with them first", () => {
    const est = (totalSent: number, fee = 226, spendsFullyMixed = false, leftOver = 0, sizeBytes = 226) => ({ totalSent, fee, leftOver, sizeBytes, spendsFullyMixed });
    expect(paysWithUnmixed(DEFAULT_ADVANCED, coins, status("mixing", 0), est(50_000_000))).toBe(true);
    expect(paysWithUnmixed(DEFAULT_ADVANCED, coins, status("idle", 1), est(50_000_000))).toBe(true);
    // More than the one plain coin holds: the plan may take denominations alone, so nothing is said.
    expect(paysWithUnmixed(DEFAULT_ADVANCED, coins, status("idle", 1), est(150_000_000))).toBe(false);
    // Only denominations in the wallet: never "not mixed".
    const denoms = coins.filter((c) => c.coinjoinDenominated);
    expect(paysWithUnmixed(DEFAULT_ADVANCED, denoms, status("idle", 1), est(1_000))).toBe(false);
    // A coin a normal payment does not take by itself (a collateral, unconfirmed change) does not count.
    const held = [{ ...coins[0], assetLockSpendable: false }, ...denoms];
    expect(paysWithUnmixed(DEFAULT_ADVANCED, held, status("idle", 1), est(1_000))).toBe(false);
    // A plan that reached the fully mixed coins did not pay with the plain ones alone.
    expect(paysWithUnmixed(DEFAULT_ADVANCED, coins, status("idle", 1), est(1_000, 226, true))).toBe(false);
    // Many small plain coins at a high rate: their own inputs' fee is counted, so nothing is said.
    const small = Array.from({ length: 20 }, (_, i) => coin(10 + i, false, null, 60_000));
    expect(paysWithUnmixed(DEFAULT_ADVANCED, small, status("idle", 1), est(1_180_000, 2_260))).toBe(false);
    expect(paysWithUnmixed(DEFAULT_ADVANCED, small, status("idle", 1), est(1_180_000, 226))).toBe(true);
    // A dust rest in the fee is not rate: the same plan with 2_034 of it left over is at 1 duff a byte.
    expect(paysWithUnmixed(DEFAULT_ADVANCED, small, status("idle", 1), est(1_180_000, 2_260, false, 2_034))).toBe(true);
    // No size, or more plain coins than a payment may carry: unknown.
    expect(paysWithUnmixed(DEFAULT_ADVANCED, coins, status("idle", 1), est(1_000, 226, false, 0, 0))).toBe(false);
    const many = Array.from({ length: 501 }, (_, i) => coin(100 + i, false, null, 1_000_000));
    expect(paysWithUnmixed(DEFAULT_ADVANCED, many, status("idle", 1), est(1_000))).toBe(false);
    // Unconfirmed plain coins may be held back for their chain: they do not count.
    expect(paysWithUnmixed(DEFAULT_ADVANCED, [{ ...coins[0], confirmations: 0 }, ...denoms], status("idle", 1), est(1_000))).toBe(false);
    // Unread coins or no estimate: unknown, so nothing.
    expect(paysWithUnmixed(DEFAULT_ADVANCED, undefined, status("mixing", 0), est(1_000))).toBe(false);
    expect(paysWithUnmixed(DEFAULT_ADVANCED, coins, status("mixing", 0))).toBe(false);
  });

  it("says nothing in a wallet that does not mix, with an unknown status, or for a fully mixed payment", () => {
    expect(paysWithUnmixed(DEFAULT_ADVANCED, coins, status("idle", 0))).toBe(false);
    expect(paysWithUnmixed(DEFAULT_ADVANCED, coins, undefined)).toBe(false);
    expect(paysWithUnmixed({ ...DEFAULT_ADVANCED, coins: "mixed" }, coins, status("mixing", 5))).toBe(false);
  });

  it("says nothing for a selection of mixed coins, and says it once one selected coin is not mixed", () => {
    expect(paysWithUnmixed(selected(1, 2), coins, status("mixing", 5))).toBe(false);
    expect(paysWithUnmixed(selected(1, 0), coins, status("mixing", 5))).toBe(true);
    expect(paysWithUnmixed(selected(0), undefined, status("mixing", 5))).toBe(false);
  });

  it("does not call a partly mixed denomination, or one whose rounds are unknown, unmixed", () => {
    expect(paysWithUnmixed(selected(3), coins, status("mixing", 5))).toBe(false);
    expect(paysWithUnmixed(selected(4), coins, status("mixing", 5))).toBe(false);
    expect(paysWithUnmixed(selected(3, 4, 0), coins, status("mixing", 5))).toBe(true);
  });
});

describe("Choose coins' Select all", () => {
  const coin = (vout: number, more: Partial<Utxo> = {}) =>
    ({ outpoint: { txid: "bb".repeat(32), vout }, amount: 100_000_000, coinjoinDenominated: false, coinjoinRounds: null, spendable: true, confirmations: 3, reserved: false, userLocked: false, excluded: null, pendingUnproven: false, dustLocked: false, receivedUnconfirmed: false, ...more }) as unknown as Utxo;
  const key = (vout: number) => `${"bb".repeat(32)}:${vout}`;
  const mixed = [4, 1, 0, null].map((coinjoinRounds, i) => coin(10 + i, { coinjoinDenominated: true, coinjoinRounds }));
  const plain = [coin(0), coin(1)];

  it("leaves out mixed coins, partly mixed ones and ones whose rounds are unknown", () => {
    expect(selectAllCoins([...mixed, ...plain], [])).toEqual({ none: false, next: [key(0), key(1)] });
    // One ticked on its own stays.
    expect(selectAllCoins([...mixed, ...plain], [key(11)])).toEqual({ none: false, next: [key(11), key(0), key(1)] });
  });

  it("leaves out what else is on the CoinJoin account: the payment refuses it", () => {
    expect(selectAllCoins([coin(5, { coinjoinAccount: true }), ...plain], [])).toEqual({ none: false, next: [key(0), key(1)] });
  });

  it("for a Shielded address takes only what its lock takes", () => {
    const change = coin(6, { assetLockSpendable: false, confirmations: 0 });
    const lockable = plain.map((u) => ({ ...u, assetLockSpendable: true }));
    expect(selectAllCoins([change, ...lockable], [])).toEqual({ none: false, next: [key(6), key(0), key(1)] });
    expect(selectAllCoins([change, ...lockable], [], notShieldable)).toEqual({ none: false, next: [key(0), key(1)] });
    // One ticked before that isn't taken goes: what is left can pay. A hidden one isn't touched.
    expect(selectAllCoins([change, ...lockable], [key(6)], notShieldable)).toEqual({ none: false, next: [key(0), key(1)] });
    expect(selectAllCoins(lockable, [key(6)], notShieldable)).toEqual({ none: false, next: [key(6), key(0), key(1)] });
    expect(selectAllCoins([change, ...lockable], [key(6), key(0), key(1)], notShieldable)).toEqual({ none: true, next: [] });
  });

  it("clears every visible coin once it has nothing left to take, and no hidden one", () => {
    expect(selectAllCoins([...mixed, ...plain], [key(0), key(11), key(1)])).toEqual({ none: true, next: [] });
    expect(selectAllCoins([plain[0]], [key(0), key(1)])).toEqual({ none: true, next: [key(1)] });
    expect(selectAllCoins(mixed, [key(10)])).toEqual({ none: true, next: [] });
  });

  it("does nothing where only mixed or locked coins are listed and none is ticked", () => {
    expect(selectAllCoins(mixed, [])).toEqual({ none: false, next: null });
    expect(selectAllCoins([coin(2, { userLocked: true, spendable: false })], [key(0)])).toEqual({ none: false, next: null });
    expect(selectAllCoins([], [])).toEqual({ none: false, next: null });
  });
});

describe("a payment to several recipients (QT-052)", () => {
  const BOB = "yBobBobBobBobBobBobBobBobBobBobBob";
  const CAROL = "yCarolCarolCarolCarolCarolCarolCa";
  const bob = recipientOf({ address: BOB, amount: 20_000_000, subtractFee: false, label: "Bob", message: "" });
  const carol = recipientOf({ address: CAROL, amount: 5_000_000, subtractFee: true, label: "", message: "" });
  // Alice 50 000 000, Bob 20 000 000, Carol 5 000 000 less the 300 fee.
  const est = { fee: 300, sizeBytes: 300, inputCount: 1, change: 10, totalSent: 74_999_700, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: false };
  const many = confirmedOf(recipient, est, { kind: "auto" }, [bob, carol]);
  const outputs = [
    { address: PAYEE, amount: 50_000_000, isChange: false, label: null, isMine: false },
    { address: BOB, amount: 20_000_000, isChange: false, label: "Bob", isMine: false },
    { address: CAROL, amount: 4_999_700, isChange: false, label: null, isMine: false },
    { address: "yChange", amount: 10, isChange: true, label: null, isMine: true },
  ];
  const prepared = (over: Partial<PreparedTxSummary> = {}) =>
    summary({ fee: 300, outputs, totalSent: 74_999_700, totalDebit: 75_000_000, externalSent: 74_999_700, ...over });

  it("is on for every network", () => {
    expect(multiRecipientPay({ kind: "mainnet" })).toBe(true);
    expect(multiRecipientPay({ kind: "testnet" })).toBe(true);
    expect(multiRecipientPay({ kind: "regtest" })).toBe(true);
  });

  it("shows what each receives: the one subtracting gets the rest of the total; two subtracting can't be shown", () => {
    expect(receivedAmounts([recipient, bob, carol], est.totalSent)).toEqual([50_000_000, 20_000_000, 4_999_700]);
    expect(receivedAmounts([recipient, bob], 70_000_000)).toEqual([50_000_000, 20_000_000]);
    expect(receivedAmounts([recipient, carol, { ...bob, subtractFeeFromAmount: true }], est.totalSent)).toBeNull();
    expect(many.total).toBe(75_000_000);
  });

  it("holds when each recipient is paid exactly its amount, in any output order", () => {
    expect(keepsPromise(many, prepared())).toBe(true);
    expect(keepsPromise(many, prepared({ outputs: [outputs[2], outputs[3], outputs[0], outputs[1]] }))).toBe(true);
  });

  it("fails on a recipient missing, paid twice, an amount moved between recipients, or an output the sheet didn't show", () => {
    expect(keepsPromise(many, prepared({ outputs: [outputs[0], outputs[1], outputs[3]] }))).toBe(false);
    // The same total, but Bob gets Alice's share and Alice Bob's.
    const swapped = [{ ...outputs[0], amount: 20_000_000 }, { ...outputs[1], amount: 50_000_000 }, outputs[2], outputs[3]];
    expect(keepsPromise(many, prepared({ outputs: swapped }))).toBe(false);
    // Carol's share paid to a stranger instead.
    expect(keepsPromise(many, prepared({ outputs: [outputs[0], outputs[1], { ...outputs[2], address: "yStranger" }, outputs[3]] }))).toBe(false);
    expect(keepsPromise(many, prepared({ outputs: [...outputs, { address: "yExtra", amount: 1, isChange: false, label: null, isMine: false }] }))).toBe(false);
    expect(keepsPromise(many, prepared({ fee: 301 }))).toBe(false);
    expect(keepsPromise(many, prepared({ totalDebit: 75_000_001 }))).toBe(false);
  });

  it("fails closed when two recipients subtract the fee", () => {
    const two = confirmedOf(recipient, est, { kind: "auto" }, [{ ...bob, subtractFeeFromAmount: true }, carol]);
    expect(keepsPromise(two, prepared())).toBe(false);
  });

  it("holds when the same address is paid twice with matching outputs", () => {
    const dup = confirmedOf(recipient, est, { kind: "auto" }, [{ ...bob, address: PAYEE }, carol]);
    expect(keepsPromise(dup, prepared({ outputs: [outputs[0], { ...outputs[1], address: PAYEE }, outputs[2], outputs[3]] }))).toBe(true);
  });

  it("checks Create Unsigned's PSBT the same way", () => {
    const psbt = (out: PsbtAnalysis["outputs"]): PsbtAnalysis => ({
      outputs: out,
      fee: 300,
      total: 75_000_000,
      unsignedInputs: 1,
      status: "needsSignatures",
      signability: "canSign",
      externalSent: 74_999_700,
      finalizedTxid: null,
      unsignedTxid: "cd".repeat(32),
    });
    const ok = outputs.map(({ address, amount, isMine }) => ({ address, amount, isMine }));
    expect(unsignedKeepsPromise(many, psbt(ok))).toBe(true);
    expect(unsignedKeepsPromise(many, psbt([ok[0], { ...ok[1], amount: 50_000_000 }, { ...ok[2], amount: 19_999_700 }, ok[3]]))).toBe(false);
    expect(unsignedKeepsPromise(many, psbt(ok.slice(0, 3)))).toBe(false);
  });

  it("refuses a PSBT whose payments add up to more than the sheet showed as sent (one and several recipients)", () => {
    const psbt = (out: PsbtAnalysis["outputs"], fee = 226): PsbtAnalysis => ({
      outputs: out,
      fee,
      total: 0,
      unsignedInputs: 1,
      status: "needsSignatures",
      signability: "canSign",
      externalSent: 0,
      finalizedTxid: null,
      unsignedTxid: "cd".repeat(32),
    });
    // An estimate that says 0.9 is sent for a 1 DASH entry: a PSBT paying 1 DASH is not what the sheet showed.
    const one = confirmedOf({ ...recipient, amount: 100_000_000 }, { ...estimate, totalSent: 90_000_000 }, { kind: "auto" });
    expect(unsignedKeepsPromise(one, psbt([{ address: PAYEE, amount: 100_000_000, isMine: false }, { address: "yOwnChange", amount: 10, isMine: true }]))).toBe(false);
    const noSubtract = confirmedOf(recipient, { ...est, totalSent: 69_000_000 }, { kind: "auto" }, [bob]);
    const paid = [
      { address: PAYEE, amount: 50_000_000, isMine: false },
      { address: BOB, amount: 20_000_000, isMine: false },
      { address: "yOwnChange", amount: 10, isMine: true },
    ];
    expect(unsignedKeepsPromise(noSubtract, psbt(paid, 300))).toBe(false);
  });
});

describe("a payment refused after its Dash moved", () => {
  it("is said on the review too, when an earlier move stops the next one", () => {
    expect(estimateRefusal(new PayFundingRefused("The move got no answer. The Dash may be on its way."), false, null).general).toBe("The move got no answer. The Dash may be on its way.");
  });

  it("says where the Dash is, unless another payment took it or may have", () => {
    const moved = "Nothing was paid. Review again.";
    expect(movedNote(err("uri.payment_request_expired"), moved)).toBe(` ${moved}`);
    expect(movedNote(null, moved)).toBe(` ${moved}`);
    for (const code of ["uri.payment_request_paid", "send.held_until_restart", "send.prepared_tx_spent"] as const) expect(movedNote(err(code), moved)).toBe("");
    const taken = { ...err("invalid_argument"), message: "invalid argument: This swap was already sent. Its deposit address must not be paid again." };
    expect(movedNote(taken, moved)).toBe("");
    // A gift card's order that may have been paid is to be checked first, never paid again.
    expect(movedNote(err("invalid_argument"), moved, orderNotSent())).toBe("");
    // Whatever the order's own refusal says: it can come after the order was paid.
    for (const message of [
      "This CTX order is no longer awaiting payment. Refresh its status.",
      "The gift card quote expired. Get a new quote before paying.",
      "The payment differs from the gift card invoice.",
      "CTX declined the request.",
      "Could not reach Bitrefill. Check your connection and try again.",
      "Something no one wrote words for.",
    ]) {
      const refused = { ...err("invalid_argument"), message };
      const { text } = orderNotSentOutcome(refused, "main");
      expect(`${text}${movedNote(refused, moved, text)}`, message).toBe(orderNotSent());
    }
    // An order paid by its payment request is refused in the request's codes too; an ordinary request keeps its words.
    for (const code of ["uri.payment_request_expired", "uri.payment_request_changed"] as const) {
      const { text, error } = orderNotSentOutcome(err(code), "main");
      expect([`${text}${movedNote(err(code), moved, text)}`, error]).toEqual([orderNotSent(), code]);
      expect(notSentOutcome(err(code)).text).not.toBe(orderNotSent());
    }
    // What the wallet itself has against the payment is said too, and still nothing of what was paid.
    for (const [message, own] of [
      ["CTX asks for far more DASH than this card is worth. Get a new price.", "This price is far more than the card is worth. Get a new price."],
      ["invalid argument: This payment has to arrive within minutes. Choose coins that are not waiting for an incoming payment to confirm.", "This payment has to arrive within minutes. Choose coins that aren't waiting for an incoming payment to confirm."],
    ]) {
      const refused = { ...err("invalid_argument"), message };
      const { text: said } = orderNotSentOutcome(refused, "main");
      expect(`${said}${movedNote(refused, moved, said)}`).toBe(`${own} ${orderNotSent()}`);
    }
    expect(orderNotSentOutcome(err("uri.payment_request_paid"), "main").text).toBe(notSentOutcome(err("uri.payment_request_paid")).text);
    const started = { ...err("invalid_argument"), message: "A payment was already started for this gift card order." };
    const { text } = orderNotSentOutcome(started, "main");
    expect(text).toMatch(/^A payment for this order was already started\./);
    expect(movedNote(started, moved, text)).toBe("");
    // No Dash moved for it.
    expect(movedNote(err("uri.payment_request_expired"), "")).toBe("");
  });
});
