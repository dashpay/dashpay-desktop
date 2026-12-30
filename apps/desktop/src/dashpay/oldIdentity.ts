// Moving a username from an identity the wallet doesn't hold, with one of that identity's private
// keys: what the check's answers and the move's refusals say, and
// the names read again after a move.

import type { QueryClient } from "@tanstack/react-query";
import { hasCode, type Backend } from "../api/backend";
import type { OldIdentityCheck } from "../api/generated/types";
import { refusedWhileLocked, whenUnlocked } from "../api/lockGate";
import { platformHoldText } from "../api/platformHold";
import { t } from "../i18n";
import { settleTrade } from "./marketplace";

export type FoundOldIdentity = Extract<OldIdentityCheck, { kind: "ready" }>;

/** Why a key can't move a username. */
export function refusalText(check: Exclude<OldIdentityCheck, FoundOldIdentity>): string {
  return t(`dashpay.oldIdentity.problem.${check.kind}`);
}

/** A failure from before anything is signed: a hold, or a read of Platform. */
function readErrorText(e: unknown, sending: boolean): string | null {
  const held = platformHoldText(e, sending);
  if (held) return held;
  if (hasCode(e, "platform.context_unavailable")) return t("dashpay.registration.startError.notSynced");
  if (hasCode(e, "platform.timeout")) return t("common.tookTooLong");
  if (hasCode(e, "platform.signer_unavailable")) return t("dashpay.join.watchOnly");
  if (hasCode(e, "platform.unavailable") || hasCode(e, "platform.trust_mismatch")) return t("dashpay.oldIdentity.problem.unavailable");
  return null;
}

export function checkErrorText(e: unknown): string {
  return readErrorText(e, false) ?? t("dashpay.oldIdentity.problem.unavailable");
}

/** Whether a failed move may have gone out all the same: no refusal, nor a read that failed first. */
export function mayHaveMoved(e: unknown): boolean {
  const refused = ["platform.insufficient_credits", "platform.signer_unavailable", "invalid_argument", "identity.not_found", "internal"] as const;
  return platformHoldText(e, true) === null && !refused.some((code) => hasCode(e, code));
}

/** A move's failure. A transition that went out unanswered is `platform.broadcast_unknown`; an
 * unknown code may be one too, so it never says that nothing moved. Nor does a refusal after an
 * earlier try at the same name that `mayHaveMoved`: the name may have changed hands by that try.
 * `failed` says that nothing moved. */
export function moveErrorText(e: unknown, earlier = false, failed = t("dashpay.oldIdentity.problem.failed")): string {
  const early = readErrorText(e, true);
  if (early) return early;
  if (hasCode(e, "platform.insufficient_credits")) return t("dashpay.oldIdentity.problem.credits");
  if (!earlier && (["invalid_argument", "identity.not_found", "internal"] as const).some((code) => hasCode(e, code))) return failed;
  return t("dashpay.oldIdentity.problem.unsure");
}

/** Reads the names of `identity` that a move may have changed. A wallet that locked during the move reads them
 * after the unlock, also when dw-app's refusal, which it holds for two seconds, comes after the unlock. What waits
 * holds no key. */
export async function readMovedNames(b: Pick<Backend, "refreshUsernames">, queries: QueryClient, walletId: string, identity: string): Promise<void> {
  await whenUnlocked();
  try {
    await b.refreshUsernames(walletId, identity);
  } catch (e) {
    if (refusedWhileLocked(e)) return readMovedNames(b, queries, walletId, identity);
  }
  await settleTrade(queries, walletId, null);
}
