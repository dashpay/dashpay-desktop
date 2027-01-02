// Wherever a balance offered for spending from the Dash wallet is lower than Home's Dash figure, the
// difference is named under it in Home's own amounts ("0.20 pending · 2.22 in CoinJoin"), so the two
// figures never disagree unexplained. Home's figure is drawn as Overview draws it.

import { useQuery } from "@tanstack/react-query";
import type { NetworkInfo, Utxo } from "../api/generated/types";
import { keys, useBackend, useBalance, useHeroSync, useUtxos } from "../api/queries";
import { useUi } from "../app/ui";
import { useCoinJoinStatus } from "../coinjoin/queries";
import { useDisplay } from "../format/display";
import { homeBalance, homeCoreExcludedPending } from "../format/homeBalance";
import { arrivingCoins, arrivingDuffs, coreGap, coreGapParts, coreGapText, showsAmount, type CoreGapPart } from "../format/spendable";
import { COIN_FEE_DUFFS, type DashElsewhere } from "../dashpay/status";
import { coinJoinMoney, inCoinJoinText } from "./coinJoinMoney";
import { t } from "../i18n";

/** What Home says is held in the Dash wallet; `null` while the balance is unread. */
export function useCoreHeld(walletId: string): number | null {
  const balance = useBalance(walletId).data;
  return balance ? homeCoreExcludedPending(balance) : null;
}

/** `duffs` as Home says it ("0.75 held"), or `null` where there is nothing to say. */
export function heldText(duffs: number, format: (duffs: number) => string): string | null {
  const amount = duffs > 0 ? format(duffs) : "";
  return amount !== "" && showsAmount(amount) ? t("home.core.pendingExcluded", { amount }) : null;
}

/** What a coin of the Dash wallet adds to a funding, whose lock pays to take it. */
const paysIn = (coin: Utxo) => Math.max(0, coin.amount - COIN_FEE_DUFFS);

/** What of Home's Dash figure `offered` leaves out, in parts (`coreGapParts`), and what Home says is held beside
 * it; `null` hides it (unread, or not this source). The CoinJoin part is `coinJoinMoney`'s figure, with its action beside it where the screen offers it. */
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
  const mixed = free > 0 || coins?.some((c) => (c.coinjoinAccount || c.coinjoinDenominated) && c.excluded === null && !c.dustLocked);
  const canPlan = offered !== null && read && status?.state === "idle" && status.balances.coinjoinMovable > 0;
  const move = useQuery({
    queryKey: [...keys.coinsAll(walletId), "registrationMove", free],
    enabled: canPlan,
    placeholderData: (last, previous) => previous?.queryKey[1] === walletId ? last : undefined,
    queryFn: async () => {
      const [plan, limits] = await Promise.all([b.mixedCoinsSweepPlan(walletId, "wallet"), b.coinjoinLimits()]);
      const received = plan.chunks.reduce((n, c) => limits.denominations.includes(c.amount) ? n : n + c.amount, 0);
      return Math.max(0, received - plan.chunks.length * COIN_FEE_DUFFS);
    },
  });
  if (offered === null || !read || (canPlan && move.isPending)) return undefined;
  const arriving = arrivingDuffs(coins);
  // What a wallet without a coin to spend is quoted has the fee of its first one.
  const paid = (duffs: number) => duffs + (duffs > 0 && offered === 0 ? COIN_FEE_DUFFS : 0);
  if (mixed) {
    let locked = 0;
    let reserved = 0;
    let duffs = arrivingCoins(coins).reduce((n, c) => n + paysIn(c), status?.balances.coinjoinArrives ?? 0);
    let confirming = arriving;
    let blocked = false;
    for (const coin of coins ?? []) {
      if (coin.excluded !== null || coin.dustLocked) continue;
      if (coin.reserved || coin.userLocked) {
        // A hold on even a small ordinary coin blocks the asset-lock builder.
        if (!coin.coinjoinAccount) blocked = true;
        if (!coin.coinjoinAccount && !coin.coinjoinDenominated) duffs += paysIn(coin);
        if (coin.reserved) reserved += coin.amount;
        else locked += coin.amount;
      } else if (coin.coinjoinAccount && coin.confirmations === 0 && !coin.pendingUnproven) {
        confirming += coin.amount;
      }
    }
    const planned = canPlan && move.isSuccess;
    const moveDuffs = planned && !blocked ? move.data : 0;
    const coinjoin = planned ? 0 : free;
    const text = coreGapText({ confirming, locked, reserved, coinjoin, denominated: 0, unavailable: 0 }, amount);
    return { arriving, mixed, moveDuffs, held: text ? { duffs: paid(duffs), text } : null };
  }
  const all = apart > 0 ? [...parts, { text: inCoinJoinText(amount(apart)) }] : parts;
  const waiting = (coins ?? []).filter((c) => c.excluded === null && !c.dustLocked && (c.reserved || c.userLocked || (c.confirmations === 0 && !c.instantLocked)));
  const duffs = Math.max(0, apart + (gap ? Object.values(gap).reduce((n, part) => n + part, 0) : 0) - waiting.length * COIN_FEE_DUFFS);
  return {
    arriving,
    held: all.length > 0 ? { duffs: paid(duffs), text: all.map((p) => p.text).join(t("home.core.separator")) } : null,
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
  const coinjoinInHome = shown.phone && status?.state === "idle";
  const excludesDenominationsInHome = source !== "send" && coinjoinInHome;
  const gap = coreGap(home, offered, { balance, coins, coinjoin: money, excludesDenominationsInHome, coinjoinInHome });
  const parts = coreGapParts(gap, amount);
  // Join weighs the parts against a cost (`DashElsewhere.held`): only what Home's figure holds.
  const held = balance && typeof offered === "number" && source !== "join" ? heldText(homeCoreExcludedPending(balance), amount) : null;
  // In Home's order: what is pending, then what is held.
  if (held) parts.splice(parts[0]?.kind === "confirming" ? 1 : 0, 0, { kind: "held", text: held });
  return { gap, parts, apart: money && !money.inHomeDash ? money.duffs : 0, status, amount, coins, read };
}

/** The same, as one line ("0.20 pending · 2.22 in CoinJoin"). */
export function useCoreGapText(walletId: string, network: NetworkInfo, offered: number | null | undefined): string | null {
  const parts = useCoreGap(walletId, network, offered);
  return parts ? parts.map((p) => p.text).join(t("home.core.separator")) : null;
}
