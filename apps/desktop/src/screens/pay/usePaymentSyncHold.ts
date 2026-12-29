import { useEffect, useState } from "react";
import { useBackend, usePaymentSync, useWalletScanned } from "../../api/queries";
import { t } from "../../i18n";
import { paymentSyncText } from "./paymentSync";

/** How long a start may take before the review says that it takes longer than usual. */
export const STARTING_LIMIT_MS = 60_000;

/** How long the wallet's first answer may take before the review says that there is none. */
export const ANSWER_LIMIT_MS = 1_000;

/** `text`: why the payment is held; `null` before the first answer. It comes well within the moment Send takes no press
 * anyway (`ARM_MS`), so Send keeps its look until then. */
export interface SyncHold {
  held: boolean;
  text: string | null;
}
const FREE: SyncHold = { held: false, text: null };

/** What holds a payment of `walletId` that waits for Dash (`waits`) in its review: it goes only once the wallet answered that it syncs.
 * Nothing is approved or moved meanwhile, and the review closes as ever. */
export function usePaymentSyncHold(walletId: string, waits: boolean): SyncHold {
  const asks = useBackend().paymentSync !== undefined;
  const { data: state, isError, errorUpdateCount } = usePaymentSync(walletId, waits);
  // Each new try takes the last one's error back until there was an answer: it stays failed until then.
  const failed = isError || (state === undefined && errorUpdateCount > 0);
  const starting = waits && state === "starting";
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!starting) return;
    const timer = setTimeout(() => setLate(true), STARTING_LIMIT_MS);
    return () => {
      clearTimeout(timer);
      setLate(false);
    };
  }, [starting]);
  const pending = waits && asks && state === undefined && !failed;
  const [silent, setSilent] = useState(false);
  useEffect(() => {
    if (!pending) return;
    const timer = setTimeout(() => setSilent(true), ANSWER_LIMIT_MS);
    return () => {
      clearTimeout(timer);
      setSilent(false);
    };
  }, [pending]);
  if (!waits || !asks) return FREE;
  if (failed || silent) return { held: true, text: t("pay.sync.unread") };
  if (state === undefined) return { held: true, text: null };
  const text = paymentSyncText(state, late);
  return { held: text !== null, text };
}

/** The same for Send's payment in two steps, which waits for the wallet's first scan too: the Dash its first step brings
 * may not show before that, and the second one could not go. */
export function useSendHold(walletId: string, waits: boolean): SyncHold {
  const sync = usePaymentSyncHold(walletId, waits);
  const scanned = useWalletScanned(walletId, waits);
  if (!waits || sync.held || scanned) return sync;
  return { held: true, text: scanned === undefined ? null : t("errors.stillSyncing") };
}
