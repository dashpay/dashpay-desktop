// A payment request (BIP70/BIP72, IOS-049): what Send says about one, from dw-app's `bip70Open`
// answer to the merchant's acknowledgement. dw-app fetches and verifies the request; the
// payment goes through the normal confirm sheet, and `bip70Broadcast` sends it and tells the
// merchant.

import { hasCode } from "../../api/backend";
import type { Bip70Ack, Bip70Failure, Bip70Merchant } from "../../api/generated/types";
import { t } from "../../i18n";

/** What the confirm sheet shows and checks for a payment request. */
export interface RequestFacts {
  merchant: Bip70Merchant;
  requestHost: string;
  memo: string | null;
  /** UNIX seconds; `null`: it does not expire. */
  expiresAt: number | null;
  /** The provider whose order named the request (CTX): shown as who asks when the request is not
   * signed, with no warning; dw-app fetched it only from that provider's own domains. */
  provider?: string;
}

/** Whether the request's sender goes unconfirmed: not signed, and no provider's order named it. */
export const requestUnconfirmed = (request: RequestFacts) => request.merchant.kind !== "verified" && request.provider === undefined;

export function failureText(reason: Bip70Failure): string {
  switch (reason.kind) {
    case "untrustedCertificate":
      return reason.expired ? t("pay.request.failure.certificateExpired") : t("pay.request.failure.untrustedCertificate");
    case "wrongNetwork":
      return t("pay.request.failure.wrongNetwork", { network: reason.requested });
    default:
      return t(`pay.request.failure.${reason.kind}`);
  }
}

/** Whether the request can still be paid at `nowMs`. */
export const requestLive = (expiresAt: number | null, nowMs: number) => expiresAt === null || nowMs < expiresAt * 1000;

/** Whole seconds left at `nowMs`, never below zero; `null` for a request that does not expire. */
export const secondsLeft = (expiresAt: number | null, nowMs: number): number | null =>
  expiresAt === null ? null : Math.max(0, Math.ceil((expiresAt * 1000 - nowMs) / 1000));

/** `m:ss` under an hour, `h:mm:ss` from one. */
export function countdown(secs: number): string {
  const s = String(secs % 60).padStart(2, "0");
  const m = Math.floor(secs / 60) % 60;
  const h = Math.floor(secs / 3600);
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

/** The Expires row's value at `nowMs`. */
export function expiryText(expiresAt: number | null, nowMs: number): string {
  const left = secondsLeft(expiresAt, nowMs);
  if (left === null) return t("pay.request.noExpiry");
  return left === 0 ? t("pay.request.expiredNow") : t("pay.request.expiresIn", { time: countdown(left) });
}

/** The confirm sheet refuses Send for a payment request that expired (dw-app checks again before
 * it signs and before it sends). */
export const paymentRequestRefused = (draft: { paymentRequest?: RequestFacts }, nowMs: number) =>
  draft.paymentRequest !== undefined && !requestLive(draft.paymentRequest.expiresAt, nowMs);

/** What the result says about the merchant, beside the sent payment; `undefined` when there is
 * no one to tell. `memo`: the merchant's own words. */
export function ackNote(ack: Bip70Ack): { note: string; memo?: string } | undefined {
  switch (ack.kind) {
    case "acknowledged":
      return { note: t("pay.request.ack.acknowledged"), ...(ack.memo && { memo: ack.memo }) };
    case "notAcknowledged":
      return { note: t("pay.request.ack.notAcknowledged") };
    case "noPaymentUrl":
      return undefined;
  }
}

/** dw-app's refusals of a payment request's draft, prepare or broadcast; `null` for others. */
export function requestErrorText(e: unknown): string | null {
  if (hasCode(e, "uri.payment_request_expired")) return t("pay.request.error.expired");
  if (hasCode(e, "uri.payment_request_paid")) return t("pay.request.error.paid");
  if (hasCode(e, "uri.payment_request_changed")) return t("pay.request.error.changed");
  return null;
}
