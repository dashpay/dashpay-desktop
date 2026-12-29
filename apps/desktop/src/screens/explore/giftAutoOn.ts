// Gift cards are simply available: once the user agreed to their sellers (services/agreed.ts) and
// Stores is open on a network, every provider that
// works there turns on by itself (the same per-network settings Settings holds: CTX everywhere;
// PiggyCards, Bitrefill and CardsRelay's production server on mainnet, where CardsRelay's staging
// server is on for testnet already), so no company is contacted before then. A network whose
// providers were ever chosen, by this or in Settings, keeps that choice (explore/removed.ts). One with
// providers on from before that was kept gets CardsRelay beside them, once.

import { useEffect, useRef } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { useLaunch } from "../../app/App";
import { ui, useUi } from "../../app/ui";
import { giftCardsDecided } from "../../explore/removed";
import { savePrefs } from "../../settings/prefs";

type GiftPrefs = { giftCardsNetworks: string[]; ctxGiftCardsNetworks: string[]; bitrefillGiftCardsNetworks: string[]; cardsrelayGiftCardsNetworks: string[] };

/** Whether any gift card provider is on for the network `dir`. */
export const giftCardsOn = (p: GiftPrefs, dir: string) => p.giftCardsNetworks.includes(dir) || p.ctxGiftCardsNetworks.includes(dir) || p.bitrefillGiftCardsNetworks.includes(dir);

/** While `active` (Stores is shown, the sellers agreed to), turns the providers on once for an undecided network. A save
 * that fails leaves the network undecided, so the next visit tries again. */
export function useGiftCardsAutoOn(network: NetworkInfo, active: boolean) {
  const backend = useBackend();
  const launch = useLaunch();
  const dir = network.dirName;
  const on = useUi((s) => giftCardsOn(s.prefs, dir));
  const tried = useRef<string | null>(null);
  useEffect(() => {
    if (!active || tried.current === dir || giftCardsDecided(dir)) return;
    const prefs = ui.get().prefs;
    if (on && (network.kind !== "mainnet" || prefs.cardsrelayGiftCardsNetworks.includes(dir))) return;
    tried.current = dir;
    const add = (list: string[]) => (list.includes(dir) ? list : [...list, dir]);
    savePrefs(backend, launch, on ? { cardsrelayGiftCardsNetworks: add(prefs.cardsrelayGiftCardsNetworks) } : {
      ctxGiftCardsNetworks: add(prefs.ctxGiftCardsNetworks),
      ...(network.kind === "mainnet"
        ? {
            giftCardsNetworks: add(prefs.giftCardsNetworks),
            bitrefillGiftCardsNetworks: add(prefs.bitrefillGiftCardsNetworks),
            cardsrelayGiftCardsNetworks: add(prefs.cardsrelayGiftCardsNetworks),
          }
        : {}),
    }).catch(() => {
      tried.current = null;
    });
  }, [active, on, dir]); // eslint-disable-line react-hooks/exhaustive-deps
}
