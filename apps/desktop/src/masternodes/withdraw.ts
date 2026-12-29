// The evonode credit withdrawal's destination row and its unverified refusals (MG-13, H-09), for
// the withdraw sheet MG-10 S4 builds on `mn_withdrawal_quote`.

import { hasCode } from "../api/backend";
import type { MnDestination, MnHeldKey, MnWithdrawalKey, MnWithdrawalQuote, MnWithdrawalRequest } from "../api/generated/types";
import { t } from "../i18n";

/** Why a destination still reads `checking` (MG-13 `WithdrawalCheckingReason`). */
export type WithdrawCheckingReason = Extract<MnDestination, { kind: "checking" }>["reason"];

/** Where a withdrawal by one key pays (MG-13 `WithdrawalDestinationCheck`), as the quote's
 * `ownerDestination` and `payoutDestination` carry it. */
export type WithdrawDestination = MnDestination;

/** The destination row: the address once fixed, "Checking…" while it is not. */
export function withdrawDestinationText(d: WithdrawDestination): string {
  return d.kind === "fixed" ? d.address : t("masternodes.withdraw.checking");
}

/** What the sheet says under a destination that still checks; `null` for one that is fixed or
 * checks for a reason other than unverified data, an unconfirmed payout change, an abandoned one
 * that may still confirm, a P2SH payout, or a Platform newer than this app. */
export function destinationNote(d: WithdrawDestination | null | undefined): string | null {
  if (d?.kind !== "checking") return null;
  if (d.reason === "unverified") return t("masternodes.withdraw.unverified");
  if (d.reason === "payout_change_unconfirmed") return t("masternodes.withdraw.payoutUnconfirmed");
  if (d.reason === "payout_change_abandoned") return t("masternodes.withdraw.heldAbandonedChange");
  if (d.reason === "owner_payout_p2sh") return t("masternodes.withdraw.ownerPayoutP2sh");
  if (d.reason === "unknown_protocol") return t("masternodes.withdraw.unknownProtocol");
  return null;
}

export function keySource({ source, identityKeyId }: MnHeldKey): string {
  const label = source.kind === "keychain_owner" ? t("masternodes.withdraw.derived", { index: source.index })
    : source.kind === "wallet_payout" ? t("masternodes.withdraw.walletKey", { path: source.path })
    : t(`masternodes.withdraw.${source.kind}`);
  return t("masternodes.withdraw.keySource", { label, id: identityKeyId });
}

export function withdrawalRequest(quote: MnWithdrawalQuote, key: MnWithdrawalKey, credits: string, to: string): MnWithdrawalRequest | null {
  if (quote.open && quote.open.state !== "refused") return null;
  if (BigInt(credits) < BigInt(quote.minCredits) || BigInt(credits) > BigInt(quote.claimableCredits)) return null;
  const amounts = { proTxHash: quote.proTxHash, credits, feeCredits: quote.feeCredits };
  if (key === "owner") {
    if (!quote.ownerKey || quote.ownerDestination?.kind !== "fixed") return null;
    return { ...amounts, target: { key, reviewedAddress: quote.ownerDestination.address } };
  }
  if (!quote.payoutKey || quote.payoutDestination?.kind !== "fixed" || !to.trim()) return null;
  return { ...amounts, target: { key, destination: to.trim(), reviewedKey: quote.payoutKey } };
}

/** The refusal of a withdrawal held by an unconfirmed payout change, as its two paragraphs; `null`
 * for any other error or destination. */
export function payoutUnconfirmedRefusal(e: unknown, destination?: WithdrawDestination | null): [string, string] | null {
  const held = destination?.kind === "checking" && destination.reason === "payout_change_unconfirmed";
  if (!held || !hasCode(e, "masternodes.withdrawal_destination_checking")) return null;
  return [t("masternodes.withdraw.payoutUnconfirmedWait"), t("masternodes.withdraw.payoutUnconfirmedAbandon")];
}

/** The withdrawal's refusals over unverified identity data; `null` for any other. `destination`:
 * the quote's destination for the chosen key, which says why `withdrawal_destination_checking`
 * still checks (its error carries no reason). */
export function withdrawUnverifiedText(e: unknown, destination?: WithdrawDestination | null): string | null {
  if (hasCode(e, "masternodes.withdrawal_unverified")) return t("masternodes.withdraw.unverified");
  if (hasCode(e, "masternodes.withdrawal_destination_checking") && destination?.kind === "checking" && destination.reason === "unverified")
    return t("masternodes.withdraw.unverified");
  return null;
}
