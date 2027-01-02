import type { Balances, Utxo } from "../api/generated/types";
import { inCoinJoinText, type CoinJoinMoney } from "../payments/coinJoinMoney";
import { t } from "../i18n";

const COIN = 100_000_000;
/** Blocks before a coinbase output may be spent (key-wallet `is_mature`). */
const COINBASE_MATURITY = 100;

export function pendingCoreDuffs(balance: Balances | null | undefined): number {
  return balance ? Math.max(0, balance.unconfirmed - Math.max(0, balance.restoreHeld)) : 0;
}

/** What an asset lock can spend of `coins` once it confirms: Dash someone sent and the wallet's own
 * change alike, but no CoinJoin denomination and nothing locked, reserved or held back. */
export const arrivingDuffs = (coins: readonly Utxo[] | null | undefined): number => arrivingCoins(coins).reduce((n, c) => n + c.amount, 0);

/** The coins of `arrivingDuffs`. */
export function arrivingCoins(coins: readonly Utxo[] | null | undefined): Utxo[] {
  const arrives = (c: Utxo) =>
    c.confirmations === 0 && !c.instantLocked && !c.coinjoinAccount && !c.coinjoinDenominated && !c.userLocked && !c.reserved && !c.pendingUnproven && c.excluded === null;
  return (coins ?? []).filter(arrives);
}

export function pendingShortfall(needed: number, spendable: number, pending: number, format: (duffs: number) => string): string | null {
  return needed > spendable && needed <= spendable + pending
    ? t("common.fundsConfirming", { amount: format(pending) })
    : null;
}

/** Why a balance offered for spending is lower than Home's Dash figure, named where that money is: still
 * confirming (Home counts it as pending: an exact part), or in CoinJoin (`payments/coinJoinMoney`: the CoinJoin
 * account's coins, part of Home's Dash on a phone while the mixer is idle). The CoinJoin part is always that one
 * full figure, the same on every screen, said when the offer is lower than Home's Dash beyond what is confirming:
 * a pointer to where the money is (and its action), not a subtraction, since an offer may spend part of it itself
 * (a payment takes the CoinJoin account's denominations while mixing is idle) and then just holds that part.
 * Coins a prepared payment reserves, and coins locked in coin control, are said only when they would show in the
 * figure's own last digit (0.01 from one coin, 0.0001 below). What no named part accounts for, beyond the CoinJoin
 * figure (which may be why), is said as not available now, from the same threshold up: the two figures never
 * differ with nothing said. `null` when nothing is said or a figure is unread. */
export type CoreGap = { confirming: number; coinjoin: number; denominated: number; reserved: number; locked: number; unavailable: number };

export function coreGap(
  home: number | null | undefined,
  offered: number | null | undefined,
  i: {
    balance: Balances | null | undefined;
    coins: readonly Utxo[] | null | undefined;
    coinjoin: CoinJoinMoney | null | undefined;
    excludesDenominationsInHome?: boolean;
    /** Home's Dash holds what CoinJoin has: a phone, the mixer idle. */
    coinjoinInHome?: boolean;
  },
): CoreGap | null {
  if (typeof home !== "number" || typeof offered !== "number" || !i.balance) return null;
  // Home's figure has no coin that is kept out of every balance or that a store restore holds: it says those as held.
  const counted = (c: Utxo) => c.excluded === null && !c.pendingUnproven;
  const held = (c: Utxo) => (c.confirmations > 0 || c.instantLocked) && !(c.isCoinbase && c.confirmations < COINBASE_MATURITY) && counted(c);
  let rest = home - offered;
  if (rest <= 0) return null;
  const take = (n: number) => {
    const part = Math.max(0, Math.min(rest, n));
    rest -= part;
    return part;
  };
  // Said when it would show in the last digit of the figure it sits under.
  const shows = (n: number) => n >= (offered >= COIN ? COIN / 100 : COIN / 10_000);
  const sum = (keep: (c: Utxo) => boolean) => (i.coins ?? []).filter(keep).reduce((n, c) => n + c.amount, 0);
  const confirming = take(pendingCoreDuffs(i.balance));
  // A pointer, not a subtraction: it takes nothing from what a reserve or a lock may explain.
  const coinjoin = rest > 0 && i.coinjoin?.inHomeDash ? i.coinjoin.duffs : 0;
  // One on the CoinJoin account that mixing holds is in that figure already; any other there is said as not available.
  // The engine lists a coin that is not counted as reserved too.
  const reservedCoins = sum((c) => c.reserved && counted(c) && !c.userLocked && !c.coinjoinDenominated && !(coinjoin > 0 && c.coinjoinAccount));
  const reserved = shows(reservedCoins) ? take(reservedCoins) : 0;
  // Locked coins Home's figure holds: settled (not pending), mature, not kept out of every balance. A masternode
  // collateral is locked too, but in the wallet's own lock bucket (`balance.locked`), outside Home's figure. Any doubt
  // under-counts: the rest is then said as not available now, never as locked.
  const userLocked = sum((c) => c.userLocked && !c.dustLocked && !c.reserved && !c.coinjoinDenominated && held(c));
  const lockedCoins = Math.max(0, userLocked - Math.max(0, i.balance.locked));
  const locked = shows(lockedCoins) ? take(lockedCoins) : 0;
  const denominatedCoins = i.excludesDenominationsInHome ? sum((c) => c.coinjoinDenominated && !c.coinjoinAccount && !c.dustLocked && held(c)) : 0;
  const denominated = shows(denominatedCoins) ? take(denominatedCoins) : 0;
  // A reserve or lock too small to say still accounts for its share.
  // What dust protection keeps out is said nowhere: neither as locked nor as not available. CoinJoin's figure never
  // has it; Home's Dash has it with the rest of CoinJoin, or not.
  const dust = sum((c) => c.dustLocked && (!!i.coinjoinInHome || !(c.coinjoinAccount || c.coinjoinDenominated)) && held(c));
  const unaccounted = rest - dust - coinjoin - (denominated ? 0 : denominatedCoins) - (reserved ? 0 : reservedCoins) - (locked ? 0 : lockedCoins);
  const unavailable = shows(unaccounted) ? unaccounted : 0;
  return confirming + coinjoin + denominated + reserved + locked + unavailable > 0 ? { confirming, coinjoin, denominated, reserved, locked, unavailable } : null;
}

/** `held`: what Home says is held, beside its figure rather than in it (`homeCoreExcludedPending`). */
export type CoreGapPart = { kind: keyof CoreGap | "held"; text: string };

/** Whether an amount is said: one too small for its digits ("0.00") is not; a masked one (discreet) is. */
export const showsAmount = (text: string): boolean => !/\d/.test(text) || /[1-9]/.test(text);

/** The gap's parts in the fewest words, each with what it is: "0.20 pending", "2.22 in CoinJoin". */
export function coreGapParts(gap: CoreGap | null, format: (duffs: number) => string): CoreGapPart[] {
  if (!gap) return [];
  const words: Record<keyof CoreGap, (amount: string) => string> = {
    // Home's word for it: what is still confirming is pending, on every screen.
    confirming: (amount) => t("home.core.pending", { amount }),
    coinjoin: inCoinJoinText,
    denominated: (amount) => t("home.core.gap.denominated", { amount }),
    reserved: (amount) => t("home.core.gap.reserved", { amount }),
    locked: (amount) => t("home.core.gap.locked", { amount }),
    unavailable: (amount) => t("home.core.gap.unavailable", { amount }),
  };
  return (["confirming", "coinjoin", "denominated", "reserved", "locked", "unavailable"] as const)
    .filter((k) => gap[k] > 0)
    .map((k) => [k, format(gap[k])] as const)
    .filter(([, s]) => showsAmount(s))
    .map(([kind, s]) => ({ kind, text: words[kind](s) }));
}

/** The gap as one line: "0.20 pending · 2.22 in CoinJoin". */
export function coreGapText(gap: CoreGap | null, format: (duffs: number) => string): string | null {
  const parts = coreGapParts(gap, format);
  return parts.length > 0 ? parts.map((p) => p.text).join(t("home.core.separator")) : null;
}
