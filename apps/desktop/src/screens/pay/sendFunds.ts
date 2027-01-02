// Which balance pays on Send. The user picks one, and that one alone pays; or leaves it to the wallet ("auto"):
// Shielded where it pays all of it, else the Dash wallet, else both, with only what is missing moved from Shielded.
//
// Shielded pays a Dash address in one of two ways. A payment that is nothing but one address and an amount is the
// engine's two-step payment (sendRouteFlow.ts): its record outlives a lock, a quit and a restart, and the engine
// itself sends the second step, once. One that carries more (several recipients, a note, a username's published
// address, another of the app's wallets, or both balances' Dash), which that record can't hold, moves its Dash and is
// then signed here (payFunds.ts): cut short, it is not sent, and says so and where its Dash is. A contact and a
// Shielded address are paid from Shielded directly.

import { useEffect, useState } from "react";

import { isAppError, type Backend } from "../../api/backend";
import type { OutPoint } from "../../api/generated/types";
import { creditsToDuffs, creditsToDuffsUp, SHIELDED_CODES } from "../../api/pending";
import { useShieldedStatus, useWalletScanned } from "../../api/queries";
import { spendsUnread } from "../../dashpay/tips";
import type { CoreGapPart } from "../../format/spendable";
import { t } from "../../i18n";
import { isCode } from "../../shielded/flow";
import { lacksAmount } from "../../shielded/lessFee";
import { spendsFrom } from "../giftCards/funding";
import type { PaySource } from "./fromBalance";
import type { ShieldedComing } from "./shieldedComes";

/** `auto`: left to the wallet. */
export type SendChoice = PaySource | "auto";

/** A first status that takes longer is behind the first scan of a restored wallet, which can run for long. */
const STATUS_WAIT_MS = 3_000;

/** Whether Shielded can pay now, so that a payment nobody chose a balance for is left to the wallet; `undefined` while
 * that is being read: nothing is shown or reviewed as another balance's meanwhile. Not where it is off, empty or still
 * scanned, or before the wallet's own first scan is done, or when no answer comes, unless `patient`. The first look at a
 * balance this device used is waited for. */
export function useShieldedPays(walletId: string, wanted: boolean, coming: ShieldedComing | undefined, patient = false, direct = false): boolean | undefined {
  const status = useShieldedStatus(walletId, false, wanted);
  const scanned = useWalletScanned(walletId, wanted);
  const waits = wanted && status.data === undefined && !status.isError;
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!waits) return setLate(false);
    const timer = setTimeout(() => setLate(true), STATUS_WAIT_MS);
    return () => clearTimeout(timer);
  }, [waits, walletId]);
  if (!wanted) return false;
  if (coming === undefined || coming.start) return undefined;
  if (status.data === undefined) return status.isError || (late && !patient) ? false : undefined;
  if (patient && status.data !== null && spendsUnread(status.data)) return undefined;
  if (!spendsFrom(status.data)) return false;
  // Empty until its change is back: the payment itself waits for that (payFunds.ts).
  if (creditsToDuffs(status.data.balance) === 0 && coming.back === 0) return false;
  return direct || scanned;
}

/** How Shielded pays without a payment signed here; `null` where it doesn't. */
export type DirectWay = "contact" | "route" | null;

/** `bare`: nothing but one address and an amount. */
export const directWay = (to: "contact" | "core", bare: boolean): DirectWay => (to === "contact" ? "contact" : bare ? "route" : null);

/** Who pays an entered amount: Shielded directly (`direct`: also while its quote is read), or the payment signed here
 * (`draft`), whose own estimate says which balances. `short`: Shielded holds less, or can't pay now, which takes no
 * quote. `refused`: the quote's answer for `asked` duffs, if it was none. */
export function payerOf(i: { way: DirectWay; choice: "auto" | "shielded"; short: boolean; refused: unknown; asked: number }): "direct" | "draft" {
  if (i.way === null || i.short) return "draft";
  // Picked, Shielded's refusal stands, unless it is only that one payment can't take so many notes, or those of two accounts.
  if (i.choice === "shielded") return isCode(i.refused, SHIELDED_CODES.tooManyNotes) || lacksAmount(i.refused, i.asked) ? "draft" : "direct";
  return i.refused != null ? "draft" : "direct";
}

/** Shielded refused for what it holds or carries, not for the network or an earlier payment. */
export const forItsBalance = (e: unknown): boolean =>
  [SHIELDED_CODES.insufficientFunds, SHIELDED_CODES.tooManyNotes, SHIELDED_CODES.belowMinimum, "credits.withdrawal_out_of_range"].some((c) => isCode(e, c));

/** What a refusal says `asked` duffs could have been at most: what it takes with its fee, less what is there. */
export function mostOf(e: unknown, asked: number): number | null {
  if (!isAppError(e)) return null;
  const d = e.data;
  const short = d?.kind === "credits" ? BigInt(d.needed) - BigInt(d.available) : d?.kind === "duffs" && d.needed !== null ? (BigInt(d.needed) - BigInt(d.available)) * 1000n : null;
  return short === null ? null : Math.max(0, asked - creditsToDuffsUp(short));
}

/** The most the Dash wallet, which can spend `own`, pays to the Shielded address `to`: its quote's refusal says what the
 * fees lack. `coins`: of these alone. */
export async function shieldPaymentMax(api: Pick<Backend, "shieldPaymentQuote">, walletId: string, to: string, own: number, coins: OutPoint[] | null = null): Promise<number> {
  for (let amount = own, round = 1; ; round++) {
    try {
      const { totalDuffs } = await api.shieldPaymentQuote(walletId, to, amount, coins);
      const excess = Math.max(0, totalDuffs - own);
      if (excess === 0 || round >= MAX_ROUNDS) return Math.max(0, amount - excess);
      amount -= excess;
    } catch (e) {
      const less = isCode(e, SHIELDED_CODES.fundingInsufficient) ? mostOf(e, amount) : null;
      if (less === null || less <= 0 || less >= amount || round >= MAX_ROUNDS) throw e;
      amount = less;
    }
  }
}
const MAX_ROUNDS = 5;

/** What is said of an amount no balance pays, alone or together: how much can go now, and where the rest is. */
export function mostText(most: string, elsewhere: readonly string[]): string {
  return elsewhere.length > 0 ? t("pay.funds.mostRest", { amount: most, rest: elsewhere.join(t("home.core.separator")) }) : t("pay.funds.most", { amount: most });
}

/** What is said in place of "The amount exceeds your balance." while part of the Dash wallet is held (one of `parts`) and
 * `asked` is more than can go now (`most`): how much can, and where the rest is, the `platform` balance last where more
 * than the Dash wallet was asked for it. `null`: what was said (`refused`) stays. */
export function heldShort(refused: string | null, { asked, most, parts, platform }: { asked: number; most: number | undefined; parts: readonly CoreGapPart[] | null; platform?: string | null }, format: (duffs: number) => string): string | null {
  if (!parts?.some((p) => p.kind === "held") || most === undefined || asked <= most || refused !== t("pay.error.exceedsBalance")) return null;
  return mostText(format(most), [...parts.map((p) => p.text), ...(platform ? [platform] : [])]);
}
