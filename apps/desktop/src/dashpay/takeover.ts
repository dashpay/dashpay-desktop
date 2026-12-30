// Bringing an identity of another app into a wallet that has none, with the identity's Master key: what the check's
// refusals say. The key works as in oldIdentity.ts, whose words its failures share.

import type { TakeoverCheck } from "../api/generated/types";
import { t } from "../i18n";

export type FoundIdentity = Extract<TakeoverCheck, { kind: "ready" }>;
type Refused = Exclude<TakeoverCheck["kind"], "ready" | "alreadyHere">;

/** Why a key can't bring its identity here. */
export function takeoverRefusalText(kind: Refused): string {
  if (kind === "notAKey" || kind === "wrongNetwork" || kind === "noIdentity") return t(`dashpay.oldIdentity.problem.${kind}`);
  return t(`dashpay.takeover.problem.${kind}`);
}
