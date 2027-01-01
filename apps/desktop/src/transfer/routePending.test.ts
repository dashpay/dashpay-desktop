import { describe, expect, it } from "vitest";
import type { SendRouteView } from "../api/generated/types";
import { isRouteLeg, isRouteRow, ROUTE_LATE_MS, routeAttention, routeChip, routeIdOf, routeNeedsUser, routeRows } from "./routePending";

const NOW = 1_800_000_000_000;
const route = (o: Partial<SendRouteView> = {}): SendRouteView => ({
  id: "r1",
  source: "platform",
  recipient: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf",
  amountDuffs: 25_000_000,
  step1Credits: "25100000000",
  step1FeeCredits: "100000000",
  step1ExpectedDuffs: 25_090_000,
  step2FeeDuffs: 226,
  ownAddress: "yOwn",
  createdAt: NOW / 1000 - 60,
  state: { kind: "ready" },
  arrivedDuffs: 25_090_000,
  step1Known: true,
  cancelWaits: false,
  acceptEarlier: [],
  auto: { kind: "off" },
  ...o,
});

describe("a two-step payment is one pending payment", () => {
  it("is a history row while its legs run, To the recipient, for what the recipient gets", () => {
    const rows = routeRows([route(), route({ id: "r2", state: { kind: "moving" } }), route({ id: "r3", state: { kind: "sent", txid: "t" } }), route({ id: "r4", state: { kind: "cancelled", moved: true } })]);
    expect(rows.map((r) => r.txid)).toEqual(["route:r1", "route:r2"]);
    expect(rows[0]).toMatchObject({ amount: -25_000_000, address: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf", status: { kind: "unconfirmed" }, timestamp: NOW / 1000 - 60 });
    expect(isRouteRow(rows[0])).toBe(true);
    expect(routeIdOf(rows[0])).toBe("r1");
  });

  it("hides step 1's own move while the payment is open: it is part of the one payment", () => {
    const routes = [route()];
    const leg = (o: Partial<{ txid: string; address: string | null; timestamp: number | null; txType: "other" | "platformTransfer" | "recvWithAddress" }>) => ({ txid: "platform:moveToCore:a", address: "yOwn", timestamp: NOW / 1000, txType: "other" as const, ...o });
    expect(isRouteLeg(leg({}), routes)).toBe(true);
    // The Dash wallet's side of the move (a Platform payout) folds in too.
    expect(isRouteLeg(leg({ txid: "ab".repeat(32), txType: "platformTransfer" }), routes)).toBe(true);
    expect(isRouteLeg(leg({ address: "yOther" }), routes)).toBe(false);
    expect(isRouteLeg(leg({}), [route({ state: { kind: "sent", txid: "t" } })])).toBe(false);
    // Someone paying the user at that address, or a move from long before the Start, stays a row.
    expect(isRouteLeg(leg({ txid: "ab".repeat(32), txType: "recvWithAddress" }), routes)).toBe(false);
    expect(isRouteLeg(leg({ timestamp: NOW / 1000 - 86_400 }), routes)).toBe(false);
  });
});

describe("only the user can finish what their Start didn't consent to", () => {
  it("needs the user only for a ready route the engine won't send itself", () => {
    expect(routeNeedsUser(route(), NOW, null)).toBe(true);
    expect(routeNeedsUser(route({ auto: { kind: "armed" } }), NOW, null)).toBe(false);
    expect(routeNeedsUser(route({ state: { kind: "moving" } }), NOW, null)).toBe(false);
  });
});

describe("Home asks for attention only for a payment in trouble", () => {
  it("never for one on its way, armed or waiting for the user", () => {
    for (const v of [route(), route({ auto: { kind: "armed" } }), route({ state: { kind: "moving" } })]) expect(routeAttention(v, NOW, null)).toBeNull();
  });

  it("step 1 didn't go through", () => {
    expect(routeAttention(route({ state: { kind: "notMoved" } }), NOW, null)).toBe("notMoved");
  });

  it("step 2 refused, by its own try or the user's Finish: never hidden as pending", () => {
    expect(routeAttention(route({ auto: { kind: "refused", error: { code: "send.broadcast_rejected", message: "fixture: no", data: null } as never } }), NOW, null)).toBe("refused");
    expect(routeAttention(route(), NOW, "send.amount_with_fee_exceeds_balance")).toBe("refused");
    expect(routeNeedsUser(route(), NOW, "send.amount_with_fee_exceeds_balance")).toBe(false);
  });

  it("less arrived than it pays", () => {
    expect(routeAttention(route({ arrivedDuffs: 0 }), NOW, null)).toBe("short");
  });

  it("taking far longer than it should, counted from its Start (it survives a restart)", () => {
    expect(routeAttention(route({ state: { kind: "moving" }, createdAt: (NOW - ROUTE_LATE_MS) / 1000 }), NOW, null)).toBe("late");
    expect(routeAttention(route({ auto: { kind: "armed" }, createdAt: (NOW - ROUTE_LATE_MS) / 1000 }), NOW, null)).toBe("late");
  });

  it("nothing once it ended well or was cancelled", () => {
    expect(routeAttention(route({ state: { kind: "sent", txid: "t" } }), NOW, null)).toBeNull();
    expect(routeAttention(route({ state: { kind: "cancelled", moved: true } }), NOW, null)).toBeNull();
  });

  it("asks for attention while no answer says whether a payment was sent, and not once it was", () => {
    const unknown = { kind: "unknown", txid: "t", held: true } as const;
    expect(routeAttention(route({ state: unknown }), NOW, null)).toBe("unknown");
    expect(routeAttention(route({ state: { ...unknown, held: false } }), NOW, null)).toBe("unknown");
    // What was refused before the payment went out is past.
    const past = { kind: "refused", error: { code: "send.broadcast_unknown", message: "fixture: ?", data: null } as never } as const;
    for (const state of [{ kind: "sent", txid: "t" }, { kind: "sending", txid: "t" }] as const) expect(routeAttention(route({ state, auto: past }), NOW, "send.broadcast_unknown")).toBeNull();
  });

  it("has a word of its own in history once it stopped unsent, or may have been sent", () => {
    expect(routeChip(route({ state: { kind: "moving" }, auto: { kind: "armed" } }))).toBeNull();
    expect(routeChip(route({ state: { kind: "ready" }, auto: { kind: "armed" } }))).toBeNull();
    expect(routeChip(route({ state: { kind: "sending", txid: "t" } }))).toBeNull();
    expect(routeChip(route({ state: { kind: "sent", txid: "t" } }))).toBeNull();
    for (const auto of [{ kind: "off" }, { kind: "awaitingPassphrase" }, { kind: "refused", error: { code: "send.broadcast_rejected", message: "fixture: no", data: null } as never }] as const)
      expect(routeChip(route({ state: { kind: "ready" }, auto }))).toBe("notSent");
    expect(routeChip(route({ state: { kind: "unknown", txid: "t", held: true } }))).toBe("unknown");
  });

  it("a payment long waiting on the user's Finish says so, not that it is slow; its Finish stays", () => {
    const old = route({ createdAt: (NOW - ROUTE_LATE_MS) / 1000 });
    expect(routeAttention(old, NOW, null)).toBe("waiting");
    expect(routeNeedsUser(old, NOW, null)).toBe(true);
  });
});
