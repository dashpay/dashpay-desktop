// Pay ▸ To an address, the logic without React (U-03): which credential the confirm sheet
// asks for, what the engine's send refusals say and where, what the confirm sheet promised and
// whether the signed transaction keeps that promise, and how a broadcast ended. A payment to a
// DashPay contact (DP3-06) shares all of it; its own parts are in contact.ts.

import { hasCode, isAppError, pinAttemptsLeft, retryAfterSecs } from "../../api/backend";
import { alreadyPaid, errorMessage, ownRefusal, Said, saysWhy } from "../../api/errorText";
import { CREDITS_PER_DUFF } from "../../api/pending";
import { RESCAN_TEXT } from "../../app/rescan";
import { isRescanFirst, RESCAN_HOLD_TEXT } from "../../app/rescanHold";
import type { AddressClass, AppError, ChangePolicy, ContactRecipient, CoinJoinStatus, CoinSource, EligibilityName, FeeMode, LockStatus, PlatformPaymentTarget, PreparedTxSummary, PsbtAnalysis, Recipient, TxEstimate, OutPoint, Utxo } from "../../api/generated/types";
import { ui } from "../../app/ui";
import { device } from "../../app/device";
import { COIN_FEE_DUFFS } from "../../dashpay/status";
import { PHONE_MASK } from "../../format/display";
import { exactWithUnit, masked, type Chain, type Unit } from "../../format/amount";
import { pendingShortfall } from "../../format/spendable";
import { messageTable, t } from "../../i18n";
import { wrongPinText } from "../../app/pin";
import { en } from "../../i18n/en";
import { requestErrorText } from "./paymentRequest";
import { failureText as vaultFailureText } from "../../onboarding/model";

/** The coins a payment may use (coin control, U-03 D7). */
export type CoinChoice = "any" | "mixed" | "selected";

/** The Advanced panel's choices; the defaults are the engine's draft defaults. */
export interface Advanced {
  coins: CoinChoice;
  /** `txid:vout` of the selected coins. */
  selected: string[];
  fee: { kind: "recommended"; targetBlocks: number } | { kind: "custom"; duffsPerKb: number | null };
  /** `null`: automatic change. */
  changeAddress: string | null;
}

/** A mixed payment of this many coins or more warns about privacy (U-06b D3, dash-qt sendcoinsdialog.cpp). */
export const MIXED_INPUT_WARNING = 10;

/** A mixed payment whose left-over reaches this many duffs (0.01 DASH) warns, unless the 10% fee warning shows. */
export const MIXED_LEFT_OVER_WARNING = 1_000_000;

export interface MixedSendNotes {
  inputCount: number;
  manyCoins: boolean;
  /** What the fee holds beyond the rate (the estimate's `leftOver`); `null` when nothing is left over. */
  leftOver: number | null;
  /** The left-over reaches `MIXED_LEFT_OVER_WARNING` and the fee warning is not showing: the
   * warning takes the left-over note's place. */
  largeLeftOver: boolean;
}

/** What the confirm sheet says about a payment from fully mixed coins (U-06b); `null` for any other source. */
export function mixedSendNotes(coins: CoinChoice, estimate: Pick<TxEstimate, "inputCount" | "leftOver">, feeWarned: boolean): MixedSendNotes | null {
  if (coins !== "mixed") return null;
  return {
    inputCount: estimate.inputCount,
    manyCoins: estimate.inputCount >= MIXED_INPUT_WARNING,
    leftOver: estimate.leftOver > 0 ? estimate.leftOver : null,
    largeLeftOver: estimate.leftOver >= MIXED_LEFT_OVER_WARNING && !feeWarned,
  };
}

/** dash-qt's default confirmation target (6 blocks), the engine draft's too. */
export const DEFAULT_TARGET_BLOCKS = 6;

export const DEFAULT_ADVANCED: Advanced = {
  coins: "any",
  selected: [],
  fee: { kind: "recommended", targetBlocks: DEFAULT_TARGET_BLOCKS },
  changeAddress: null,
};

export const outpointKey = (o: OutPoint) => `${o.txid}:${o.vout}`;

export function outpointOf(key: string): OutPoint {
  const i = key.lastIndexOf(":");
  return { txid: key.slice(0, i), vout: Number(key.slice(i + 1)) };
}

/** Why a coin cannot be chosen, or `null` when it can (Pay's coin control and Tools ▸ Coin
 * Selection, U-05 D19). */
export function notSelectable(u: Utxo): string | null {
  if (u.pendingUnproven) return t("components.coins.pendingUnproven.short");
  if (u.spendable) return null;
  if (u.excluded === "pendingUnproven") return t("coins.pendingUnproven");
  if (u.reserved) return t("pay.notSelectable.reserved");
  if (u.userLocked) return t("pay.notSelectable.locked");
  if (u.isCoinbase) return t("pay.notSelectable.immature");
  return t("pay.notSelectable.notSpendable");
}

/** Why a payment from chosen coins can't take a coin: Send's list doesn't offer what the payment refuses. */
export const notPayable = (u: Utxo): string | null => (u.coinjoinAccount ? t("components.coins.coinjoin") : notSelectable(u));

/** As [`notPayable`], for a payment to a Shielded address: its lock takes no mixed coin, whatever account it is on,
 * none that is neither confirmed nor locked (dw-engine `asset_lock_selectable`), and none worth no more than it costs there. */
export const notShieldable = (u: Utxo): string | null => {
  const why = notPayable(u);
  if (why !== null || u.assetLockSpendable) return why;
  if (u.coinjoinDenominated) return t("components.coins.coinjoin");
  return t(u.amount <= COIN_FEE_DUFFS && (u.confirmations > 0 || u.instantLocked) ? "pay.amountLine.tooSmallForFee" : "components.coins.notLocked.short");
};

/** A coin Select all and an address's row take: one not locked yet (someone else's payment still
 * confirming) is ticked on its own, as Dash Core's coin control never lists it. */
export function bulkSelectable(u: Utxo): boolean {
  return notSelectable(u) === null && !u.receivedUnconfirmed;
}

/** Choose coins' Select all over the `visible` coins: it leaves mixed ones out, however far mixed, as
 * spending them beside others links them; each can still be ticked on its own. `none`: nothing is left
 * for it to take, so the button clears every visible coin instead. `next`: the selection after a press,
 * `null` when a press would change nothing. `why`: what the payment can't take; one ticked before goes. */
export function selectAllCoins(visible: readonly Utxo[], selected: readonly string[], why = notPayable): { none: boolean; next: string[] | null } {
  const chosen = new Set(selected);
  const shown = new Set(visible.map((u) => outpointKey(u.outpoint)));
  const taken = visible.filter((u) => why(u) === null && bulkSelectable(u) && !u.coinjoinDenominated).map((u) => outpointKey(u.outpoint));
  const none = taken.every((key) => chosen.has(key)) && selected.some((key) => shown.has(key));
  if (none) return { none, next: selected.filter((key) => !shown.has(key)) };
  const refused = new Set(visible.filter((u) => why(u) !== null).map((u) => outpointKey(u.outpoint)));
  return { none, next: taken.length === 0 ? null : [...new Set([...selected.filter((key) => !refused.has(key)), ...taken])] };
}

export function coinSource(a: Advanced): CoinSource {
  switch (a.coins) {
    case "any":
      return { kind: "any" };
    case "mixed":
      return { kind: "fullyMixedOnly" };
    case "selected":
      return { kind: "outpoints", outpoints: a.selected.map(outpointOf) };
  }
}

/** The draft's fee mode; `null` while a custom rate is not a number yet. */
export function feeMode(a: Advanced): FeeMode | null {
  if (a.fee.kind === "recommended") return { kind: "recommended", targetBlocks: a.fee.targetBlocks };
  return a.fee.duffsPerKb === null ? null : { kind: "perKb", duffsPerKb: a.fee.duffsPerKb };
}

/** The draft's change: automatic, or the custom address (trimmed); `null` holds the payment
 * while the custom address is empty. */
export function changePolicy(a: Advanced): ChangePolicy | null {
  if (a.changeAddress === null) return { kind: "auto" };
  const address = a.changeAddress.trim();
  return address === "" ? null : { kind: "address", address };
}

/** What the form holds once its fields parse. */
export interface PayInput {
  address: string;
  /** Duffs. */
  amount: number;
  subtractFee: boolean;
  label: string;
  message: string;
}

/** What a payment pays: an address, or a DashPay contact whose address the engine reserves at
 * prepare (DP3-06 D8). */
export type PayRecipient = Recipient | ContactRecipient;

export const isContact = (r: PayRecipient): r is ContactRecipient => "contact" in r;

/** Pay ▸ To an address takes more than one recipient (dash-qt's Add Recipient, QT-052). */
export const multiRecipientPay = (_network: { kind: string }) => true;

/** Every recipient of a payment: the form's first, then the added ones (address recipients only). */
export const recipientsOf = (first: PayRecipient, more: readonly Recipient[]): PayRecipient[] => [first, ...more];

/** At most one recipient pays the fee from its amount: then what each receives is exact, the
 * subtracting one getting the rest of the estimate's total, and the sheet can show it. */
export const subtractingCount = (rs: readonly PayRecipient[]) => rs.filter(subtractsFee).length;

/** What each recipient receives, in order, from the estimate's total; `null` when more than one
 * subtracts the fee (the engine splits it, and the sheet could not show each share). */
export function receivedAmounts(rs: readonly PayRecipient[], totalSent: number): number[] | null {
  const subtracting = rs.findIndex(subtractsFee);
  if (subtractingCount(rs) > 1) return null;
  if (subtracting < 0) return rs.map((r) => r.amount);
  const others = rs.reduce((n, r, i) => (i === subtracting ? n : n + r.amount), 0);
  return rs.map((r, i) => (i === subtracting ? totalSent - others : r.amount));
}

export const subtractsFee = (r: PayRecipient) => (isContact(r) ? r.subtractFee : r.subtractFeeFromAmount);

export const withSubtractFee = (r: PayRecipient): PayRecipient => (isContact(r) ? { ...r, subtractFee: true } : { ...r, subtractFeeFromAmount: true });

/** Why a fully mixed payment without Subtract fee is refused as an absurd fee (MX-FEE): a CoinJoin
 * spend makes no change (Dash Core v24 `ONLY_FULLY_MIXED`), so what the coins hold beyond the
 * amount is fee; `null` for any other refusal or payment. */
export function mixedFeeText(e: unknown, spec: { recipient: PayRecipient; source: CoinSource }, chain: Chain, unit: Unit = "DASH"): string | null {
  if (spec.source.kind !== "fullyMixedOnly" || subtractsFee(spec.recipient) || !hasCode(e, "send.absurd_fee")) return null;
  return e.data?.kind === "fee" ? t("pay.mixedFee", { fee: exactWithUnit(unit, e.data.fee, chain) }) : t("pay.mixedFeeUnknown");
}

export function recipientOf(input: PayInput): Recipient {
  return {
    address: input.address,
    amount: input.amount,
    subtractFeeFromAmount: input.subtractFee,
    label: input.label.trim() || null,
    message: input.message.trim() || null,
  };
}

// ---------------------------------------------------------------- field checks

/** Why an address cannot be paid on this network (`classifyAddress`), or `null` when it can. */
export function addressProblem(c: AddressClass): string | null {
  switch (c.kind) {
    case "core":
    case "platform":
      // A Platform address is paid from the Platform balance (PayFromPlatform).
      return null;
    case "shielded":
      return t("pay.address.shielded");
    case "invalid":
      return c.problem.kind === "invalidBase58Prefix" ? t("pay.address.otherNetwork") : t("pay.error.invalidAddress");
  }
}

// ---------------------------------------------------------------- the engine's refusals

export type Field = "address" | "amount" | null;

/** What a wallet that mixes has beyond what a normal payment spends. */
export interface MixHints {
  /** Fully mixed coins, spendable with Fully mixed funds only. */
  mixed: boolean;
  /** CoinJoin-account coins mixing here can still finish. */
  mixing: boolean;
  /** Denominations this wallet will not mix further, including coins restored from Dash Core. */
  stalled: boolean;
}

/** The "Available" hint's label for the coin source it counts. */
export const availableLabel = (coins: CoinChoice) => t(`pay.available.${coins}`);

/** A refusal of the amount as a phone's amount row says it: one line, true by itself, with its figure;
 * `hint`, what else there is to say, under Options. The full sentence stays the refusal's text. */
export interface AmountLine {
  line: string;
  hint?: string;
}

/** The amount is over what a normal payment spends, on a wallet with mixed or mixing coins. */
function overNormalFunds(spendable: string, mix: MixHints): string {
  return [t("pay.overNormal.exceeds", { spendable }), ...overNormalHints(mix)].join(" ");
}

/** Where else the money is, for `overNormalFunds`: a sentence for each kind of coin a normal payment leaves. */
function overNormalHints({ mixed, mixing, stalled }: MixHints): string[] {
  const parts: string[] = [];
  if (mixed) parts.push(t("pay.overNormal.mixed"));
  if (mixing) {
    parts.push(
      mixed
        ? t("pay.overNormal.mixingWithMixed")
        : t("pay.overNormal.mixing"),
    );
  }
  if (stalled) {
    parts.push(
      mixed
        ? t("pay.overNormal.stalledWithMixed")
        : mixing
          ? t("pay.overNormal.stalledWithMixing")
          : t("pay.overNormal.stalled"),
    );
  }
  return parts;
}

/** A normal payment's balance refusal that funds still confirming would cover: says so, unless the
 * refusal points denominations this wallet cannot mix to Selected coins, which waiting won't spend. */
export function pendingRefusal(error: unknown, requested: number, pending: number, mix: MixHints | undefined, format: (duffs: number) => string): string | null {
  if (pending <= 0 || !isAppError(error)) return null;
  if (error.code === "send.amount_exceeds_balance" && error.data?.kind === "duffs") {
    return mix?.stalled ? null : pendingShortfall(requested, error.data.available, pending, format);
  }
  if (error.code === "send.amount_with_fee_exceeds_balance" && error.data?.kind === "fee" && error.data.available !== null) {
    return pendingShortfall(requested + error.data.fee, error.data.available, pending, format);
  }
  return null;
}

/** `pendingRefusal`'s line: the amount still pending, the same figure, and when to try again under Options. */
export function pendingRefusalLine(error: unknown, requested: number, pending: number, mix: MixHints | undefined, format: (duffs: number) => string): AmountLine | null {
  return pendingRefusal(error, requested, pending, mix, format) === null ? null : pendingLine(pending, format);
}

export const pendingLine = (pending: number, format: (duffs: number) => string): AmountLine => ({
  line: t("common.pendingAmount", { amount: format(pending) }),
  hint: t("pay.amountLine.tryAgainSoon"),
});

/** dash-qt's send-dialog text for a refusal (`SendCoinsDialog::processSendCoinsReturn`), and the
 * field it belongs to; `null` when the error is not a send refusal. */
/** A contact payment's `contact.ineligible` (DP3-06 D13; private request in issue 1298). */
function ineligibleText(reason: EligibilityName | null): string {
  if (reason === "pendingIncoming") return t("pay.error.pendingIncoming");
  if (reason === "privateRequest") return t("pay.error.privateRequest");
  return t("pay.error.ineligible");
}

export function sendErrorText(e: unknown, chain: Chain, unit: Unit = "DASH", mix?: MixHints): { text: string; field: Field; line?: AmountLine } | null {
  if (!isAppError(e)) return null;
  if (isRescanFirst(e)) return { text: RESCAN_HOLD_TEXT.text, field: null };
  const amount = (duffs: number) => exactWithUnit(unit, duffs, chain);
  const availableAmount = (duffs: number) => ui.get().discreet ? (device.info.mobile ? PHONE_MASK : masked(undefined, unit)) : amount(duffs);
  switch (e.code) {
    case "send.no_recipients":
      return { text: t("pay.error.noRecipients"), field: null };
    case "send.invalid_address":
    case "invalid_address":
      return { text: t("pay.error.invalidAddress"), field: "address" };
    case "send.platform_address":
      return { text: t("pay.error.platformAddress"), field: "address" };
    case "send.duplicate_address":
      return { text: t("pay.error.duplicateAddress"), field: "address" };
    case "send.invalid_amount":
      // The engine also refuses an amount past the money supply, or recipients adding up past it: not "more than 0".
      return { text: t("pay.error.invalidAmount"), field: "amount", line: { line: t("pay.amountLine.notValid") } };
    case "send.dust_amount":
      return { text: t("pay.error.dustAmount"), field: "amount", line: { line: t("pay.amountLine.tooSmall") } };
    case "send.amount_too_small_after_fee":
      return { text: t("pay.error.tooSmallAfterFee"), field: "amount", line: { line: t("pay.amountLine.tooSmallForFee") } };
    case "send.amount_exceeds_balance": {
      if (e.data?.kind === "duffs" && mix && (mix.mixed || mix.mixing || mix.stalled)) {
        const spendable = availableAmount(e.data.available);
        return { text: overNormalFunds(spendable, mix), field: "amount", line: { line: t("pay.amountLine.atMost", { spendable }), hint: overNormalHints(mix).join(" ") } };
      }
      return { text: t("pay.error.exceedsBalance"), field: "amount", line: { line: t("pay.amountLine.moreThanCanSend") } };
    }
    case "send.amount_with_fee_exceeds_balance": {
      const fee = e.data?.kind === "fee" ? e.data.fee : null;
      return {
        text: fee === null ? t("pay.error.withFeeExceedsBalance") : t("pay.error.withFeeExceedsBalanceFee", { fee: amount(fee) }),
        field: "amount",
        line: { line: fee === null ? t("pay.amountLine.notEnoughForFee") : t("pay.amountLine.notEnoughForFeeAmount", { fee: amount(fee) }) },
      };
    }
    case "send.insufficient_mixed_funds": {
      const available = e.data?.kind === "duffs" ? e.data.available : null;
      return available === null
        ? { text: t("pay.error.insufficientMixed"), field: "amount", line: { line: t("pay.error.insufficientMixed") } }
        : { text: t("pay.error.insufficientMixedAvailable", { available: availableAmount(available) }), field: "amount", line: { line: t("pay.amountLine.onlyMixed", { available: availableAmount(available) }) } };
    }
    case "send.outpoint_unavailable":
      return { text: t("pay.error.outpointUnavailable"), field: null };
    case "send.absurd_fee": {
      const fee = e.data?.kind === "fee" ? e.data.fee : null;
      return { text: fee === null ? t("pay.error.absurdFee") : t("pay.error.absurdFeeAmount", { fee: amount(fee) }), field: null };
    }
    case "send.tx_too_large":
      return { text: t("pay.error.txTooLarge"), field: null };
    case "send.too_long_mempool_chain":
      return { text: t("pay.error.tooLongChain"), field: null };
    case "send.invalid_change_address":
      return { text: t("pay.error.invalidChangeAddress"), field: null };
    case "send.watch_only":
      return { text: t("pay.error.watchOnly"), field: null };
    case "send.vault_locked":
    case "vault.locked":
      return { text: t("pay.error.vaultLocked"), field: null };
    case "send.grant_invalid":
    case "vault.grant_invalid":
      return { text: t("pay.error.grantInvalid"), field: null };
    case "send.grant_exceeded":
      return { text: t("pay.error.changed"), field: null };
    case "send.prepared_tx_spent":
      return { text: t("pay.error.preparedSpent"), field: null };
    case "send.no_peers":
      return { text: t("pay.error.noPeers"), field: null };
    case "rescan_in_progress":
      return { text: RESCAN_TEXT.running, field: null };
    case "rescan_interrupted":
      return { text: RESCAN_TEXT.interrupted, field: null };
    case "send.broadcast_rejected":
      return {
        text: e.data?.kind === "reason" ? t("pay.error.rejectedReason", { reason: e.data.reason }) : t("pay.error.rejected"),
        field: null,
      };
    case "send.broadcast_unknown":
      return { text: t("pay.error.broadcastUnknown"), field: null };
    case "send.cancelled":
      return { text: t("pay.error.cancelled"), field: null };
    case "send.held_until_restart":
      return { text: t("pay.error.heldUntilRestart"), field: null };
    case "send.record_unreadable":
      return { text: t("pay.error.recordUnreadable"), field: null };
    // A payment to a contact (DP3-06 D13).
    case "contact.payment_locked":
      return { text: t("pay.error.contactLocked"), field: null };
    case "contact.channel_broken":
      return { text: t("contacts.pane.broken"), field: null };
    case "contact.ineligible":
      return { text: ineligibleText(e.data?.kind === "ineligible" ? e.data.reason : null), field: null };
    case "contact.self":
      return { text: t("pay.error.self"), field: null };
    case "identity.not_found":
      return { text: t("pay.error.noIdentity"), field: null };
    case "platform.unavailable":
    case "platform.timeout":
      return { text: t("pay.error.platformUnreachable"), field: null };
    case "platform.lease_revoked":
      return { text: t("pay.error.leaseRevoked"), field: null };
    case "platform.lease_expired":
    case "platform.grant_invalid":
      return { text: t("pay.error.grantInvalid"), field: null };
    case "platform.needs_grant":
    case "platform.signer_unavailable":
      return { text: t("pay.error.unlockAndRetry"), field: null };
    case "platform.grant_exceeded":
      return { text: t("pay.error.changed"), field: null };
    case "storage":
      return { text: t("pay.error.storage"), field: null };
    default:
      return null;
  }
}

/** A contact payment's refusals over the contact's data (H-09): `prepare` waits for it to verify,
 * then refuses with `platform.context_unavailable`, or `platform.trust_mismatch` when it does not
 * match. `null` for any other refusal; other Platform calls keep their own words for these.
 * `syncing`: the wallet has not caught up, the likely cause; once it has, the engine's other causes
 * (the contact's request no longer pays, the wait timed out) are said without naming one. */
export function contactDataText(e: unknown, syncing = true): string | null {
  if (hasCode(e, "platform.context_unavailable")) return t(syncing ? "pay.error.contactUnchecked" : "pay.error.contactUnpayable");
  if (hasCode(e, "platform.trust_mismatch")) return t("pay.error.contactMismatch");
  return null;
}

/** A notice the Pay form shows in place of an error, with Try again. */
export type PayNotice = { kind: "updating"; text: string };

/** A contact payment refused with `platform.context_unavailable`: after a launch, until the first
 * DashPay pass re-checks the contact (H-09). Not an error: a notice whose Try again runs the check
 * again. `accepted`: what an accept that went through says first. `null` for any other refusal,
 * and for a payment to an address, which keep their own words. */
export function contactsUpdatingNotice(e: unknown, contact: boolean, accepted: string | null = null, syncing = true): PayNotice | null {
  if (!contact || !hasCode(e, "platform.context_unavailable")) return null;
  const text = t(syncing ? "pay.notice.contactsUpdating" : "pay.notice.contactUnpayable");
  return { kind: "updating", text: accepted ? `${accepted} ${text}` : text };
}

/** A refused estimate: the reason under the form, or the notice that replaces it. `refusal`: the
 * send refusal's own text, if it has one. */
export function estimateRefusal(e: unknown, contact: boolean, refusal: string | null, syncing = true): { general: string | null; notice: PayNotice | null } {
  const notice = contactsUpdatingNotice(e, contact, null, syncing);
  if (notice) return { general: null, notice };
  return { general: refusal ?? (contact ? contactDataText(e, syncing) : requestErrorText(e)) ?? errorMessage(e), notice: null };
}

// ---------------------------------------------------------------- the payment policy (E0-13 D11)

/** What the signing window would cover for this payment. `null` when it has not been read. */
export interface SigningCover {
  open: boolean;
  /** What the window can still authorize, in duffs. */
  limitDuffs: number;
  /** What this payment counts against that limit, in duffs. */
  amount: number | bigint;
}

/** What "Accept and pay" counts against the window: the payment and the accept's quoted Platform
 * value, its credits rounded up to whole duffs as dw-vault's `quick_unlock_value` does. Exact
 * past 2^53. */
export function acceptAndPayValue(total: number, quote: { maxDuffs: number; maxCredits: string }): bigint {
  const credits = BigInt(quote.maxCredits);
  return BigInt(total) + BigInt(quote.maxDuffs) + (credits + CREDITS_PER_DUFF - 1n) / CREDITS_PER_DUFF;
}

/** The credential the confirm sheet asks for. An encrypted vault asks when "Ask for my passphrase
 * for every payment" is on or not yet known, and when the post-unlock window does not cover this
 * amount. The engine enforces the same rule. */
export function credentialPrompt(
  lock: LockStatus | undefined,
  paymentAuth: boolean | undefined,
  cover?: SigningCover | null,
): "passphrase" | "none" {
  if (lock === undefined) return "passphrase";
  if (!lock.encrypted) return "none";
  if (paymentAuth !== false) return "passphrase";
  if (!cover || !cover.open || BigInt(cover.amount) > BigInt(cover.limitDuffs)) return "passphrase";
  return "none";
}

/** What the confirm sheet offers (P15, U-05 D18). Advanced's unsigned path, or a wallet that
 * cannot sign, makes a PSBT and nothing else; Send waits until the wallet is known to sign. */
export function confirmActions(unsignedAsked: boolean, watchOnly: boolean | undefined): { send: boolean; credential: boolean; unsignedFirst: boolean } {
  const send = !unsignedAsked && watchOnly === false;
  return { send, credential: send, unsignedFirst: unsignedAsked || watchOnly === true };
}

/** A contact's confirm sheet (#82) has no unsigned path: it sends once the wallet is known to sign,
 * and otherwise offers nothing. */
export function contactConfirmActions(watchOnly: boolean | undefined): ReturnType<typeof confirmActions> {
  const send = watchOnly === false;
  return { send, credential: send, unsignedFirst: false };
}

export const PAY_INCOMPLETE = en.pay.incomplete;
export const PAY_INCOMPLETE_CONTACT = en.pay.incompleteContact;
export const PAY_CHECKING = en.pay.checking;

/** What an incomplete form asks for: an address and an amount, only the amount (`contact`), or only whom to pay (`recipient`). */
export type PayForm = "address" | "contact" | "recipient";

/** What an incomplete form still needs. */
export const incompleteText = (form: PayForm) => t(form === "contact" ? "pay.incompleteContact" : form === "recipient" ? "pay.incompleteRecipient" : "pay.incomplete");

/** Why a payment cannot be reviewed yet (P15): the first field problem the form shows, then the
 * draft's own, then whether it is still incomplete or being checked; `null` once it can. */
export function reviewBlockedReason(ready: boolean, problems: (string | null | undefined)[], complete: boolean, form: PayForm = "address"): string | null {
  if (ready) return null;
  return problems.find((p): p is string => !!p) ?? (complete ? t("pay.checking") : incompleteText(form));
}

/** What an `authorize` refusal means for the confirm sheet. */
export type AuthRefusal =
  | { kind: "needsPassphrase" }
  /** `waitSecs`: the vault refuses every attempt for that long (0: none). */
  | { kind: "wrongPassphrase"; text: string; waitSecs: number }
  | { kind: "other" };

const DEVICE_FINAL: ReadonlySet<string> = new Set(["app.device_unlock_key_lost", "app.device_unlock_not_protected"]);

const KEY_LOST: ReadonlySet<string> = new Set(["app.device_unlock_key_lost", "app.pin_invalidated", "app.device_unlock_restart", "app.new_pin_unsaved"]);
/** The attempt found that the phone lost the wallet's key, or that its new PIN's vault write may not have
 * landed: the status is read again, as a new PIN may be due. */
export const foundKeyLost = (e: unknown): boolean => isAppError(e) && KEY_LOST.has(e.code);

/** A PIN wallet's refusals (docs/design/MOBILE-UNLOCK.md "App PIN (contract)") read as the pad's:
 * the tries left from the first wrong one, a wait as its seconds (the pad counts it down), and a
 * biometric that cannot answer leaves the pad. */
export function authRefusal(e: AppError): AuthRefusal {
  if (e.code === "app.pin_wrong") {
    const left = pinAttemptsLeft(e);
    return { kind: "wrongPassphrase", text: left === null ? "" : wrongPinText(t, left), waitSecs: 0 };
  }
  if (e.code === "app.pin_wait") return { kind: "wrongPassphrase", text: "", waitSecs: retryAfterSecs(e) };
  if (e.code === "app.pin_required" || e.code === "app.pin_biometric_changed" || e.code === "app.pin_biometric_unavailable") return { kind: "wrongPassphrase", text: "", waitSecs: 0 };
  if (e.code === "vault.credential_required" || e.code === "vault.quick_unlock_limit_exceeded") return { kind: "needsPassphrase" };
  // The phone's prompt was cancelled or failed (docs/design/MOBILE-UNLOCK.md): nothing was
  // authorized, and the same button asks again; no attempt is counted. A lost key, or a wallet the
  // phone does not protect, cannot be retried that way.
  if (e.code.startsWith("app.device_unlock_") && !DEVICE_FINAL.has(e.code))
    return { kind: "wrongPassphrase", text: vaultFailureText(e), waitSecs: 0 };
  if (e.code === "vault.wrong_passphrase" || e.code === "vault.throttled") {
    const wait = retryAfterSecs(e);
    const attempts = e.data?.kind === "wrongPassphrase" ? e.data.failedAttempts : null;
    const base = e.code === "vault.throttled" ? t("pay.auth.throttled") : t("pay.auth.wrongPassphrase");
    const count = attempts !== null && attempts > 1 ? ` ${t("pay.auth.failedAttempts", { count: attempts })}` : "";
    return { kind: "wrongPassphrase", text: `${base}${count}`, waitSecs: wait };
  }
  return { kind: "other" };
}

// ---------------------------------------------------------------- confirm and check

/** What the confirm sheet showed and the user agreed to. */
export interface Confirmed {
  recipient: PayRecipient;
  /** Recipients after the first (Add Recipient): address recipients, paid in the same transaction. */
  more: Recipient[];
  estimate: TxEstimate;
  /** The custom change address, if any. */
  changeAddress: string | null;
  /** What leaves the wallet at most: the recipients' amount plus the fee, and the change when it
   * goes to a custom address (U-03 D21: the engine counts it if the wallet does not own the
   * address, and the renderer cannot tell). The `payment` grant's cap. */
  total: number;
  /** True for Maya Protocol DEX sell swaps carrying a single zero-value OP_RETURN memo output. */
  hasSwapMemo?: boolean;
}

/** Dash a payment takes from another of the wallet's balances first: a gift card the Dash wallet can't pay
 * alone, paid with the Shielded balance. The review shows it as one payment, and one authorization covers
 * the move and the payment. */
export interface PayFunding {
  /** The move's caps: a `platformOp` grant, asked for with the payment's `payment` grant. `null`: the Dash
   * is already on its way to the Dash wallet, and the payment only waits for it. */
  grant: { maxDuffs: number; maxCredits: string } | null;
  /** What of the review's fee is the move's cost, in duffs: the other balance pays it, never the payment. */
  cost: number;
  /** Where the Dash is, and what to do, for a payment not sent after `run`. */
  moved: string;
  /** The payment stops after `run` without being signed: the Dash is free for the next one. */
  giveUp?(): void;
  /** Moves the Dash under `grantId` and waits for it in the Dash wallet: the estimate the payment is then
   * signed against, and what a move made here cost. Rejects with a `PayFundingRefused` once Dash moved or
   * was refused the move. `progressId`: the move's steps are told under it (payments/sendSteps.ts). */
  run(grantId: string | null, progressId?: number): Promise<{ estimate: TxEstimate; cost: number }>;
}

/** A payment another balance sends whole, with no transaction of the Dash wallet's to sign (a gift card's
 * Shielded invoice). `grant`: its `platformOp` caps and the payment they are for. `send` takes the payment the review
 * showed (`reviewed`) and sends that or nothing. It sends under that grant and rejects when nothing
 * left the wallet, which `said` puts in words, or with `platform.broadcast_unknown` when it may have. Its steps are told
 * under `progressId` (payments/sendSteps.ts). */
export interface DirectPayment {
  grant: { maxDuffs: number; maxCredits: string; to: PlatformPaymentTarget };
  send(grantId: string, reviewed: Recipient, progressId?: number): Promise<{ txid: string }>;
  said(e: unknown): string;
}

/** A funding that did not end with the Dash wallet able to pay: `text` says what happened, and where the Dash is.
 * `moved`: Dash moved for the payment, or may have. `behind`: the code of the engine's refusal behind it, for the
 * result's details; not `code`, which would make this an engine error (`isAppError`). */
export class PayFundingRefused extends Said {
  constructor(readonly text: string, readonly moved = false, readonly behind?: string) {
    super(text);
  }
}

/** What an earlier payment of the same order moved can't be read, so this one moves and pays nothing. The form asks
 * again by itself (`useEstimate`). */
export class PayFundingUnread extends PayFundingRefused {}

/** How long after the `failures`th read in a row that failed the form asks again: 2 s, doubling up to a minute. */
export const askAgainMs = (failures: number): number => Math.min(60_000, 2_000 * 2 ** Math.max(0, failures - 1));

/** What a refusal after a funding's `run` adds of where the Dash is (`PayFunding.moved`): nothing where another
 * payment already took it, or may have, since "nothing was paid" and "review again" would then be wrong; `said`, the
 * refusal's own words, may be that an order is to be checked first (`orderNotSent`). */
export const movedNote = (e: unknown, moved: string, said?: string): string =>
  moved === "" || said?.endsWith(orderNotSent()) || alreadyPaid(e) || (["uri.payment_request_paid", "send.held_until_restart", "send.prepared_tx_spent"] as const).some((c) => hasCode(e, c)) ? "" : ` ${moved}`;

/** How long a `payment` grant lasts (dw-vault `DEFAULT_GRANT_TTL_SECS`). */
export const GRANT_LIFE_MS = 120_000;

/** How long before its end a `payment` grant is taken as used up: a prepare started later may outlast it. */
export const GRANT_MARGIN_MS = 15_000;

/** What a funded payment's signature is held to (`keepsPromise`), once the Dash wallet can pay it:
 * `fresh`, the Dash wallet's own estimate of the payment `c` reviewed, with the review's word on what its
 * coins do. `null` where it is not the reviewed payment: another amount, a fee above the review's less
 * the move's `cost`, or coins the review did not say it spends (fully mixed, or of an incoming payment). */
export function fundedPromise(c: Confirmed, fresh: TxEstimate, cost: number): Confirmed | null {
  const shown = c.estimate;
  if (fresh.totalSent !== shown.totalSent || fresh.fee > shown.fee - cost) return null;
  if ((fresh.spendsFullyMixed && !shown.spendsFullyMixed) || (fresh.waitsForIncoming && !shown.waitsForIncoming)) return null;
  const estimate = { ...fresh, spendsFullyMixed: shown.spendsFullyMixed, waitsForIncoming: shown.waitsForIncoming };
  return { ...c, estimate, total: fresh.totalSent + fresh.fee + (c.changeAddress === null ? 0 : (fresh.change ?? 0)) };
}

/** The approval of a payment less its fee was refused: its payees would no longer get what the review said,
 * as the coins or the fee changed, or the approval ran out. Nothing was signed, and it is reviewed again. */
export const receivesChanged = (e: unknown, c: Confirmed): boolean => hasCode(e, "send.grant_invalid") && subtractingCount([c.recipient, ...c.more]) > 0;

export function confirmedOf(recipient: PayRecipient, estimate: TxEstimate, change: ChangePolicy, more: Recipient[] = []): Confirmed {
  const changeAddress = change.kind === "address" ? change.address : null;
  const total = estimate.totalSent + estimate.fee + (changeAddress === null ? 0 : (estimate.change ?? 0));
  return { recipient, more, estimate, changeAddress, total };
}

/** Takes, for each address recipient in order, the one output paying its address exactly what it
 * receives; the outputs left over, or `null` when one is missing. */
function takePayments<O extends { address: string | null; amount: number }>(outputs: readonly O[], rs: readonly Recipient[], received: readonly number[]): O[] | null {
  const rest = [...outputs];
  for (const [i, r] of rs.entries()) {
    const at = rest.findIndex((o) => o.address === r.address && o.amount === received[i]);
    if (at < 0) return null;
    rest.splice(at, 1);
  }
  return rest;
}

/** The signed transaction keeps the sheet's promise (U-03 D2, D23): every number the sheet showed
 * is the signed transaction's. Every output is the payment to the address the sheet showed or
 * change where it said (the wallet's own, or the custom address); the payment, the fee and the
 * change are exactly the confirmed ones; and the wallet's debit is exactly the confirmed total,
 * less what of it comes back to the wallet (a payment to its own address, a custom change address
 * it owns). Anything else, even within the grant's cap, is a different payment. A contact's
 * address is the one the engine reserved at prepare (DP3-06 D9): its payment is the one output
 * that is neither change nor the wallet's. */
/** The engine's stand-in for a contact's address in an estimate (`send/contact.rs` `placeholder`:
 * P2PKH of 20 zero bytes, mainnet and testnet), which a signed payment must never pay. */
const CONTACT_PLACEHOLDERS = ["XagqqFetxiDb9wbartKDrXgnqLah6SqX2S", "yLKSrCjLQFsfVgX8RjdctZ797d54atPjnV"];

export function keepsPromise(c: Confirmed, s: PreparedTxSummary): boolean {
  // The review said what its estimate's coins do; the signed plan may not do more (spend a fully
  // mixed coin, or wait for an incoming payment) than the review said.
  if ((s.waitsForIncoming && !c.estimate.waitsForIncoming) || (s.spendsFullyMixed && !c.estimate.spendsFullyMixed)) return false;
  if (c.more.length > 0) return keepsManyPromise(c, s);
  const { estimate, recipient: r } = c;
  const paysPayee = (o: PreparedTxSummary["outputs"][number]) =>
    isContact(r) ? !o.isMine && o.address !== null && !CONTACT_PLACEHOLDERS.includes(o.address) : o.address === r.address;
  const isSwapMemo = (o: PreparedTxSummary["outputs"][number]) =>
    c.hasSwapMemo === true && !o.isChange && !o.isMine && o.address === null && o.amount === 0;
  const memoCount = s.outputs.filter(isSwapMemo).length;
  const shown =
    s.outputs.every((o) => (o.isChange ? (c.changeAddress === null ? o.isMine : o.address === c.changeAddress) : isSwapMemo(o) || paysPayee(o))) &&
    (c.hasSwapMemo ? memoCount === 1 : memoCount === 0) &&
    (!isContact(r) || s.outputs.filter((o) => !o.isChange).length === 1);
  const sum = (outputs: PreparedTxSummary["outputs"]) => outputs.reduce((n, o) => n + o.amount, 0);
  const paid = sum(s.outputs.filter((o) => !o.isChange));
  const change = sum(s.outputs.filter((o) => o.isChange));
  // The total counts the payment and a custom change output; those the wallet owns stay in it.
  const back = sum(s.outputs.filter((o) => o.isMine && (!o.isChange || c.changeAddress !== null)));
  return (
    shown &&
    // As many coins as the sheet counted: denominations can make the same total from other coins,
    // ten mixed ones where it showed one (the input count is what the mixed-coin warnings read).
    s.inputs.length === estimate.inputCount &&
    paid === estimate.totalSent &&
    s.totalSent === estimate.totalSent &&
    s.fee === estimate.fee &&
    change === (estimate.change ?? 0) &&
    s.totalDebit === c.total - back
  );
}

/** `keepsPromise` for several address recipients: each is paid exactly what the sheet showed
 * (`receivedAmounts`), by one output to its address; every other output is change where the sheet
 * said; and the fee, the change and the debit are the confirmed ones. Two recipients subtracting
 * the fee fail closed: the sheet could not show what each receives. */
function keepsManyPromise(c: Confirmed, s: PreparedTxSummary): boolean {
  const { estimate, recipient: first } = c;
  if (isContact(first)) return false;
  const rs = [first, ...c.more];
  const received = receivedAmounts(rs, estimate.totalSent);
  if (!received) return false;
  const paidOutputs = s.outputs.filter((o) => !o.isChange);
  if (paidOutputs.length !== rs.length || takePayments(paidOutputs, rs, received)?.length !== 0) return false;
  const changeOk = s.outputs.filter((o) => o.isChange).every((o) => (c.changeAddress === null ? o.isMine : o.address === c.changeAddress));
  const sum = (outputs: PreparedTxSummary["outputs"]) => outputs.reduce((n, o) => n + o.amount, 0);
  const change = sum(s.outputs.filter((o) => o.isChange));
  const back = sum(s.outputs.filter((o) => o.isMine && (!o.isChange || c.changeAddress !== null)));
  return (
    changeOk &&
    sum(paidOutputs) === estimate.totalSent &&
    s.totalSent === estimate.totalSent &&
    s.fee === estimate.fee &&
    change === (estimate.change ?? 0) &&
    s.totalDebit === c.total - back
  );
}

/** Create Unsigned's PSBT keeps the sheet's promise (U-05 D37): `create_unsigned` plans again, so
 * the PSBT is checked before it is copied or saved. Every output is the payment to the address
 * the sheet showed, of the amount it showed, or change of the amount it showed where it said (the
 * wallet's own, or the custom address); the fee is the confirmed one; and it spends as many coins
 * as the estimate (an unsigned PSBT's inputs are all unsigned). With the fee and every output
 * fixed, the coins' total is too; chosen coins are spent exactly by the engine (U-03 D7). */
export function unsignedKeepsPromise(c: Confirmed, a: PsbtAnalysis): boolean {
  return a.unsignedInputs === c.estimate.inputCount && psbtKeepsOutputs(c, a);
}

export function psbtKeepsOutputs(c: Confirmed, a: PsbtAnalysis): boolean {
  const { estimate, recipient } = c;
  // A contact's address exists only once prepared: there is no unsigned contact payment.
  if (isContact(recipient)) return false;
  // The payments are taken out first, so a custom change address equal to a recipient's still
  // leaves the change to check.
  const rs = [recipient, ...c.more];
  const received = receivedAmounts(rs, estimate.totalSent);
  if (!received) return false;
  // The payments add up to what the sheet showed as sent (a planner's estimate that disagrees is no promise kept).
  if (received.reduce((n, a) => n + a, 0) !== estimate.totalSent) return false;
  const rest = takePayments(a.outputs, rs, received);
  if (rest === null) return false;
  const change =
    estimate.change === null
      ? rest.length === 0
      : rest.length === 1 && rest[0].amount === estimate.change && (c.changeAddress === null ? rest[0].isMine : rest[0].address === c.changeAddress);
  return change && a.fee === estimate.fee;
}

// ---------------------------------------------------------------- the result

export type Outcome =
  /** `note`: what else went through (an accepted contact request, DP3-06 D12). `waits`: it spends a
   * coin someone else sent that is not confirmed yet, so it confirms only after that payment. `memo`: the
   * merchant's own words, shown as theirs. */
  | { kind: "sent"; txid: string; amount: number; fee: number; note?: string; memo?: string; waits?: boolean }
  /** The transaction `txid` (empty where it is not known) may have reached the network. `retry`: the engine still holds it, so
   * Try again repeats the broadcast. */
  | { kind: "unknown"; text: string; retry: false; txid: string; amount: number; fee: number; note?: string; waits?: boolean }
  | { kind: "unknown"; text: string; retry: boolean; txid: string; draft: number; prepared: number; amount: number; fee: number; note?: string; waits?: boolean }
  /** `review`: what the review showed changed before it was signed; Review again opens it with a new estimate.
   * `error`: the engine's refusal, shown under Details (B-29). `moved`: Dash moved for it from another balance.
   * `earlier`: an earlier payment to them is in its way, which Review looks at anew; `arrived`: that one did, after all. */
  | { kind: "failed"; text: string; review?: true; error?: string; moved?: true; earlier?: { arrived: string | null } };

function lazyOutcomeText<T extends { text: string }>(outcome: T, read: () => string): T {
  Object.defineProperty(outcome, "text", { enumerable: true, configurable: false, get: read });
  return outcome;
}

/** A signed payment handed to the broadcast, its outcome not yet known. */
export type Sending = { amount: number; fee: number; note?: string; waits?: boolean };

/** The engine's codes for a first broadcast that released the transaction (E0-13 D8, `released`
 * in send.rs): nothing was sent and its handle is gone. */
const RELEASED = ["send.no_peers", "send.broadcast_rejected", "send.prepared_tx_spent", "send.cancelled"] as const;

/** A contact payment's first broadcast refused before its hand-off, its transaction still held
 * (DP3-01 D20, D23): another payment to the contact is locked or under way. Nothing was sent; the
 * sheet abandons it. */
const CONTACT_HELD = ["contact.payment_locked"] as const;

/** A first broadcast whose record could not be written: refused before its hand-off, so nothing
 * was sent, and the engine refuses a retry of it. The sheet abandons it. */
export const UNRECORDED = "storage" as const;

/** A first broadcast that was not sent: `abandon`, where the engine still holds the transaction,
 * then `notSent`. A payment held until a restart refuses its abandon; it is reported not sent all
 * the same. */
export async function settleNotSent(abandon: (() => Promise<unknown>) | null, notSent: () => void): Promise<void> {
  if (abandon) await abandon().catch(() => undefined);
  notSent();
}

/** The result sheet's sentence for a payment refused with each code (B-29): what happened and what
 * to do, never the title again. Any other code reads `general`. */
const NOT_SENT_TEXT = messageTable("pay.result.notSent", ["noPeers", "rejected", "preparedSpent", "cancelled", "heldUntilRestart", "closed", "storage", "contactLocked", "locked", "requestExpired", "requestPaid", "requestChanged", "general", "order", "contactPrepare"]);

/** What Pay itself says of a refused payment to a contact, or `null` where only the app's general words would be left:
 * its prepare sends nothing, whatever failed, and then says so (`contactPrepareNotSent`). */
export const contactRefusal = (e: unknown, chain: Chain, unit: Unit = "DASH", syncing = true): string | null => contactDataText(e, syncing) ?? sendErrorText(e, chain, unit)?.text ?? null;
/** A contact payment's prepare step failed: it never hands anything to the network (an Accept and pay's
 * accept may have gone out, so it speaks of money only). */
export const contactPrepareNotSent = () => NOT_SENT_TEXT.contactPrepare;
/** A gift card order's payment refused before its hand-off: it may have been paid before. */
export const orderNotSent = () => NOT_SENT_TEXT.order;
export const NOT_SENT_KEY: Readonly<Record<string, keyof typeof NOT_SENT_TEXT>> = {
  "send.no_peers": "noPeers",
  "send.broadcast_rejected": "rejected",
  "send.prepared_tx_spent": "preparedSpent",
  "send.cancelled": "cancelled",
  "send.held_until_restart": "heldUntilRestart",
  "app.unknown_handle": "closed",
  [UNRECORDED]: "storage",
  "contact.payment_locked": "contactLocked",
  "vault.locked": "locked",
  "uri.payment_request_expired": "requestExpired",
  "uri.payment_request_paid": "requestPaid",
  "uri.payment_request_changed": "requestChanged",
};

/** The result sheet's "failed" for the refusal `e`, its code and any reason the network gave under
 * Details. A code with no sentence of its own reads `unmapped` (where the app says why),
 * else `otherwise`, else `general`; an internal error never reads its engine message, which is under Details. */
export function notSentOutcome(e: unknown, unmapped?: () => string | null, otherwise?: string): Extract<Outcome, { kind: "failed" }> {
  const code = isAppError(e) ? e.code : null;
  // An internal error's message is the engine's, not a sentence for a person: it goes under Details only.
  const internal = code === "internal" && isAppError(e) ? e.message : null;
  const reason = code === "send.broadcast_rejected" && isAppError(e) && e.data?.kind === "reason" ? e.data.reason : internal;
  const outcome = { kind: "failed" as const, text: "", ...(code && { error: reason ? `${code}: ${reason}` : code }) };
  const key = code ? NOT_SENT_KEY[code] : undefined;
  return lazyOutcomeText(outcome, () => (key ? NOT_SENT_TEXT[key] : (saysWhy(e) || contactDataText(e) !== null || sendErrorText(e, "main") !== null ? unmapped?.() : null) ?? otherwise ?? NOT_SENT_TEXT.general));
}

/** The order's own refusals: it waits for no payment any more, its quote or its payment request expired or changed, the
 * company declined. */
const ORDER_REFUSALS = ["invalid_argument", "uri.payment_request_expired", "uri.payment_request_changed"] as const;

const orderRefusal = (e: unknown) => (alreadyPaid(e) ? undefined : ORDER_REFUSALS.find((c) => hasCode(e, c)));
const orderRefusalText = (e: unknown) => [ownRefusal(e), orderNotSent()].filter(Boolean).join(" ");

/** Whether `draft` pays a gift card order, by its address or by its payment request. */
export const paysGiftOrder = (draft: { giftOrder?: boolean; giftOrderId?: string }): boolean => draft.giftOrder === true || draft.giftOrderId !== undefined;

/** `notSentOutcome` of a payment for a gift card order (`paysGiftOrder`). The order's own refusals can come after it
 * was paid, so they say to check it first, and nothing may follow that says it was not paid (`movedNote`). What the
 * wallet itself has against the payment (`ownRefusal`) is said before that. `said`: any other refusal in words. */
export function orderNotSentOutcome(e: unknown, chain: Chain, unit: Unit = "DASH", said: () => string | null = () => failureText(e, chain, unit)): Extract<Outcome, { kind: "failed" }> {
  const code = orderRefusal(e);
  return code ? lazyOutcomeText({ kind: "failed" as const, text: "", error: code }, () => orderRefusalText(e)) : notSentOutcome(e, said, orderNotSent());
}

/** A first broadcast's refusal after which nothing was sent: the result sheet's "failed". */
export function firstBroadcastNotSent(e: unknown, contact = false): boolean {
  const notSent = ["send.held_until_restart", "app.unknown_handle", ...RELEASED, UNRECORDED, ...(contact ? CONTACT_HELD : [])] as const;
  return notSent.some((c) => hasCode(e, c));
}

/** The outcome of a failed broadcast of `prepared` (U-03 D10). Only a first attempt the engine
 * released, or one whose handle was already gone (never dispatched), is "not sent". Anything
 * else may have reached the network: it stays unknown, never abandoned, so the user is not
 * invited to pay twice. A retry is never released (the engine keeps an unknown transaction).
 * `giftOrder`: a retry asks the order's company first, whose refusal says nothing of the payment that may have gone. */
export function broadcastFailure(
  e: unknown,
  chain: Chain,
  held: { txid: string; draft: number; prepared: number; amount: number; fee: number; note?: string; waits?: boolean },
  first: boolean,
  unit: Unit = "DASH",
  contact = false,
  giftOrder = false,
): Outcome {
  // Not sent, but its coins stay reserved until a restart: no retry, which would send it.
  if (hasCode(e, "send.held_until_restart")) return notSentOutcome(e);
  const gone = hasCode(e, "app.unknown_handle");
  if (first && firstBroadcastNotSent(e, contact)) return notSentOutcome(e);
  // The handle went with the draft (a lock or network switch closed it): nothing to retry here.
  return lazyOutcomeText({ kind: "unknown" as const, text: "", retry: !gone, ...held }, () => (gone ? t("pay.error.noRetryHere") : giftOrder && orderRefusal(e) ? orderRefusalText(e) : failureText(e, chain, unit)));
}

/** `contact`: the payment pays a DashPay contact, whose data refusals say so (`contactDataText`). */
export function failureText(e: unknown, chain: Chain, unit: Unit = "DASH", contact = false, syncing = true): string {
  const data = contact ? contactDataText(e, syncing) : requestErrorText(e);
  if (data) return data;
  const send = sendErrorText(e, chain, unit);
  if (send) return send.text;
  return errorMessage(e);
}

/** A P2PKH input (the engine counts 148) and a change output, in bytes, and the most inputs a payment may carry. */
const INPUT_BYTES = 149;
const CHANGE_BYTES = 34;
const MAX_INPUTS = 500;

/** Whether "Any available funds" is known to spend plain coins alone: the engine plans with the plain coins
 * first (a confirmed coin `assetLockSpendable` is a subset of them: the send account's, not a denomination; an
 * unconfirmed one may be held back for its chain) and stops there when they pay. They pay when they cover the payment and the fee of a plan that
 * spent every one of them, at the estimate's rate; a plan that reached the fully mixed coins proves they did
 * not. */
function plainCoinsPay(coins: readonly Utxo[], estimate: Pick<TxEstimate, "totalSent" | "fee" | "leftOver" | "sizeBytes" | "spendsFullyMixed">): boolean {
  if (estimate.spendsFullyMixed || estimate.sizeBytes <= 0) return false;
  const plain = coins.filter((c) => c.spendable && c.assetLockSpendable && c.confirmations > 0 && !c.coinjoinDenominated && !c.pendingUnproven && c.excluded === null);
  if (plain.length === 0 || plain.length > MAX_INPUTS) return false;
  const rate = Math.max(0, estimate.fee - estimate.leftOver) / estimate.sizeBytes;
  const worstFee = Math.ceil(rate * (estimate.sizeBytes + plain.length * INPUT_BYTES + CHANGE_BYTES));
  return plain.reduce((n, c) => n + c.amount, 0) >= estimate.totalSent + Math.max(estimate.fee, worstFee);
}

/** The confirm sheet says the payment is not private (lane F): a normal or selected payment while
 * mixing runs, or with fully mixed coins in the wallet, that is known to spend a coin which is not
 * mixed at all; when it cannot be known, nothing is said. Coin control spends exactly the selected
 * coins: one that is not a denomination is unmixed. "Any available funds" plans with the plain coins
 * first and adds the denominations only when those cannot pay (dw-engine send `rounds`), so it is
 * known to spend plain coins alone when `plainCoinsPay`. A denomination is mixed,
 * at least partly, or its rounds are unknown, so it says nothing of it. A fully mixed payment never
 * says it. */
export function paysWithUnmixed(advanced: Advanced, coins: readonly Utxo[] | undefined, status: CoinJoinStatus | undefined, estimate?: Pick<TxEstimate, "totalSent" | "fee" | "leftOver" | "sizeBytes" | "spendsFullyMixed">): boolean {
  if (!status || advanced.coins === "mixed") return false;
  if (status.state === "idle" && status.balances.fullyMixed === 0) return false;
  if (!coins) return false;
  if (advanced.coins === "any") return estimate !== undefined && plainCoinsPay(coins, estimate);
  const byKey = new Map(coins.map((c) => [outpointKey(c.outpoint), c]));
  return advanced.selected.some((k) => byKey.get(k)?.coinjoinDenominated === false);
}
