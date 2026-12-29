// "Mix an amount": an internal move from the Dash wallet (Core) to
// Mixing for an amount the user enters. It sets the network's CoinJoin
// target balance to cover the fully mixed balance, unfinished mixable
// denominations and the entered amount, then starts the mixer if it is off. With the mixer off the
// target is set to that cover even when a higher one is stored, so the
// move mixes the amount and not the whole wallet; only a running mix
// keeps a higher target, whose earmark Mixing already counts. The
// target is one setting for every wallet on the network: while
// another wallet mixes, a move that would change it is refused. The
// amount shows as Mixing until its coins are fully mixed, then as
// Mixed (format/homeBalance.ts). The bounds are the settings check's
// (model.ts `checkSettings`: the target is a whole number of Dash in
// the engine's range), plus the spendable Core balance the mixer can
// fund from and the mixer's minimum balance; each refusal says plainly,
// before anything starts, what the mixer cannot take.

import { hasCode, type Backend } from "../api/backend";
import type { Balances, CoinJoinLimits, CoinJoinSettings, CoinJoinStatus, DisplayUnit } from "../api/generated/types";
import { corePools } from "../format/homeBalance";
import { pendingShortfall } from "../format/spendable";
import { t } from "../i18n";
import { Model } from "../onboarding/model";
import { actionFailureText, settingsFailureText } from "./model";

export type MixAmountApi = Pick<Backend, "coinjoinSettings" | "setCoinjoinSettings" | "coinjoinLimits" | "coinjoinStatus" | "setMixingTarget" | "startMixing" | "listWallets">;

/** When a phone's Mix last turned CoinJoin on to start: the phone's guard (`usePhoneMixingGuard`) leaves a
 * CoinJoin that is on with nothing running alone for a moment after, while that start reaches the engine. */
let phoneStartAt = Number.NEGATIVE_INFINITY;
export const phoneStartedAt = () => phoneStartAt;

const DUFFS_PER_DASH = 100_000_000;

export interface MixAmountPlan {
  /** The target balance to set (whole Dash): the cover, or a running mix's higher one. */
  targetDash: number;
  /** Fully mixed plus unfinished mixable denominations plus the entered amount, in duffs. */
  coverDuffs: number;
  /** Upper bound on the amount moved from Core when creating denominations and collateral. */
  maxCoreDuffs: number;
}

/** Core as Home shows it, the figure an entered amount is bounded by: `null` until the balance,
 * the status and the plain spendable read are all in, so a missing read never overstates it. */
export function mixCore(balance: Balances | null | undefined, status: CoinJoinStatus | undefined, plainSpendable: number | undefined): number | null {
  return balance && status && plainSpendable !== undefined ? corePools(balance, status, plainSpendable).core : null;
}

/** The plain funds a running target already sets aside: Home counts them as Mixing, not Core. */
function plainEarmark(status: CoinJoinStatus): number {
  const poolRest = Math.max(0, status.balances.poolBalance - status.balances.mixedBalance);
  return status.state === "mixing" ? Math.max(0, status.balances.mixingBalance - poolRest) : 0;
}

/** Of `coreDuffs`, what the mixer can fund from: plain coins it can denominate, less what a running
 * target already sets aside. Dust, collateral-sized coins and coins it cannot use stay out. */
export function mixableCore(coreDuffs: number, status: CoinJoinStatus): number {
  return Math.max(0, Math.min(coreDuffs, status.balances.plainMixable - plainEarmark(status)));
}

function targetRoom(status: CoinJoinStatus, targetDash: number): number {
  const { fullyMixed, mixableUnfinished } = status.balances;
  return Math.max(0, targetDash * DUFFS_PER_DASH - fullyMixed - mixableUnfinished - plainEarmark(status));
}

function mixingTargetCap(settings: CoinJoinSettings, limits: CoinJoinLimits, othersMixing: boolean): number {
  return othersMixing ? Math.min(settings.targetAmountDash, limits.maxAmountDash) : limits.maxAmountDash;
}

/** The most an amount can be: whole Dash, as the target is. */
export function mixAmountMax(coreDuffs: number, status: CoinJoinStatus, settings: CoinJoinSettings, limits: CoinJoinLimits, othersMixing: boolean): number {
  const most = Math.min(mixableCore(coreDuffs, status), targetRoom(status, mixingTargetCap(settings, limits, othersMixing)));
  return Math.floor(most / DUFFS_PER_DASH) * DUFFS_PER_DASH;
}

/** The entered amount checked plainly before the move starts. `othersMixing`: another wallet on
 * the network mixes, so the shared target must not change. */
export function mixAmountCheck(
  amountDuffs: number,
  coreDuffs: number,
  status: CoinJoinStatus,
  settings: CoinJoinSettings,
  limits: CoinJoinLimits,
  fmt: (duffs: number) => string,
  othersMixing = false,
  pending = 0,
): { ok: MixAmountPlan } | { text: string } {
  if (status.unavailable?.kind === "disabled") return { text: t("coinjoin.disabled") };
  if (status.unavailable?.kind === "watchOnly") return { text: t("coinjoin.watchOnly") };
  if (status.state === "stopping") return { text: t("coinjoin.mixAmount.stopping") };
  const usable = mixableCore(coreDuffs, status);
  // The target is whole Dash, at least `minAmountDash`: an amount that is not whole, or a cover under
  // that floor, makes the engine round the target up past what was typed, so it is refused. Fully
  // mixed and unfinished coins already in CoinJoin count toward the cover (their fraction may still
  // round the target up by less than one Dash).
  const wholeDown = (duffs: number) => Math.floor(duffs / DUFFS_PER_DASH) * DUFFS_PER_DASH;
  const wholeUp = (duffs: number) => Math.ceil(duffs / DUFFS_PER_DASH) * DUFFS_PER_DASH;
  const stock = status.balances.fullyMixed + status.balances.mixableUnfinished;
  const earmark = plainEarmark(status);
  const minimum = wholeUp(Math.max(limits.minMixingBalance, limits.minAmountDash * DUFFS_PER_DASH - stock - earmark));
  if (usable <= 0 && pending <= 0) return { text: t("coinjoin.mixAmount.noCore") };
  if (amountDuffs % DUFFS_PER_DASH !== 0) {
    const most = wholeDown(usable);
    const near = most >= minimum ? Math.min(Math.max(wholeUp(amountDuffs), minimum), most) : minimum;
    return { text: t("coinjoin.mixAmount.wholeDash", { amount: fmt(near) }) };
  }
  if (pending > 0 && amountDuffs >= minimum && amountDuffs <= targetRoom(status, mixingTargetCap(settings, limits, othersMixing))) {
    const confirming = pendingShortfall(amountDuffs, usable, pending, fmt);
    if (confirming) return { text: confirming };
  }
  if (usable <= 0) return { text: t("coinjoin.mixAmount.noCore") };
  if (amountDuffs < minimum) return { text: t("coinjoin.mixAmount.belowMinimum", { amount: fmt(minimum) }) };
  if (amountDuffs > usable) return { text: t("coinjoin.mixAmount.aboveCore", { amount: fmt(wholeDown(usable) >= minimum ? wholeDown(usable) : usable) }) };
  const coverDuffs = stock + earmark + amountDuffs;
  const coverDash = Math.ceil(coverDuffs / DUFFS_PER_DASH);
  if (coverDash > limits.maxAmountDash) {
    return { text: t("coinjoin.mixAmount.aboveMaximum", { amount: fmt(wholeDown(targetRoom(status, limits.maxAmountDash))) }) };
  }
  const fitted = Math.max(limits.minAmountDash, coverDash);
  const targetDash = status.state === "mixing" ? Math.max(settings.targetAmountDash, fitted) : fitted;
  if (othersMixing && targetDash !== settings.targetAmountDash) return { text: t("coinjoin.mixAmount.otherWalletMixing", { target: fmt(settings.targetAmountDash * DUFFS_PER_DASH) }) };
  const toDenominate = targetDash * DUFFS_PER_DASH - stock;
  const largestDenomination = Math.max(...limits.denominations);
  const maxCoreDuffs = Math.min(coreDuffs, toDenominate + largestDenomination + limits.maxCollateralAmount);
  return { ok: { targetDash, coverDuffs, maxCoreDuffs } };
}

/** Whether another open wallet on the network mixes (the target is shared by them all). */
export async function otherWalletsMixing(api: Pick<Backend, "listWallets" | "coinjoinStatus">, walletId: string): Promise<boolean> {
  const others = (await api.listWallets()).filter((w) => w.walletId !== walletId && !w.watchOnly);
  const states = await Promise.all(others.map((w) => api.coinjoinStatus(w.walletId)));
  return states.some((s) => s.state !== "idle");
}

export const MIX_AMOUNT_COPY = {
  get title() {
    return t("coinjoin.mixAmount.title");
  },
  get introTransfer() {
    return t("coinjoin.mixAmount.introTransfer");
  },
  get start() {
    return t("coinjoin.mixAmount.start");
  },
  get started() {
    return t("coinjoin.mixAmount.started");
  },
  get mix() {
    return t("coinjoin.mixAmount.mix");
  },
  mixAmount: (amount: string) => t("coinjoin.mixAmount.mixAmount", { amount }),
  mixUpTo: (amount: string) => t("coinjoin.mixAmount.mixUpTo", { amount }),
  targetLine: (target: string) => t("coinjoin.mixAmount.targetLine", { target }),
  maxCore: (amount: string) => t("coinjoin.mixAmount.maxCore", { amount }),
  /** Transfer ▸ To Mixing at rest on a phone: the most its form takes (Start needs an amount there). */
  restUpTo: (amount: string) => t("coinjoin.mixAmount.restUpTo", { amount }),
  /** A phone's line for a plan: its target (not the amount typed), then the most it may move. */
  phoneLine: (plan: Pick<MixAmountPlan, "targetDash" | "maxCoreDuffs">, figure: (duffs: number) => string) =>
    `${t("coinjoin.mixAmount.phoneTarget", { target: figure(plan.targetDash * DUFFS_PER_DASH) })} ${t("coinjoin.mixAmount.phoneMoves", { amount: figure(plan.maxCoreDuffs) })}`,
};

/** The widest figures a phone's Mix line is sized for before anything is read, per display unit: the
 * most integer digits of Dash for which the line, at its widest figures (every digit an 8, the cap
 * with eight decimals), still takes as many lines as an ordinary wallet's does, at 360 and 390 wide,
 * text size 1 and 1.3 (measured). DASH: 2 digits (88 Dash); mDASH: 3 (888 Dash); μDASH: 1 (8 Dash);
 * duffs: 3 (888 Dash). A wallet above its bound sees the line's cell grow by one line once, on a cold
 * first read; once its balance is cached the real sentence is there from the first frame. */
const WIDEST_DIGITS: Record<DisplayUnit, number> = { dash: 2, milliDash: 3, microDash: 1, duffs: 3 };
export function mixLineWidest(unit: DisplayUnit): Pick<MixAmountPlan, "targetDash" | "maxCoreDuffs"> {
  const targetDash = Number("8".repeat(WIDEST_DIGITS[unit]));
  return { targetDash, maxCoreDuffs: targetDash * DUFFS_PER_DASH + 88_888_888 };
}

/** One wallet's mix-an-amount move in one place: the typed amount, and Start mixing. */
export class MixAmountFlow extends Model {
  text = "";
  busy = false;
  problem: string | null = null;
  started = false;
  /** The text Max last filled: discreet mode masks it while the field still holds it. */
  maxText: string | null = null;
  /** The text the form's check last accepted (it has a plan), `null` while it refuses or has not checked: Transfer's
   * To says what arrives only for it. */
  accepted: string | null = null;
  /** Bumped by `reset`: a start still running when the form was left says nothing there. */
  private generation = 0;

  constructor(
    private readonly api: MixAmountApi,
    private readonly walletId: string,
  ) {
    super();
  }

  setText(text: string, fromMax = false) {
    this.text = text;
    this.maxText = fromMax ? text : null;
    this.problem = null;
    this.started = false;
    this.changed();
  }

  /** The form's check accepts `text` (or, `null`, no text). */
  accept(text: string | null) {
    if (this.accepted === text) return;
    this.accepted = text;
    this.changed();
  }

  /** A fresh form: the amount, its line and the last start's result are gone. */
  reset() {
    this.generation += 1;
    this.text = "";
    this.maxText = null;
    this.accepted = null;
    this.problem = null;
    this.started = false;
    this.changed();
  }

  /** Sets the target to cover `amountDuffs` and starts the mixer if it is off. `true` once mixing
   * runs and the form was not reset meanwhile; the amount is cleared then, so another start needs a
   * fresh entry. A failed start puts the target back.
   *
   * `turnOn` (a phone's one control, where CoinJoin is off until this press): the target is set first, then
   * CoinJoin is turned on, then the mixer starts; if the start fails or is refused, CoinJoin goes back off
   * (when this press turned it on) and the target back, so a failed press leaves nothing on. */
  async start(amountDuffs: number, coreDuffs: number, fmt: (duffs: number) => string, turnOn = false): Promise<boolean> {
    if (this.busy || this.text.trim() === "") return false;
    const generation = this.generation;
    const here = () => generation === this.generation;
    this.busy = true;
    this.problem = null;
    this.started = false;
    this.changed();
    try {
      const [settings, limits, status, othersMixing] = await Promise.all([
        this.api.coinjoinSettings(),
        this.api.coinjoinLimits(),
        this.api.coinjoinStatus(this.walletId),
        otherWalletsMixing(this.api, this.walletId),
      ]);
      // Off, a phone's press checks the amount as if on: it turns CoinJoin on itself.
      const turnsOn = turnOn && !settings.enabled;
      const checked = turnsOn && status.unavailable?.kind === "disabled" ? { ...status, unavailable: null } : status;
      const check = mixAmountCheck(amountDuffs, coreDuffs, checked, settings, limits, fmt, othersMixing);
      if (!("ok" in check)) {
        if (here()) this.problem = check.text;
        return false;
      }
      const target = check.ok.targetDash;
      if (target !== settings.targetAmountDash) {
        try {
          await this.api.setMixingTarget(this.walletId, target);
        } catch (e) {
          if (here()) this.problem = hasCode(e, "coinjoin.mixing_active") ? t("coinjoin.mixAmount.otherWalletMixing", { target: fmt(settings.targetAmountDash * DUFFS_PER_DASH) }) : settingsFailureText(e);
          return false;
        }
      }
      const putBack = async () => {
        if (turnsOn) await turnOff(this.api);
        return target === settings.targetAmountDash || (await restore(this.api, this.walletId, target, settings.targetAmountDash));
      };
      if (turnsOn) {
        phoneStartAt = Date.now();
        try {
          // A fresh read: the target just set stays.
          await this.api.setCoinjoinSettings({ ...(await this.api.coinjoinSettings()), enabled: true });
        } catch (e) {
          await putBack();
          if (here()) this.problem = settingsFailureText(e);
          return false;
        }
      }
      if (status.state === "idle") {
        try {
          await this.api.startMixing(this.walletId);
        } catch (e) {
          const restored = await putBack();
          const text = actionFailureText(e, fmt);
          if (here()) this.problem = restored ? text : `${text} ${t("coinjoin.mixAmount.targetKept", { target: fmt(target * DUFFS_PER_DASH) })}`;
          return false;
        }
      }
      if (!here()) return false;
      this.text = "";
      this.maxText = null;
      this.started = true;
      return true;
    } catch (e) {
      if (here()) this.problem = actionFailureText(e, fmt);
      return false;
    } finally {
      this.busy = false;
      this.changed();
    }
  }
}

/** Where the form is: Transfer's Dash wallet → Mixing, or the CoinJoin page. Each keeps its own amount. */
export type MixAmountPlace = "transfer" | "coinjoin";

/** Turns CoinJoin off again after a phone press that turned it on and could not start, best effort: a fresh
 * read, so the target and every other value stay as they are. */
async function turnOff(api: MixAmountApi): Promise<void> {
  try {
    const now = await api.coinjoinSettings();
    if (now.enabled) await api.setCoinjoinSettings({ ...now, enabled: false });
  } catch {
    // The phone's guard turns an idle CoinJoin off at its next read.
  }
}

/** Puts the target back to `before` when a fresh read still finds `set`, under the engine's check
 * for other wallets' mixing; `true` once it is back. */
async function restore(api: MixAmountApi, walletId: string, set: number, before: number): Promise<boolean> {
  try {
    const now = await api.coinjoinSettings();
    if (now.targetAmountDash === set) await api.setMixingTarget(walletId, before);
    return true;
  } catch {
    return false;
  }
}

const flows = new Map<string, MixAmountFlow>();

export function mixAmountFor(api: MixAmountApi, walletId: string, place: MixAmountPlace): MixAmountFlow {
  const key = `${place}:${walletId}`;
  let flow = flows.get(key);
  if (!flow) {
    flow = new MixAmountFlow(api, walletId);
    flows.set(key, flow);
  }
  return flow;
}

/** Tests: forget every flow (a fresh app). */
export function resetMixAmounts() {
  flows.clear();
}
