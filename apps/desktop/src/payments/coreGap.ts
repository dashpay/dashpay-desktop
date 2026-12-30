// Wherever a balance offered for spending from the Dash wallet is lower than Home's Dash figure, the
// difference is named under it in Home's own amounts ("0.20 pending · 2.22 in CoinJoin"), so the two
// figures never disagree unexplained. Home's figure is drawn as Overview draws it.

import { useQuery } from "@tanstack/react-query";
import type { NetworkInfo } from "../api/generated/types";
import { keys, useBackend, useBalance, useHeroSync, useUtxos } from "../api/queries";
import { useUi } from "../app/ui";
import { useCoinJoinStatus } from "../coinjoin/queries";
import { useDisplay } from "../format/display";
import { homeBalance } from "../format/homeBalance";
import { arrivingDuffs, coreGap, coreGapParts, coreGapText, type CoreGapPart } from "../format/spendable";
import { COIN_FEE_DUFFS, type DashElsewhere } from "../dashpay/status";
import { coinJoinMoney, inCoinJoinText } from "./coinJoinMoney";
import { t } from "../i18n";

/** What of Home's Dash figure `offered` leaves out, in parts (`coreGapParts`); `null` hides it (unread, or not
 * this source). The CoinJoin part is `coinJoinMoney`'s figure, with its action beside it where the screen offers it. */
export function useCoreGap(walletId: string, network: NetworkInfo, offered: number | null | undefined, source: "send" | "assetLock" = "assetLock"): CoreGapPart[] | null {
  const parts = useGap(walletId, network, offered, source).parts;
  return parts.length > 0 ? parts : null;
}

/** The wallet's Dash `offered` leaves out, for a payment short of it: what is confirming and will be
 * spendable, and all of it by name, CoinJoin's included where Home shows that apart. `undefined`
 * while unread; `offered` `null` reads no coins. */
export function useDashElsewhere(walletId: string, network: NetworkInfo, offered: number | null): DashElsewhere | undefined {
  const b = useBackend();
  const { gap, parts, apart, status, amount, coins, read } = useGap(walletId, network, offered, "join");
  const free = status?.balances.coinjoinAccount ?? 0;
  const mixed = free > 0 || coins?.some((c) => c.coinjoinDenominated && c.excluded === null);
  const holds = mixed ? coins?.filter((c) => c.excluded === null && (c.reserved || c.userLocked)) ?? [] : [];
  // The asset-lock builder refuses even a small hold on a funding account.
  const blocked = holds.some((c) => !c.coinjoinAccount);
  const canMove = offered !== null && read && !blocked && status?.state === "idle" && free > 0;
  const move = useQuery({
    queryKey: [...keys.coinsAll(walletId), "registrationMove", free],
    enabled: canMove,
    placeholderData: (last, previous) => previous?.queryKey[1] === walletId ? last : undefined,
    queryFn: async () => {
      const [plan, limits] = await Promise.all([b.mixedCoinsSweepPlan(walletId, "wallet"), b.coinjoinLimits()]);
      const received = plan.chunks.reduce((n, c) => limits.denominations.includes(c.amount) ? n : n + c.amount, 0);
      return Math.max(0, received - plan.chunks.length * COIN_FEE_DUFFS);
    },
  });
  if (offered === null || !read || (canMove && move.isPending)) return undefined;
  const arriving = arrivingDuffs(coins);
  if (mixed) {
    const moveDuffs = canMove && move.isSuccess ? move.data : 0;
    const locked = holds.filter((c) => !c.reserved).reduce((n, c) => n + c.amount, 0);
    const reserved = holds.filter((c) => c.reserved).reduce((n, c) => n + c.amount, 0);
    const duffs = arriving + locked + reserved;
    const text = coreGapText({ confirming: arriving, locked, reserved, coinjoin: 0, denominated: 0, unavailable: 0 }, amount);
    return { arriving, mixed, moveDuffs, held: text ? { duffs, text, blocked } : null };
  }
  const all = apart > 0 ? [...parts, { text: inCoinJoinText(amount(apart)) }] : parts;
  const duffs = apart + (gap ? Object.values(gap).reduce((n, part) => n + part, 0) : 0);
  return {
    arriving,
    held: all.length > 0 ? { duffs, text: all.map((p) => p.text).join(t("home.core.separator")) } : null,
  };
}

function useGap(walletId: string, network: NetworkInfo, offered: number | null | undefined, source: "send" | "assetLock" | "join") {
  const balanceRead = useBalance(walletId);
  const hero = useHeroSync(walletId);
  const statusRead = useCoinJoinStatus(walletId);
  const coinsRead = useUtxos(walletId, source !== "join" || offered !== null);
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const balance = balanceRead.data;
  const status = statusRead.data;
  const coins = coinsRead.data;
  const read = balanceRead.isFetched && statusRead.isFetched && coinsRead.isFetched;
  // As Overview draws it, its sync reading included (a scan in progress shows Dash whole).
  const home = balance ? homeBalance(balance, "absent", "absent", status, hero, 0, shown.phone).pools.core : null;
  // Short amounts, as Home's own "0.20 pending": a phone's without the unit, a window's with it. In a
  // sentence on Join a phone's has it too.
  const amount = (d: number) => (discreet ? shown.masked() : shown.phone && source !== "join" ? shown.brief(d) : `${shown.brief(d)} ${shown.name}`);
  const money = coinJoinMoney(status, shown.phone);
  const excludesDenominationsInHome = source !== "send" && shown.phone && status?.state === "idle";
  const gap = coreGap(home, offered, { balance, coins, coinjoin: money, excludesDenominationsInHome });
  return { gap, parts: coreGapParts(gap, amount), apart: money && !money.inHomeDash ? money.duffs : 0, status, amount, coins, read };
}

/** The same, as one line ("0.20 pending · 2.22 in CoinJoin"). */
export function useCoreGapText(walletId: string, network: NetworkInfo, offered: number | null | undefined): string | null {
  const parts = useCoreGap(walletId, network, offered);
  return parts ? parts.map((p) => p.text).join(t("home.core.separator")) : null;
}
