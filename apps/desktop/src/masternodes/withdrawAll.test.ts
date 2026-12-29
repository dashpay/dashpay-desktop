import { describe, expect, it, vi } from "vitest";
import type { AppError, MasternodeRow, MnWithdrawal, MnWithdrawalQuote } from "../api/generated/types";
import { row as fixtureRow } from "../fixture/masternodes";
import { candidates, entryOf, holdsRewards, offersWithdrawAll, paysTo, pooled, requestOf, type RunApi, type RunItem, type RunStatus, runWithdrawals, snapshotOf, totals, unfinished, wasSent } from "./withdrawAll";

const err = (code: AppError["code"]): AppError => ({ code, message: code, data: null });
const PAYOUT = "yPay8vK2Lw2dCsWHrPJeS4tYGmEGQnWm4c";
const OTHER = "yOther2Lw2dCsWHrPJeS4tYGmEGQnWm4cXX";
const fixed = { kind: "fixed" as const, address: PAYOUT };
const hash = (c: string) => c.repeat(32);
const evonode = (c: string, patch: Partial<MasternodeRow> = {}): MasternodeRow => fixtureRow(hash(c), null, { kind: "evonode", mine: false, tracked: true, ...patch });
const quote = (c: string, patch: Partial<MnWithdrawalQuote> = {}): MnWithdrawalQuote => ({
  proTxHash: hash(c), claimableCredits: "5000000", minCredits: "1000000", feeCredits: "200000", expectedDuffs: 4000, open: null,
  ownerKey: null, ownerDestination: null,
  payoutKey: { source: { kind: "attached_payout" }, identityKeyId: 1 }, payoutDestination: fixed,
  ...patch,
});
const ownerOnly = (c: string, patch: Partial<MnWithdrawalQuote> = {}) =>
  quote(c, { payoutKey: null, payoutDestination: null, ownerKey: { source: { kind: "attached_owner" }, identityKeyId: 0 }, ownerDestination: fixed, ...patch });
const ready = (c: string, q = quote(c)) => {
  const entry = entryOf(evonode(c), { quote: q });
  if (entry?.kind !== "ready") throw new Error("not ready");
  return entry;
};
const record = (c: string, state: MnWithdrawal["state"] = "sent"): MnWithdrawal => ({
  id: c.repeat(16), proTxHash: hash(c), key: "payout", credits: "5000000", expectedDuffs: 4000, destination: PAYOUT, paidTo: null, state, stateReason: null, documentStatus: null, lateProofLink: null,
});

describe("which masternodes Withdraw all rewards reads", () => {
  it("takes evonodes and tracked masternodes the list no longer names, never regular or shared ones", () => {
    const rows = [
      evonode("a1"),
      evonode("a2", { mine: true, tracked: false }),
      evonode("a3", { kind: null }),
      evonode("a4", { kind: "regular" }),
      evonode("a5", { sharedUnsupported: true }),
      evonode("a6", { shares: { held: 1, of: 2 } }),
      evonode("a7", { mine: false, tracked: false }),
    ];
    expect(candidates(rows).map((r) => r.proTxHash)).toEqual([hash("a1"), hash("a2"), hash("a3")]);
    expect(offersWithdrawAll(rows)).toBe(true);
    expect(offersWithdrawAll(rows.slice(0, 1))).toBe(false);
  });

  it("offers a pane's Withdraw rewards to an evonode, and to an unlisted masternode that holds an owner or payout key", () => {
    const attached = (role: "owner" | "voting" | "payout") => ({ ...evonode("a8", { kind: null }).roles, attached: [{ role, keyId: "00".repeat(20), check: "unchecked" as const }] });
    expect(holdsRewards(evonode("a1"))).toBe(true);
    expect(holdsRewards(evonode("a8", { kind: null }))).toBe(false);
    expect(holdsRewards(evonode("a8", { kind: null, roles: attached("owner") }))).toBe(true);
    expect(holdsRewards(evonode("a8", { kind: null, roles: attached("voting") }))).toBe(false);
    expect(holdsRewards(evonode("a8", { kind: "regular", roles: attached("owner") }))).toBe(false);
  });
});

describe("an evonode's part in Withdraw all rewards", () => {
  const row = evonode("b1");

  it("signs with the payout key when it is held, else the owner key, and is left out with no key", () => {
    expect(entryOf(row, { quote: quote("b1") })).toMatchObject({ kind: "ready", key: "payout" });
    expect(entryOf(row, { quote: quote("b1", { ownerKey: { source: { kind: "attached_owner" }, identityKeyId: 0 }, ownerDestination: fixed }) })).toMatchObject({ kind: "ready", key: "payout" });
    expect(entryOf(row, { quote: ownerOnly("b1") })).toMatchObject({ kind: "ready", key: "owner" });
    expect(entryOf(row, { quote: quote("b1", { payoutKey: null }) })).toBeNull();
  });

  it("says why an evonode with a key is left out", () => {
    const reason = (q: MnWithdrawalQuote) => {
      const entry = entryOf(row, { quote: q });
      return entry?.kind === "skipped" ? entry.reason : entry?.kind;
    };
    expect(reason(quote("b1", { open: record("b1") }))).toBe("open");
    // A refused attempt is tried again from that evonode's own sheet, at its nonce: never from here.
    expect(reason(quote("b1", { open: record("b1", "refused") }))).toBe("refused");
    expect(reason(quote("b1", { claimableCredits: "0", expectedDuffs: null }))).toBe("below_minimum");
    expect(reason(quote("b1", { claimableCredits: "999999" }))).toBe("below_minimum");
    expect(reason(quote("b1", { payoutDestination: { kind: "checking", reason: "platform_behind" } }))).toBe("checking");
    expect(reason(quote("b1", { payoutDestination: { kind: "checking", reason: "unverified" } }))).toBe("unverified");
    expect(reason(ownerOnly("b1", { ownerDestination: { kind: "checking", reason: "owner_payout_p2sh" } }))).toBe("p2sh");
    expect(reason(ownerOnly("b1", { ownerDestination: { kind: "checking", reason: "unknown_protocol" } }))).toBe("update");
    expect(reason(ownerOnly("b1", { ownerDestination: null }))).toBe("checking");
  });

  it("signs with the owner key when the payout key's address can't be fixed yet", () => {
    const both = quote("b1", { payoutDestination: { kind: "checking", reason: "unverified" }, ownerKey: { source: { kind: "attached_owner" }, identityKeyId: 0 }, ownerDestination: fixed });
    expect(entryOf(row, { quote: both })).toMatchObject({ kind: "ready", key: "owner" });
    expect(entryOf(row, { quote: { ...both, ownerDestination: { kind: "checking", reason: "owner_payout_p2sh" } } })).toMatchObject({ kind: "skipped", reason: "unverified" });
  });

  it("leaves out a masternode Platform keeps no identity for, and shows one whose read failed", () => {
    for (const code of ["masternodes.no_identity", "masternodes.withdrawal_shared", "masternodes.not_evonode", "masternodes.not_found"] as const)
      expect(entryOf(row, { error: err(code) })).toBeNull();
    expect(entryOf(row, { error: err("masternodes.platform_unavailable") })).toEqual({ kind: "skipped", row, reason: "failed" });
    expect(entryOf(row, { error: new Error("timeout") })).toEqual({ kind: "skipped", row, reason: "failed" });
  });
});

describe("where each withdrawal pays and what it asks for", () => {
  it("pays a payout key's own address or the one chosen, and an owner key's registered payout whatever is chosen", () => {
    const payout = ready("c1");
    const owner = ready("c2", ownerOnly("c2"));
    expect(paysTo(payout, { kind: "payout" })).toBe(PAYOUT);
    expect(paysTo(payout, { kind: "address", address: ` ${OTHER} ` })).toBe(OTHER);
    expect(paysTo(owner, { kind: "address", address: OTHER })).toBe(PAYOUT);
  });

  it("requests the whole claimable amount as Withdraw rewards does", () => {
    const payout = ready("c1");
    expect(requestOf(payout, { kind: "address", address: OTHER })).toEqual({
      proTxHash: hash("c1"), credits: "5000000", feeCredits: "200000", target: { key: "payout", destination: OTHER, reviewedKey: payout.quote.payoutKey },
    });
    const owner = ready("c2", ownerOnly("c2"));
    expect(requestOf(owner, { kind: "payout" })?.target).toEqual({ key: "owner", reviewedAddress: PAYOUT });
    expect(requestOf(payout, { kind: "address", address: "  " })).toBeNull();
  });

  it("adds the amounts up without a float", () => {
    const big = ready("c3", quote("c3", { claimableCredits: "9007199254741000", expectedDuffs: 9007199253741 }));
    expect(totals([ready("c1"), big])).toEqual({ count: 2, credits: 9007199259741000n, feeCredits: 400000n, expectedDuffs: 9007199257741 });
    expect(totals([])).toEqual({ count: 0, credits: 0n, feeCredits: 0n, expectedDuffs: 0 });
  });
});

describe("the run", () => {
  const item = (c: string): RunItem => ({ proTxHash: hash(c), request: requestOf(ready(c), { kind: "payout" })!, snapshot: snapshotOf(quote(c)), grantId: `grant-${c}` });
  const run = async (items: RunItem[], over: Partial<Pick<RunApi, "quote" | "withdraw">> = {}, stopped: () => boolean = () => false) => {
    const seen: [string, RunStatus["kind"]][] = [];
    const calls = {
      quote: vi.fn(over.quote ?? (async (h: string) => quote(h.slice(0, 2)))),
      withdraw: vi.fn(over.withdraw ?? (async (request: RunItem["request"]) => record(request.proTxHash.slice(0, 2)))),
      revoke: vi.fn(async (_grant: string) => null),
    };
    await runWithdrawals(calls, items, (h, status) => seen.push([h.slice(0, 2), status.kind]), stopped);
    return { seen, calls };
  };

  it("sends each evonode under its own grant, in order, and revokes every grant", async () => {
    const { seen, calls } = await run([item("d1"), item("d2")]);
    expect(seen).toEqual([["d1", "sending"], ["d1", "record"], ["d2", "sending"], ["d2", "record"]]);
    expect(calls.withdraw.mock.calls.map(([request, grant]) => [request.proTxHash.slice(0, 2), grant])).toEqual([["d1", "grant-d1"], ["d2", "grant-d2"]]);
    expect(calls.revoke.mock.calls.map(([grant]) => grant)).toEqual(["grant-d1", "grant-d2"]);
  });

  it("does not send an evonode whose quote changed since the review, and goes on", async () => {
    const changed = vi.fn(async (h: string) => (h === hash("d1") ? quote("d1", { claimableCredits: "5000001" }) : quote(h.slice(0, 2))));
    const { seen, calls } = await run([item("d1"), item("d2")], { quote: changed });
    expect(seen).toEqual([["d1", "sending"], ["d1", "changed"], ["d2", "sending"], ["d2", "record"]]);
    expect(calls.withdraw).toHaveBeenCalledTimes(1);
    expect(calls.revoke).toHaveBeenCalledTimes(2);
  });

  it("keeps one evonode's failure to itself, and names a grant that timed out", async () => {
    const withdraw = vi.fn(async (request: RunItem["request"]) => {
      if (request.proTxHash === hash("d1")) throw err("masternodes.withdrawal_pending");
      if (request.proTxHash === hash("d2")) throw err("platform.grant_invalid");
      return record("d3");
    });
    const { seen } = await run([item("d1"), item("d2"), item("d3")], { withdraw });
    expect(seen.filter(([, kind]) => kind !== "sending")).toEqual([["d1", "failed"], ["d2", "expired"], ["d3", "record"]]);
  });

  it("sends nothing more once stopped, and still revokes what it holds", async () => {
    let sent = 0;
    const withdraw = vi.fn(async (request: RunItem["request"]) => (sent++, record(request.proTxHash.slice(0, 2))));
    const { seen, calls } = await run([item("d1"), item("d2"), item("d3")], { withdraw }, () => sent >= 1);
    expect(seen).toEqual([["d1", "sending"], ["d1", "record"], ["d2", "stopped"], ["d3", "stopped"]]);
    expect(calls.revoke).toHaveBeenCalledTimes(3);
    expect(calls.quote).toHaveBeenCalledTimes(1);
  });

  it("takes again what ended with no record, never what has one", () => {
    expect((["expired", "stopped", "changed"] as const).map((kind) => unfinished({ kind }))).toEqual([true, true, true]);
    expect(unfinished({ kind: "failed", error: err("internal") })).toBe(true);
    expect(unfinished({ kind: "record", record: record("d1", "refused") })).toBe(false);
    expect((["waiting", "sending"] as const).map((kind) => unfinished({ kind }))).toEqual([false, false]);
  });

  it("counts as sent only what Platform did not refuse", () => {
    expect(wasSent({ kind: "record", record: record("d1") })).toBe(true);
    expect(wasSent({ kind: "record", record: record("d1", "done") })).toBe(true);
    expect(wasSent({ kind: "record", record: record("d1", "refused") })).toBe(false);
    expect(wasSent({ kind: "failed", error: err("internal") })).toBe(false);
    expect(wasSent(undefined)).toBe(false);
  });

  it("sends a few evonodes at a time, never more than asked", async () => {
    let running = 0;
    let most = 0;
    const withdraw = vi.fn(async (request: RunItem["request"]) => {
      most = Math.max(most, ++running);
      await new Promise((done) => setTimeout(done, 2));
      running--;
      return record(request.proTxHash.slice(0, 2));
    });
    const seen: string[] = [];
    await runWithdrawals({ quote: async (h) => quote(h.slice(0, 2)), withdraw, revoke: async () => null }, ["d1", "d2", "d3", "d4", "d5"].map(item), (h, status) => status.kind === "record" && seen.push(h.slice(0, 2)), () => false, 2);
    expect(most).toBe(2);
    expect(seen.sort()).toEqual(["d1", "d2", "d3", "d4", "d5"]);
  });
});

describe("pooled reads", () => {
  it("keeps the inputs' order and never runs more than the limit at once", async () => {
    let running = 0;
    let most = 0;
    const out = await pooled([5, 1, 4, 2, 3], 2, async (n) => {
      most = Math.max(most, ++running);
      await new Promise((done) => setTimeout(done, n));
      running--;
      return n * 10;
    });
    expect(out).toEqual([50, 10, 40, 20, 30]);
    expect(most).toBe(2);
    expect(await pooled([], 4, async () => 1)).toEqual([]);
  });
});
