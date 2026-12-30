// The gift card sellers a network uses, and whether the user agreed to them (services/agreed.ts).

import type { NetworkInfo } from "../../api/generated/types";
import { navigate, ui, useUi } from "../../app/ui";
import { giftCardsDecided } from "../../explore/removed";
import { useServiceAgreed } from "../../services/agreed";
import { generalMoreTab } from "../settings/General";
import { CARDSRELAY_NETWORKS, type ProviderId } from "./model";

/** A card asked for from its payment stays asked for: Stores opens it once its seller is on. */
export function openGiftCardSettings() {
  navigate("settings", { settingsTab: generalMoreTab(), settingsFocus: "settings-gift-cards", giftOrder: ui.get().giftOrder });
}

/** The sellers that work on `kind`. */
const available = (kind: NetworkInfo["kind"]): ProviderId[] =>
  kind === "mainnet" ? ["ctx", "piggy", "bitrefill", "cardsrelay"] : CARDSRELAY_NETWORKS.includes(kind) ? ["ctx", "cardsrelay"] : ["ctx"];

/** The sellers the user agreed to. */
export function useAgreedSellers(): Record<ProviderId, boolean> {
  return { ctx: useServiceAgreed("ctx"), piggy: useServiceAgreed("piggy"), bitrefill: useServiceAgreed("bitrefill"), cardsrelay: useServiceAgreed("cardsrelay") };
}

/** The sellers on for `network`; before a choice was kept (screens/explore/giftAutoOn.ts), also the
 * ones that would turn on, so one sheet asks about all. `ask`: one of them is not agreed to; `missing`: one that is on
 * is not; `none`: not one is agreed to. */
export function useGiftSellers(network: NetworkInfo): { sellers: ProviderId[]; ask: boolean; missing: boolean; none: boolean } {
  const agreed = useAgreedSellers();
  const prefs = useUi((s) => s.prefs);
  const dir = network.dirName;
  const lists = { ctx: prefs.ctxGiftCardsNetworks, piggy: prefs.giftCardsNetworks, bitrefill: prefs.bitrefillGiftCardsNetworks, cardsrelay: prefs.cardsrelayGiftCardsNetworks };
  const works = available(network.kind);
  const decided = giftCardsDecided(dir);
  const chosen = decided || prefs.ctxGiftCardsNetworks.includes(dir) || prefs.giftCardsNetworks.includes(dir) || prefs.bitrefillGiftCardsNetworks.includes(dir);
  const sellers = chosen ? works.filter((id) => lists[id].includes(dir) || (id === "cardsrelay" && network.kind === "mainnet" && !decided)) : works;
  return { sellers, ask: sellers.some((id) => !agreed[id]), missing: sellers.some((id) => !agreed[id] && lists[id].includes(dir)), none: sellers.every((id) => !agreed[id]) };
}
