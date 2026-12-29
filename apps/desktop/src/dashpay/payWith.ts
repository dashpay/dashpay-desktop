// The registration's source step (C-funding F19, F16, F18), "Make your username private" as the
// iOS and Android wallets show it: the sources a new identity can be paid from, each with its
// balance and, when it cannot pay, the one reason; and the tip card shown instead while the
// Shielded balance cannot pay. The screen is screens/dashpay/Registration.tsx.

import { hasCode } from "../api/backend";
import type { RegistrationQuote, ShieldedReadiness } from "../api/generated/types";
import { creditsToDuffs, creditsToDuffsUp } from "../api/pending";
import type { ShieldedHold } from "../api/queries";
import { formatLocale, messageTable, t } from "../i18n";
import { JOIN_COPY, NOT_OFFERED, READINESS_FAILED, shieldedWaits, withTable, type Funds } from "./status";

export type PaySource = "core" | "platform" | "shielded";

/** The sources this build's engine can register from: Dash wallet, Shielded, and Platform (off on
 * mainnet by the engine's flag, which refuses its quote). */
export const LIVE_SOURCES: ReadonlySet<PaySource> = new Set<PaySource>(["core", "platform", "shielded"]);

const P = "dashpay.registration.privacy.tip";

export const PRIVACY_COPY = withTable(
  messageTable("dashpay.registration.privacy", ["title", "titleNoShielded", "shieldedNote", "coreNote", "platformNote", "advanced", "shieldFirst", "withoutPrivacy"]),
  {
    tip: {
      resting: (time: string) => ({ title: t(`${P}.restingTitle`), text: t(`${P}.resting`, { time }) }),
      pool: (notes: string, required: string) => ({ title: t(`${P}.poolTitle`), text: t(`${P}.pool`, { notes, required }) }),
      partly: (have: string, need: string, more: string) => ({ title: t(`${P}.partlyTitle`), text: t(`${P}.partly`, { have, need, more }) }),
      nothing: (need: string) => ({ title: t(`${P}.nothingTitle`), text: t(`${P}.nothing`, { need }) }),
      /** Discreet mode: the price alone, under the part-shielded title. */
      partlyDiscreet: (need: string) => ({ title: t(`${P}.partlyTitle`), text: t(`${P}.nothing`, { need }) }),
      wait: (text: string) => ({ title: t(`${P}.waitTitle`), text }),
    },
  },
);

export const PAY_WITH_COPY = withTable(
  messageTable("dashpay.registration.payWith", ["link", "title", "core", "platform", "shielded", "notOffered", "movePending", "unsettled", "held", "finish", "arriving", "syncing"]),
  {
    short: (amount: string) => t("dashpay.registration.payWith.short", { amount }),
    resting: (time: string) => t("dashpay.registration.payWith.resting", { time }),
    get unmixed() {
      return JOIN_COPY.shortfallMixed;
    },
  },
);

/** What the step reads. Duffs; `null` while unread. */
export interface PayWithInputs {
  identityOnly?: boolean;
  /** The Core quote: what the funding account can spend and what the registration takes. */
  core: Pick<RegistrationQuote, "availableDuffs" | "totalDuffs"> | null;
  /** Fully mixed funds that can be moved back to an own address before funding a username. */
  coreMixedDuffs?: number;
  platformDuffs: number | null;
  /** The Platform quote of a plain name: `undefined` while unread, else the quote or its refusal. */
  platform: { quote: RegistrationQuote } | { error: unknown } | undefined;
  shieldedDuffs: number | null;
  /** The Shielded quote's readiness (C4b-1). */
  readiness: ShieldedReadiness | null;
  /** The Shielded store stays closed this session, which is why its quote failed. */
  shieldedClosed?: boolean;
  /** What payments that may still go through hold of the Shielded balance. */
  shieldedHold?: ShieldedHold | null;
  /** Dash on its way into Shielded by itself (`useShieldedWait`). */
  shieldedArriving?: number | null;
  /** The same with the moves that wait for the user's Finish; `null` when none does. */
  shieldedToFinish?: number | null;
  /** Duffs with the unit. */
  amount: (duffs: number) => string;
  /** Unix seconds as a clock time. */
  clock: (secs: number) => string;
  /** Discreet mode: no balances. */
  discreet: boolean;
  live?: ReadonlySet<PaySource>;
}

export interface PaySourceRow {
  source: PaySource;
  label: string;
  /** The balance with its unit, `null` while unread or in discreet mode. */
  balance: string | null;
  /** Why this source cannot pay now; `null` when it can. */
  reason: string | null;
  /** What of Home's Dash figure the Dash wallet's balance here leaves out (payments/coreGap.ts). */
  detail?: string | null;
}

/** The first readiness check that fails, in the engine's order, as the step says it (F16). When a
 * `hold` is what blocks (the unsettled spend, or a balance its held notes would cover), the reason
 * says so and offers no "Try again": it lasts until the network shows the payment can no longer go
 * through. */
export function shieldedReason(
  readiness: ShieldedReadiness | null,
  amount: (duffs: number) => string,
  clock: (secs: number) => string,
  hold: ShieldedHold | null = null,
  balanceDuffs: number | null = null,
  arrivingDuffs: number | null = null,
  closed = false,
  toFinishDuffs: number | null = null,
): string | null {
  if (readiness === null) return null;
  if (readiness === READINESS_FAILED) return t(closed ? "transfer.shielded.closed.title" : "transfer.move.error.unavailable");
  const failed = readiness.checks.find((c) => !c.ready)?.check;
  if (failed === undefined) return null;
  if (NOT_OFFERED.includes(failed)) return PAY_WITH_COPY.notOffered;
  switch (failed) {
    case "balance":
      if (readiness.denomination === null) return PAY_WITH_COPY.notOffered;
      return waitText(shieldedWaits(readiness, hold, balanceDuffs, arrivingDuffs, toFinishDuffs)) ?? PAY_WITH_COPY.short(amount(creditsToDuffs(readiness.denomination)));
    case "noUnsettledSpend":
      return hold !== null ? PAY_WITH_COPY.held : PAY_WITH_COPY.unsettled;
    case "rested":
      return readiness.readyAt === null ? PAY_WITH_COPY.syncing : PAY_WITH_COPY.resting(clock(readiness.readyAt));
    default:
      return PAY_WITH_COPY.syncing;
  }
}

const waitText = (wait: ReturnType<typeof shieldedWaits>) => (wait === null ? null : PAY_WITH_COPY[wait]);

/** Whether a Platform quote's error is an answer: too little, off here, or held by another move.
 * Any other is a read that failed. */
export const isPlatformRefusal = (e: unknown): boolean =>
  hasCode(e, "platform.insufficient_credits") || hasCode(e, "platform.feature_off") || hasCode(e, "credits.move_pending");

export function platformFunds(platform: PayWithInputs["platform"]): Funds {
  if (platform === undefined) return "unread";
  if ("quote" in platform) return "yes";
  // Another move is checked before the balance: its refusal says nothing of the amount.
  return isPlatformRefusal(platform.error) && !hasCode(platform.error, "credits.move_pending") ? "no" : "unknown";
}

/** Why the Platform balance cannot pay, from its quote's refusal (C-funding F9): short of the
 * planned debit, held by another move, or off on this network. */
export function platformReason(platform: PayWithInputs["platform"], amount: (duffs: number) => string): string | null {
  if (platform === undefined) return t("transfer.loading");
  if ("quote" in platform) return null;
  const e = platform.error;
  if (hasCode(e, "platform.feature_off")) return PAY_WITH_COPY.notOffered;
  if (hasCode(e, "credits.move_pending")) return PAY_WITH_COPY.movePending;
  if (hasCode(e, "platform.insufficient_credits") && e.data?.kind === "credits") return PAY_WITH_COPY.short(amount(creditsToDuffsUp(e.data.needed)));
  return t("transfer.move.error.unavailable");
}

/** One row per source, Dash wallet first. */
export function payWithRows(i: PayWithInputs): PaySourceRow[] {
  const live = i.live ?? LIVE_SOURCES;
  const shown = (duffs: number | null) => (duffs === null || i.discreet ? null : i.amount(duffs));
  const coreShort = i.core !== null && i.core.availableDuffs < i.core.totalDuffs
    ? !i.discreet && i.coreMixedDuffs !== undefined && i.core.availableDuffs + i.coreMixedDuffs >= i.core.totalDuffs ? PAY_WITH_COPY.unmixed : PAY_WITH_COPY.short(i.amount(i.core.totalDuffs))
    : null;
  return [
    { source: "core", label: PAY_WITH_COPY.core, balance: shown(i.core?.availableDuffs ?? null), reason: coreShort },
    { source: "platform", label: PAY_WITH_COPY.platform, balance: shown(i.platformDuffs), reason: live.has("platform") ? platformReason(i.platform, i.amount) : PAY_WITH_COPY.notOffered },
    {
      source: "shielded",
      label: PAY_WITH_COPY.shielded,
      balance: shown(i.shieldedDuffs),
      reason: live.has("shielded") ? shieldedReason(i.readiness, i.amount, i.clock, i.shieldedHold, i.shieldedDuffs, i.shieldedArriving, i.shieldedClosed, i.shieldedToFinish) : PAY_WITH_COPY.notOffered,
    },
  ];
}

/** The card shown instead of the sources while the Shielded balance cannot pay (C-funding F16). */
export interface PrivacyTip {
  kind: "resting" | "pool" | "partly" | "nothing" | "wait" | "arriving" | "finish";
  title: string;
  text: string;
}

/** What the source step shows: the sources to pick from, a tip card with "Shield your funds
 * first" and "Continue without privacy", or that no balance has enough. Platform is behind Advanced
 * in the first two, only when it can pay. */
export type PrivacyStep =
  | {
      kind: "sources";
      /** Shielded (only when it can pay), then Dash wallet (always). */
      rows: PaySourceRow[];
      /** The source the step opens on: Shielded when it can pay, or the Dash wallet as the only one, once its price is read. */
      preselect: "shielded" | "core" | null;
      platform: PaySourceRow | null;
    }
  /** `corePays`: the Dash wallet has enough, to pay with or to shield. */
  | { kind: "tip"; tip: PrivacyTip; corePays: boolean; shieldFirst: boolean; platform: PaySourceRow | null }
  | { kind: "short"; platform: PaySourceRow | null }
  | { kind: "loading"; platform: PaySourceRow | null };

const NOTES = (n: number) => new Intl.NumberFormat(formatLocale(undefined)).format(n);

/** The tip for the first readiness check that fails (`null`: Shielded can pay, or is not offered
 * on this network at all). Discreet mode shows no balance, so a part-shielded balance reads as
 * the price alone. */
export function privacyTip(i: Pick<PayWithInputs, "readiness" | "shieldedDuffs" | "shieldedHold" | "shieldedArriving" | "shieldedToFinish" | "amount" | "clock" | "discreet" | "identityOnly">): PrivacyTip | null {
  const r = i.readiness;
  const failed = r?.checks.find((c) => !c.ready)?.check;
  if (r === null || failed === undefined || NOT_OFFERED.includes(failed) || r.denomination === null) return null;
  const need = creditsToDuffs(r.denomination);
  switch (failed) {
    case "balance": {
      const have = i.shieldedDuffs;
      const wait = shieldedWaits(r, i.shieldedHold ?? null, have, i.shieldedArriving, i.shieldedToFinish);
      if (wait !== null) return { kind: wait === "arriving" || wait === "finish" ? wait : "wait", ...PRIVACY_COPY.tip.wait(PAY_WITH_COPY[wait]) };
      if (i.identityOnly && (have === null || have <= 0 || i.discreet))
        return { kind: "nothing", title: t(`${P}.nothingTitle`), text: t("dashpay.identityOnly.shieldFirst", { need: i.amount(need) }) };
      if (have === null || have <= 0) return { kind: "nothing", ...PRIVACY_COPY.tip.nothing(i.amount(need)) };
      if (i.discreet) return { kind: "partly", ...PRIVACY_COPY.tip.partlyDiscreet(i.amount(need)) };
      return { kind: "partly", ...PRIVACY_COPY.tip.partly(i.amount(have), i.amount(need), i.amount(Math.max(0, need - have))) };
    }
    case "rested":
      if (i.identityOnly && r.readyAt !== null) return { kind: "resting", title: t(`${P}.restingTitle`), text: t("dashpay.identityOnly.resting", { time: i.clock(r.readyAt) }) };
      return r.readyAt === null ? { kind: "wait", ...PRIVACY_COPY.tip.wait(PAY_WITH_COPY.syncing) } : { kind: "resting", ...PRIVACY_COPY.tip.resting(i.clock(r.readyAt)) };
    case "poolSize":
      return { kind: "pool", ...PRIVACY_COPY.tip.pool(NOTES(r.poolNotes ?? 0), NOTES(r.poolRequired)) };
    case "noUnsettledSpend":
      return { kind: "wait", ...PRIVACY_COPY.tip.wait(PAY_WITH_COPY.unsettled) };
    default:
      return { kind: "wait", ...PRIVACY_COPY.tip.wait(PAY_WITH_COPY.syncing) };
  }
}

/** The source step (C-funding F19, mobile parity): Shielded is offered only when it can pay now,
 * Dash wallet always, Platform behind Advanced only when its quote covers the cost (its quote is
 * refused on mainnet). While Shielded cannot pay, a tip card replaces the sources; "Shield your
 * funds first" waits while the funds rest or are on their way, or the pool is too small. With neither the Dash wallet
 * nor Shielded holding enough, Platform is the one source, or nothing can pay; a balance that
 * could not be read, or a Platform one that waits for another move, is listed with that. A Shielded
 * one that could not be read is listed beside a Dash wallet that can pay too: it may have enough. */
export function privacyStep(i: PayWithInputs): PrivacyStep {
  const live = i.live ?? LIVE_SOURCES;
  const [core, platform, shielded] = payWithRows(i);
  const advanced = live.has("platform") && platform.reason === null ? platform : null;
  const shieldedLive = live.has("shielded");
  if (shieldedLive && i.readiness === null) return { kind: "loading", platform: advanced };
  const tip = shieldedLive ? privacyTip(i) : null;
  const corePays = core.reason === null;
  // Shielded first, where it stays once it is read: rows that trade places lose one in Chromium.
  const unread = shieldedLive && i.readiness === READINESS_FAILED ? [shielded] : [];
  const shieldedWaits = tip !== null && tip.kind !== "nothing" && tip.kind !== "partly";
  if (!corePays && shielded.reason !== null && !shieldedWaits) {
    const funds = live.has("platform") ? platformFunds(i.platform) : "no";
    if (funds === "unread") return { kind: "loading", platform: null };
    if (funds === "no" && unread.length === 0) return { kind: "short", platform: null };
    const rows = funds === "yes" ? [platform] : funds === "unknown" ? [core, platform] : [core];
    return { kind: "sources", rows: [...unread, ...rows], preselect: null, platform: null };
  }
  if (tip) return { kind: "tip", tip, corePays, shieldFirst: tip.kind !== "resting" && tip.kind !== "arriving" && tip.kind !== "finish" && tip.kind !== "pool", platform: advanced };
  const canPay = shielded.reason === null;
  const rows = canPay ? [shielded, core] : [...unread, core];
  return { kind: "sources", rows, preselect: canPay ? "shielded" : rows.length === 1 && i.core !== null ? "core" : null, platform: advanced };
}

/** Heading and lead line for `PrivacyStep`: when Shielded is not offered at all, drop the privacy pitch. */
export function privacyHeading(step: PrivacyStep): { title: string } {
  const shieldedOffered = step.kind === "sources" ? step.rows.some((r) => r.source === "shielded") : step.kind !== "short";
  return { title: shieldedOffered ? PRIVACY_COPY.title : PRIVACY_COPY.titleNoShielded };
}
