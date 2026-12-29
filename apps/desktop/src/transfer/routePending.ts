// A two-step payment (Pay ▸ from the Shielded or Platform balance to a Dash address; dw-engine
// `send::route`) is one payment to the user: pending in history while its legs run, its step 2 sent by
// the engine on its own wherever the user's Start consented (`auto: armed`). Only the user can finish
// one whose Start did not consent (every payment asks, or the spending limit doesn't cover step 2):
// its Finish lives in the Dash balance's sheet and the payment's own sheet. Home asks for attention
// only when a leg failed, was refused, came up short, or is taking far longer than it should.

import type { SendRouteView } from "../api/generated/types";
import type { ActivityRow } from "../history/sourceRows";
import { routeOpen } from "../screens/pay/sendRouteFlow";

/** An open route older than this (from its Start) asks for attention. Step 1 takes a few minutes. */
export const ROUTE_LATE_MS = 30 * 60_000;

/** A history row standing for a route: its txid is `route:<id>`. */
export const ROUTE_ROW = "route:";

export const isRouteRow = (row: { txid: string }): boolean => row.txid.startsWith(ROUTE_ROW);

export const routeIdOf = (row: { txid: string }): string | null => (isRouteRow(row) ? row.txid.slice(ROUTE_ROW.length) : null);

/** Why a route asks for attention: step 1 didn't go through (`notMoved`), step 2 was refused before it
 * went out (its own try, or the user's Finish), step 2 was refused after its send was bound, so it may
 * have gone out (`unknown`), less arrived than it pays (`short`), it has waited long for the user's
 * Finish (`waiting`), or it is taking far longer than it should (`late`). */
export type RouteAttention = "notMoved" | "refused" | "unknown" | "short" | "waiting" | "late";

/** Ready, and its Start did not consent to step 2 running on its own: only the user's Finish sends it. */
const waitsOnUser = (v: SendRouteView) => v.state.kind === "ready" && v.auto.kind === "off";

/** Refusals a bound send can end in: it may have gone out (`unknown`), or the network rejected it. */
const AFTER_BIND_UNKNOWN = ["send.broadcast_unknown", "send.held_until_restart"];
const AFTER_BIND_REJECTED = ["send.broadcast_rejected"];

/** `refused`: the code of the user's last refused Finish of this route, `null` for none. `now`: ms,
 * the backend's clock. */
export function routeAttention(v: SendRouteView, now: number, refused: string | null): RouteAttention | null {
  if (v.state.kind === "notMoved") return "notMoved";
  if (v.state.kind === "sent") {
    // Step 2's send is bound to the route before it goes out: only a refusal of that send counts. A
    // refusal before it (a Finish refused, then the engine's own send went out) is past.
    const codes = [refused, v.auto.kind === "refused" ? v.auto.error.code : null];
    if (codes.some((c) => c !== null && AFTER_BIND_UNKNOWN.includes(c))) return "unknown";
    return codes.some((c) => c !== null && AFTER_BIND_REJECTED.includes(c)) ? "refused" : null;
  }
  if (!routeOpen(v)) return null;
  if (refused !== null || v.auto.kind === "refused") return "refused";
  if (v.state.kind === "ready" && v.arrivedDuffs < v.amountDuffs) return "short";
  if (now - v.createdAt * 1000 >= ROUTE_LATE_MS) return waitsOnUser(v) ? "waiting" : "late";
  return null;
}

/** A ready route only the user can finish, with nothing wrong with it: its Finish lives in the Dash
 * balance's sheet. Never one the engine sends itself (armed). */
export const routeNeedsUser = (v: SendRouteView, now: number, refused: string | null): boolean => {
  const a = routeAttention(v, now, refused);
  return waitsOnUser(v) && (a === null || a === "waiting");
};

/** When `v` turns late (ms), for a redraw then; `null` once nothing changes by time alone. */
export const routeLateAt = (v: SendRouteView): number | null => (routeOpen(v) ? v.createdAt * 1000 + ROUTE_LATE_MS : null);

/** An open route as one pending history row: what the recipient gets, from when the user started it. */
export function routeRow(v: SendRouteView): ActivityRow {
  return {
    txid: `${ROUTE_ROW}${v.id}`,
    recordIndex: 0,
    txType: "sendToAddress",
    category: "sent",
    status: { kind: "unconfirmed", confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null },
    timestamp: v.createdAt,
    blockHeight: null,
    amount: -v.amountDuffs,
    fee: null,
    address: v.recipient,
    label: null,
    countsTowardBalance: false,
    involvesWatchOnly: false,
  };
}

/** The history rows of the routes still on their way. */
export function routeRows(routes: readonly SendRouteView[] | null | undefined): ActivityRow[] {
  return (routes ?? []).filter(routeOpen).map(routeRow);
}

/** `extra` (Platform and Shielded rows) with each open route as one row, its step 1 move folded in. */
export function withRoutes(extra: ActivityRow[], routes: readonly SendRouteView[] | null | undefined): ActivityRow[] {
  if (!routes || routes.length === 0) return extra;
  return [...extra.filter((r) => !isRouteLeg(r, routes)), ...routeRows(routes)];
}

/** The Dash wallet's rows without the Dash side of an open route's step 1. */
export function withoutRouteLegs<R extends Pick<ActivityRow, "txid" | "address" | "timestamp" | "txType">>(rows: R[], routes: readonly SendRouteView[] | null | undefined): R[] {
  return routes && routes.length > 0 ? rows.filter((r) => !isRouteLeg(r, routes)) : rows;
}

/** Step 1 of an open route lands at the route's own address: its move (the Platform or Shielded row,
 * and the Dash wallet's side of it) is part of the one pending payment, not a row of its own. Only a
 * move, from around the route's Start on: anything else paid to that address stays a row. */
export function isRouteLeg(row: Pick<ActivityRow, "txid" | "address" | "timestamp" | "txType">, routes: readonly SendRouteView[] | null | undefined): boolean {
  if (isRouteRow(row) || row.address === null) return false;
  const move = row.txid.startsWith("platform:") || row.txid.startsWith("shielded:") || row.txType === "platformTransfer";
  if (!move) return false;
  return (routes ?? []).some((v) => routeOpen(v) && v.ownAddress === row.address && (row.timestamp === null || row.timestamp >= v.createdAt - LEG_SLACK_S));
}

/** A Start's move may be stamped a little before the route's record. */
const LEG_SLACK_S = 300;
