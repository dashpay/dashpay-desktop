import { useEffect } from "react";
import { isAppError } from "../../api/backend";
import { SHIELDED_CODES } from "../../api/pending";
import { useBackend } from "../../api/queries";

/** Beside the text of the refusal `error`: the user sees now that an earlier payment arrived after all, so the engine
 * needn't say it again. */
export function ArrivalSeen({ walletId, error }: { walletId: string; error: unknown }) {
  const b = useBackend();
  const txid = isAppError(error) && error.code === SHIELDED_CODES.earlierArrived && error.data?.kind === "txid" ? error.data.txid : null;
  useEffect(() => {
    if (txid === null) return;
    // Not while another window or app covers it.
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
