// The top-up sheet's "Pay with" (C-routes D-C3, C3-8): Dash wallet, Platform and Shielded, each
// with its balance and, when it cannot pay, the one reason. Dash wallet is chosen every time the
// sheet opens and the choice is never kept. Platform tops up from the wallet's Platform addresses
// (`credits_top_up_from_platform`); Shielded moves to them first, then tops up. Plain TypeScript over
// the generated types; the screen is screens/dashpay/TopUpSheet.tsx.

import { createElement, type ReactNode } from "react";
import { isAppError } from "../api/backend";
import type { PlatformActivity, PlatformAddressBalance, TopUpFromPlatformOutcome } from "../api/generated/types";
import { creditsToDuffs } from "../api/pending";
import { RESCAN_HOLD_TEXT } from "../app/rescanHold";
import { messageTable, t } from "../i18n";
import { isHeldOp, preflightText } from "../platform/move";
import { platformAmount } from "./profile";
import { PAY_WITH_COPY, type PaySource } from "./payWith";
import { withTable } from "./status";
import { topUpErrorText } from "./topup";
import { platformHoldText } from "../api/platformHold";

export type { PaySource };

export const SOURCE_COPY = withTable(messageTable("dashpay.topUp.payWith", ["title", "core", "platform", "shielded", "nothing", "max"]), {
  get notOffered() {
    return PAY_WITH_COPY.notOffered;
  },
  get shieldedEmpty() {
    return t("dashpay.topUp.source.shieldedEmpty");
  },
  get shieldedAbsent() {
    return t("dashpay.topUp.source.shieldedAbsent");
  },
  /** A move or payment from Platform holds the addresses (the Transfer sheet's copy). */
  get heldByOther() {
    return t("transfer.move.waiting.held");
  },
  /** The Platform addresses are not read yet. */
  get loading() {
    return t("transfer.loading");
  },
  /** The Platform addresses or Activity could not be read. */
  get unread() {
    return t("transfer.move.error.unavailable");
  },
});

const from = <K extends string>(prefix: string, keys: readonly K[]) => messageTable(`dashpay.topUp.fromPlatform.${prefix}`, keys);
const shielded = <K extends string>(prefix: string, keys: readonly K[]) => messageTable(`dashpay.topUp.fromShielded.${prefix}`, keys);

export const FROM_SHIELDED_COPY = withTable(messageTable("dashpay.topUp.fromShielded", ["amount", "fee", "total"]), {
  confirm: (amount: string, identity: string, fee: string) => t("dashpay.topUp.fromShielded.confirm", { amount, identity, fee }),
  running: shielded("running", ["title", "text"]),
  done: shielded("done", ["title", "text"]),
});

export const FROM_PLATFORM_COPY = withTable(messageTable("dashpay.topUp.fromPlatform", ["you"]), {
  confirm: (identity: string, amount: string, total: string, fee: string, address: string): ReactNode =>
    t.rich("dashpay.topUp.fromPlatform.confirm", {
      identity: createElement("span", { className: "verbatim" }, identity),
      amount,
      total,
      fee,
      address: createElement("span", { className: "verbatim" }, address),
    }),
  pending: from("pending", ["title", "text"]),
  held: withTable(from("held", ["text", "action"]), {
    get title() {
      return t("dashpay.topUp.outcome.notApplied.title");
    },
  }),
  failed: from("failed", ["title", "text"]),
  error: withTable(from("error", ["short", "quoteChanged"]), {
    below: (min: string) => t("dashpay.topUp.fromPlatform.error.below", { min }),
  }),
});

/** How a move, send or top-up holds the Platform addresses: `pending` while Platform has not
 * answered, `held` once it failed by height and may still execute; `topUp` when only top-ups from
 * Platform hold them ("Move to Dash wallet" frees a held one). `null`: nothing holds them. */
export type PlatformHold = { state: "pending" | "held"; topUp: boolean } | null;

export function platformHold(activity: readonly PlatformActivity[] | null | undefined): PlatformHold {
  const held = (activity ?? []).filter(isHeldOp);
  if (held.length === 0) return null;
  return { state: held.some((a) => a.state === "pending") ? "pending" : "held", topUp: held.every((a) => a.kind === "toIdentity") };
}

/** A held top-up from Platform that "Move to Dash wallet" can free: failed by height, able to land
 * still, and nothing else holds the addresses. */
export const offersMove = (hold: PlatformHold) => hold?.state === "held" && hold.topUp;

/** In discreet mode a Max top-up's amount is wallet-derived: masked on Confirm and the outcome. */
export const maxMasked = (discreet: boolean, max: boolean, masked: string): string | null => (discreet && max ? masked : null);

/** The live state of a top-up this sheet ran: its Activity row once Activity has it. */
export function liveOutcome(o: TopUpFromPlatformOutcome, activity: readonly PlatformActivity[] | null | undefined): TopUpFromPlatformOutcome {
  const row = activity?.find((a) => a.id === o.id && a.kind === "toIdentity");
  return row && row.state !== o.state ? { ...o, state: row.state, mayLand: row.mayLand } : row ? { ...o, mayLand: row.mayLand } : o;
}

/** What the picker reads. Duffs; `undefined` while unread. */
export interface SourceInputs {
  /** The Dash wallet's spendable balance. */
  coreDuffs: number | undefined;
  /** Every coin of the Dash wallet is held until a rescan (app/rescanHold.ts). */
  coreHeld?: boolean;
  /** The Platform addresses; `null` when this network has none (the commands are absent), and not
   * offered below protocol version 11 (`sendsActive`); `"unread"` when they or Activity could not be read. */
  platform: PlatformAddressBalance | null | undefined | "unread";
  hold: PlatformHold;
  shieldedDuffs: number | null | undefined;
  /** An earlier top-up's move out of Shielded for this identity is still on its way; `undefined` while
   * Activity is unread, `"unread"` when it could not be read: another could move the amount twice. */
  shieldedMoving?: boolean | "unread";
  amount: (duffs: number) => string;
  discreet: boolean;
}

export interface SourceRow {
  source: PaySource;
  label: string;
  /** The balance with its unit; `null` while unread or in discreet mode. */
  balance: string | null;
  /** What it holds, in duffs; `null` while unread. A top-up's fee is checked on Confirm. For Platform this is the whole
   * balance, not `duffs`, which keeps back the withdrawal fee reserve a top-up does not need. */
  duffs: number | null;
  /** Why this source cannot pay now; `null` when it can. */
  reason: string | null;
  /** What of Home's Dash figure the Dash wallet's balance here leaves out (payments/coreGap.ts). */
  detail?: string | null;
}

/** One row per source, Dash wallet first. Platform pays when its addresses hold something a move
 * can take and nothing holds them; Shielded pays when it has a balance and no earlier move is on its way. */
export function topUpSources(i: SourceInputs): SourceRow[] {
  const shown = (duffs: number | null | undefined) => (duffs === null || duffs === undefined || i.discreet ? null : i.amount(duffs));
  const p = i.platform;
  const platformReason =
    p === undefined
      ? SOURCE_COPY.loading
      : p === "unread"
        ? SOURCE_COPY.unread
        : p === null || !p.sendsActive
        ? SOURCE_COPY.notOffered
        : i.hold !== null && !i.hold.topUp
          ? SOURCE_COPY.heldByOther
          : i.hold?.state === "pending"
            ? FROM_PLATFORM_COPY.pending.text
            : i.hold?.state === "held"
              ? FROM_PLATFORM_COPY.held.text
              : BigInt(p.movableCredits) === 0n
              ? SOURCE_COPY.nothing
              : null;
  const shieldedReason =
    i.shieldedDuffs === null
      ? SOURCE_COPY.shieldedAbsent
      : i.shieldedDuffs === undefined
        ? SOURCE_COPY.loading
        : i.shieldedDuffs <= 0
          ? SOURCE_COPY.shieldedEmpty
          : i.shieldedMoving === undefined
            ? SOURCE_COPY.loading
            : i.shieldedMoving === "unread"
              ? SOURCE_COPY.unread
              : i.shieldedMoving
                ? FROM_SHIELDED_COPY.running.text
                : null;
  return [
    { source: "core", label: SOURCE_COPY.core, balance: shown(i.coreDuffs), duffs: i.coreDuffs ?? null, reason: i.coreHeld ? RESCAN_HOLD_TEXT.text : null },
    {
      source: "platform",
      label: SOURCE_COPY.platform,
      balance: shown(typeof p === "object" ? p?.duffs : undefined),
      duffs: typeof p === "object" && p !== null ? creditsToDuffs(p.credits) : null,
      reason: platformReason,
    },
    { source: "shielded", label: SOURCE_COPY.shielded, balance: shown(i.shieldedDuffs), duffs: i.shieldedDuffs ?? null, reason: shieldedReason },
  ];
}

/** The Platform source can be chosen: its row has no reason. */
export const canPay = (rows: readonly SourceRow[], source: PaySource) => rows.find((r) => r.source === source)?.reason === null;

/** What a top-up from Platform came to. "Nothing left" only when the engine says it can never
 * execute (`failed`, not `mayLand`): nothing was spent. Anything else not done or pending may
 * still go through, and offers "Move to Dash wallet". */
export function platformOutcomeText(o: TopUpFromPlatformOutcome, balance: (credits: string) => string, amountOrMasked: ((duffs: number) => string) | string | null = (duffs) => String(duffs), masked: string | null = null): { title: string; text: string; move: boolean } {
  const amount = typeof amountOrMasked === "function" ? amountOrMasked : (duffs: number) => String(duffs);
  if (typeof amountOrMasked !== "function" && amountOrMasked !== undefined) masked = amountOrMasked;
  if (o.state === "done") {
    const added = masked ?? platformAmount(o.credits, amount);
    const text = o.balance === null ? t("dashpay.topUp.outcome.plus", { amount: added }) : t("dashpay.topUp.outcome.plusBalance", { amount: added, balance: balance(o.balance) });
    return { title: t("dashpay.topUp.outcome.added"), text, move: false };
  }
  if (o.state === "pending") return { title: FROM_PLATFORM_COPY.pending.title, text: FROM_PLATFORM_COPY.pending.text, move: false };
  if (o.state === "failed" && !o.mayLand) return { title: FROM_PLATFORM_COPY.failed.title, text: FROM_PLATFORM_COPY.failed.text, move: false };
  return { title: FROM_PLATFORM_COPY.held.title, text: FROM_PLATFORM_COPY.held.text, move: true };
}

/** A top-up from Platform's refusal, by code; the rest as a top-up's. */
export function fromPlatformErrorText(e: unknown, amount: (duffs: number) => string, discreet = false): string {
  const held = platformHoldText(e);
  if (held) return held;
  if (!isAppError(e)) return topUpErrorText(e, amount, discreet);
  switch (e.code) {
    case "credits.move_pending":
      return FROM_PLATFORM_COPY.pending.text;
    case "credits.send_out_of_range":
      return e.data?.kind === "creditMinimum" ? FROM_PLATFORM_COPY.error.below(amount(creditsToDuffs(e.data.min))) : FROM_PLATFORM_COPY.error.short;
    case "platform.insufficient_credits":
      return FROM_PLATFORM_COPY.error.short;
    case "credits.quote_changed":
      return FROM_PLATFORM_COPY.error.quoteChanged;
    case "platform.feature_off":
      return SOURCE_COPY.notOffered;
    case "credits.rules_unsupported":
    case "credits.preflight_refused":
      return preflightText(e.code);
    default:
      return topUpErrorText(e, amount, discreet);
  }
}
