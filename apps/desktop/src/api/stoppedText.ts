import { t, type Key } from "../i18n";
import { errorKey } from "./errorText";
import type { ErrorCode } from "./generated/types";

/** A refusal its flow has no words for: an approval that ran out before it was used says so, any other code is named by
 * `key`'s sentence. */
export function stoppedText(key: Extract<Key, `${string}.stoppedWith` | "transfer.move.error.stopped" | "transfer.shielded.progress.errorCode">, code: string): string {
  const own = errorKey(code as ErrorCode);
  return own === "errors.authorizationExpired" || own === "onboarding.failure.vault.grant_invalid" ? t(own) : t(key, { code });
}
