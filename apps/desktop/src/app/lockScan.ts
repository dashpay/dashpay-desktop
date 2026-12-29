// Lock screen ▸ Scan to pay: a QR code read while the wallet is locked. The window keeps only the
// payment request the code carries, as it keeps a `dash:` link opened while locked (shellBridge
// `applyLink`): Pay's route and its prefill, nothing of the wallet. Once unlocked, Pay shows it
// filled in, and Review and Confirm run as for any payment.
//
// Only a code that can be a payment is read: a `dash:` or `pay:` link (through the link router,
// which parses it and touches no wallet), a bare Core or Platform address (classified, as typed), or another
// chain's link or address, which Pay takes to a swap (read here, asking no service).
// Any other code (an invitation, a contact, a web link) is not routed at all, so nothing is stashed
// or opened while locked, and the lock screen says it was not a payment request.

import type { Backend } from "../api/backend";
import type { PaymentRequestLink } from "../api/generated/types";
import { payableAmong } from "../dex/address";
import type { PayPrefill } from "./ui";

const PAY_LINK = /^(dash|pay):/i;
const ANY_LINK = /^[a-z][a-z0-9+.-]*:/i;

const bare = (address: string): LockScanResult => ({ kind: "pay", prefill: { address, amount: null, label: null, message: null, username: null, memo: null } });

export type LockScanResult = { kind: "pay"; prefill: PayPrefill } | { kind: "request"; request: PaymentRequestLink } | { kind: "none" };

/** The first code in `texts` that is a payment, as Pay takes it. */
export async function paymentOf(b: Pick<Backend, "routeLink" | "classifyAddress">, network: string, texts: readonly string[]): Promise<LockScanResult> {
  for (const text of texts) {
    const code = text.trim();
    if (!code || code.length > 4096) continue;
    try {
      if (PAY_LINK.test(code)) {
        const route = await b.routeLink(network, code);
        if (route.kind === "pay") {
          const { uri, username } = route;
          return { kind: "pay", prefill: { address: uri.address, amount: uri.amount, label: uri.label, message: uri.message, username, memo: uri.memo } };
        }
        if (route.kind === "paymentRequest") return { kind: "request", request: route.request };
      } else if (!ANY_LINK.test(code)) {
        const kind = (await b.classifyAddress(network, code)).kind;
        if (kind === "core" || kind === "platform" || payableAmong(texts, code)) return bare(code);
      } else if (payableAmong(texts, code)) return bare(code);
    } catch {
      // Not readable as a payment: the next code, else "not a payment request".
    }
  }
  return { kind: "none" };
}
