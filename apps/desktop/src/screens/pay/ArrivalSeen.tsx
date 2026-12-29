import { useEffect, useState, useSyncExternalStore } from "react";
import { isAppError } from "../../api/backend";
import { SHIELDED_CODES } from "../../api/pending";
import { useBackend } from "../../api/queries";
import { isShellCovered, useShellCovered } from "../../app/returnCover";
import { exposedNow, useExposed } from "../../components/exposed";

/** The payment that the refusal `error` says arrived after all. */
export const arrivedAfterAll = (error: unknown): string | null => (isAppError(error) && error.code === SHIELDED_CODES.earlierArrived && error.data?.kind === "txid" ? error.data.txid : null);

const pageShown = () => document.visibilityState === "visible";
const watchPage = (changed: () => void) => {
  document.addEventListener("visibilitychange", changed);
  return () => document.removeEventListener("visibilitychange", changed);
};

/** Within the text that says so: once the user can see that the earlier payment `txid` arrived, the engine needn't say it
 * again. Not while the page is hidden, nor under a dialog, a lock or a phone's return cover. */
export function ArrivalSeen({ walletId, txid }: { walletId: string; txid: string | null }) {
  const b = useBackend();
  const [mark, setMark] = useState<HTMLElement | null>(null);
  const exposed = useExposed(mark);
  const covered = useShellCovered();
  const shown = useSyncExternalStore(watchPage, pageShown);
  useEffect(() => {
    if (txid === null || !exposed || covered || !shown) return;
    // What covers it can come in the same step as the text, and is known one later: asked again then.
    const seen = setTimeout(() => {
      if (exposedNow(mark) && pageShown() && !isShellCovered()) void b.answerEarlierPayment(walletId, txid, true).catch(() => undefined);
    });
    return () => clearTimeout(seen);
  }, [b, walletId, txid, mark, exposed, covered, shown]);
  return <span ref={setMark} hidden />;
}
