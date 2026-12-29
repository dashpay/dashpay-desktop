import { useEffect } from "react";
import { isAppError } from "../../api/backend";
import { SHIELDED_CODES } from "../../api/pending";
import { useBackend } from "../../api/queries";

/** The payment that the refusal `error` says arrived after all. */
export const arrivedAfterAll = (error: unknown): string | null => (isAppError(error) && error.code === SHIELDED_CODES.earlierArrived && error.data?.kind === "txid" ? error.data.txid : null);

/** Beside the text that says so: the user sees now that the earlier payment `txid` arrived, so the engine needn't say it
 * again. */
export function ArrivalSeen({ walletId, txid }: { walletId: string; txid: string | null }) {
  const b = useBackend();
  useEffect(() => {
    if (txid === null) return;
    // Not while the page is hidden.
    const seen = () => {
      if (document.visibilityState !== "visible") return;
      document.removeEventListener("visibilitychange", seen);
      void b.answerEarlierPayment(walletId, txid, true).catch(() => undefined);
    };
    document.addEventListener("visibilitychange", seen);
    seen();
    return () => document.removeEventListener("visibilitychange", seen);
  }, [b, walletId, txid]);
  return null;
}
