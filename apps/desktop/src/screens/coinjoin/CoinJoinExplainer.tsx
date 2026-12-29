// dash-qt's CoinJoin information (QT-018, QT-153), shown before a wallet's first start of mixing:
// from the status card's Start mixing and from the mix-an-amount forms. Dismissal is remembered
// per wallet, here and in local storage.

import { useSyncExternalStore } from "react";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { CoinJoinText } from "../../coinjoin/model";
import { useT } from "../../i18n";

const SEEN_KEY = "dashpay.coinjoin.explainer.seen";
const seenHere = new Set<string>();
const listeners = new Set<() => void>();

function seen(walletId: string): boolean {
  if (seenHere.has(walletId)) return true;
  try {
    return localStorage.getItem(`${SEEN_KEY}:${walletId}`) === "1";
  } catch {
    return false;
  }
}

export function markExplainerSeen(walletId: string) {
  seenHere.add(walletId);
  try {
    localStorage.setItem(`${SEEN_KEY}:${walletId}`, "1");
  } catch {
    // This window still remembers the dismissal.
  }
  for (const l of listeners) l();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Whether the wallet's first-use explainer was dismissed. */
export function useExplainerSeen(walletId: string): boolean {
  return useSyncExternalStore(subscribe, () => seen(walletId));
}

/** `arm`: its Start mixing gives a phone's consent, so the tap that opened it cannot also press it. */
export function CoinJoinExplainer({ onClose, onStart, returnFocus, arm = false }: { onClose: () => void; onStart?: () => void; returnFocus: () => HTMLElement | null; arm?: boolean }) {
  const t = useT();
  return (
    <Sheet title={t("coinjoin.explainer.title")} width="small" testId="coinjoin-explainer" slideOut onClose={onClose} returnFocus={returnFocus}>
      <div className="coinjoin-explainer">
        {(["what", "rounds", "pay"] as const).map((k) => (
          <p key={k}>{t(`coinjoin.explainer.${k}`)}</p>
        ))}
      </div>
      <div className="sheet-actions">
        <DashButton variant={onStart ? "tintedGray" : "filledBlue"} size="large" data-testid="coinjoin-explainer-close" data-dismiss onClick={onClose}>
          {t("coinjoin.explainer.close")}
        </DashButton>
        {onStart && (
          <DashButton variant="filledBlue" size="large" data-testid="coinjoin-explainer-start" arm={arm} onClick={onStart}>
            {CoinJoinText.start}
          </DashButton>
        )}
      </div>
    </Sheet>
  );
}
