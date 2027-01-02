// What a move of Platform credits signs after its review.

import type { GrantRequest, WithdrawAmount } from "../api/generated/types";

/** `asked` as it is signed: everything only as its quote showed it, `credits` under the quote's grant. The
 * engine plans everything again right before it signs and refuses (`credits.quote_changed`) when that comes
 * to another amount or fee. */
export function quotedAmount(asked: WithdrawAmount, credits: string, grant: GrantRequest): WithdrawAmount {
  return asked.kind === "all" ? { kind: "quotedAll", credits, maxCredits: grant.maxCredits } : asked;
}
