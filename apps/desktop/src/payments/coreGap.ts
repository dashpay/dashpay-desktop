// Wherever a balance offered for spending from the Dash wallet is lower than Home's Dash figure, the
// difference is named under it in Home's own amounts ("0.20 pending · 2.22 in CoinJoin"), so the two
// figures never disagree unexplained. Home's figure is drawn as Overview draws it.

import type { NetworkInfo } from "../api/generated/types";
import { useBalance, useHeroSync, useUtxos } from "../api/queries";
import { useUi } from "../app/ui";
import { useCoinJoinStatus } from "../coinjoin/queries";
import { useDisplay } from "../format/display";
import { homeBalance } from "../format/homeBalance";
import { arrivingDuffs, coreGap, coreGapParts, type CoreGapPart } from "../format/spendable";
import type { DashElsewhere } from "../dashpay/status";
import { coinJoinMoney, inCoinJoinText } from "./coinJoinMoney";
import { t } from "../i18n";

/** What of Home's Dash figure `offered` leaves out, in parts (`coreGapParts`); `null` hides it (unread, or not
 * this source). The CoinJoin part is `coinJoinMoney`'s figure, with its action beside it where the screen offers it. */
export function useCoreGap(walletId: string, network: NetworkInfo, offered: number | null | undefined): CoreGapPart[] | null {
  const parts = useGap(walletId, network, offered).parts;
  return parts.length > 0 ? parts : null;
}

/** The wallet's Dash `offered` leaves out, for a payment short of it: what is confirming and will be
 * spendable, and all of it by name, CoinJoin's included where Home shows that apart. `undefined`
 * while unread; `offered` `null` reads no coins. */
export function useDashElsewhere(walletId: string, network: NetworkInfo, offered: number | null): DashElsewhere | undefined {
  const { gap, parts, apart, amount, coins, read } = useGap(walletId, network, offered, offered !== null, true);
  if (offered === null || !read) return undefined;
  const all = apart > 0 ? [...parts, { text: inCoinJoinText(amount(apart)) }] : parts;
  const duffs = apart + (gap ? Object.values(gap).reduce((n, part) => n + part, 0) : 0);
  return {
    arriving: arrivingDuffs(coins),
    mixed: (gap?.denominated ?? 0) > 0 || (gap?.coinjoin ?? 0) > 0 || apart > 0,
    held: all.length > 0 ? { duffs, text: all.map((p) => p.text).join(t("home.core.separator")) } : null,
  };
}

function useGap(walletId: string, network: NetworkInfo, offered: number | null | undefined, enabled = true, unit = false) {
  const balanceRead = useBalance(walletId);
  const hero = useHeroSync(walletId);
  const statusRead = useCoinJoinStatus(walletId);
  const coinsRead = useUtxos(walletId, enabled);
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const balance = balanceRead.data;
  const status = statusRead.data;
  const coins = coinsRead.data;
  const read = balanceRead.isFetched && statusRead.isFetched && coinsRead.isFetched;
  // As Overview draws it, its sync reading included (a scan in progress shows Dash whole).
  const home = balance ? homeBalance(balance, "absent", "absent", status, hero, 0, shown.phone).pools.core : null;
  // Short amounts, as Home's own "0.20 pending": a phone's without the unit, a window's with it. In a
  // sentence (`unit`) a phone's has it too.
  const amount = (d: number) => (discreet ? shown.masked() : shown.phone && !unit ? shown.brief(d) : `${shown.brief(d)} ${shown.name}`);
  const money = coinJoinMoney(status, shown.phone);
  const gap = coreGap(home, offered, { balance, coins, coinjoin: money });
  return { gap, parts: coreGapParts(gap, amount), apart: money && !money.inHomeDash ? money.duffs : 0, amount, coins, read };
}

/** The same, as one line ("0.20 pending · 2.22 in CoinJoin"). */
export function useCoreGapText(walletId: string, network: NetworkInfo, offered: number | null | undefined): string | null {
  const parts = useCoreGap(walletId, network, offered);
  return parts ? parts.map((p) => p.text).join(t("home.core.separator")) : null;
}
