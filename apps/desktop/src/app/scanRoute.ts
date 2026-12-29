// Where a code the phone's scanner read goes (Scan from the tab bar or Home): a payment opens Send
// filled in, its review following at once when the code names an amount; a contact link opens the
// contact; an invitation, App Connect or WalletConnect link opens its flow, as the same link opened
// from outside the app would (shellBridge.applyLink). A bare Dash or Platform address, or another
// chain's, opens Send with it; another chain's link that names an amount goes on to its swap's review.
// Nothing is sent: the review and its confirm still run.

import type { Backend } from "../api/backend";
import { errorMessage } from "../api/errorText";
import { asksExactly, detectExternalCrypto, linkRefusal, payableAmong } from "../dex/address";
import { t } from "../i18n";
import { applyLink, linkProblem } from "./shellBridge";
import { openPayForm } from "./ui";

const ANY_LINK = /^[a-z][a-z0-9+.-]*:/i;

export type ScanRouteApi = Pick<Backend, "routeLink" | "classifyAddress">;

/** Opens what the first usable code leads to: `null`, or why none could be used. */
export async function routeScanned(api: ScanRouteApi, network: string, texts: readonly string[]): Promise<string | null> {
  let problem: string | null = null;
  for (const text of texts) {
    const code = text.trim();
    if (!code) continue;
    const refusal = linkRefusal(code);
    if (refusal !== null) {
      problem ??= refusal;
      continue;
    }
    const link = ANY_LINK.test(code);
    try {
      const external = detectExternalCrypto(code);
      if (link && !external) {
        const route = await api.routeLink(network, code);
        const why = linkProblem(route);
        if (why !== null) {
          problem ??= why;
          continue;
        }
        if (route.kind === "pay") {
          const { uri, username } = route;
          openPayForm({ payPrefill: { address: uri.address, amount: uri.amount, label: uri.label, message: uri.message, username, memo: uri.memo }, payReview: uri.amount !== null });
        } else applyLink(route);
        return null;
      }
      const kind = link ? null : (await api.classifyAddress(network, code)).kind;
      if (kind === "core" || kind === "platform" || payableAmong(texts, code)) {
        openPayForm({ payPrefill: { address: code, amount: null, label: null, message: null, username: null, memo: null }, payReview: external !== null && asksExactly(external) });
        return null;
      }
    } catch (e) {
      problem ??= errorMessage(e);
    }
  }
  return problem ?? t("components.scanner.unknown");
}
