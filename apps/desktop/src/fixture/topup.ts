// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// DP1-10's engine reads for the fixture: the balance refresh, the own contest's status and the
// credits top-up (DP1-06's `top_up_quote`, `top_up`, `pending_top_ups`, `resume_top_up`,
// `resolve_top_up`; DP1-10's `stuck_top_up_fundings`), each refusing in the engine's order
// (m4 §2.8): the quote's (the amount, a pending lock, the wallet's coins), then for `top_up` a
// stuck funding of the identity and the grant. DP6-02's withdrawals (`withdraw_quote`, `withdraw`,
// `withdrawals`) share the credits state: the rules of the newest protocol version, Max keeping
// the fee in reserve.

import type { AppError } from "../api/generated/commands";
import type { ContestStatus, CostTable, PendingTopUp, PlatformPaymentTarget, StuckTopUpFunding, TopUpOutcome, TopUpState, WithdrawAmount, Withdrawal, WithdrawOutcome } from "../api/generated/types";
import { FIXTURE_NOW } from "./wallet";
import { classifyAddress, fundingHeld, refusesFunding } from "./send";
import { IDENTITY, type DashPayWorld } from "./dashpay";
import type { Ctx, Handlers } from "./handlers";
import { fundable, lockPaidBy } from "./registration";
import type { FixtureGrant, FixtureWallet, World } from "./scenarios";
import type { PlatformAddressRow, TopUpFromPlatformOutcome } from "../api/generated/types";
import { asQuoted, nextRowAt, preCheck, type PlatformWorld } from "./pending";
import { isHeldOp } from "../platform/move";
import { PLATFORM_ADDRESS_SENDS } from "../platform/mainnetOff";
import { EXP, experimentalOverride } from "../settings/experimental";
import { openVotes } from "../dashpay/status";

/** A wallet's credits state: its top-up locks Platform has not taken, its fundings whose outcome
 * is unknown, the own contest as `contest_status` reads it (`null`: derived from the status), and
 * what the next `top_up` comes to. */
export interface CreditsWorld {
  pending: PendingTopUp[];
  stuck: StuckTopUpFunding[];
  contest: ContestStatus | null;
  /** `broadcastUnknown`: the next funding's outcome is unknown, so its step is left stuck. */
  next: TopUpState["kind"] | "broadcastUnknown";
  /** What Platform's proved state says of a pending lock when "Credits arrived" asks. */
  proves: "used" | "unused" | "nothing";
  /** Locks funded so far: each gets its own txid. */
  locks: number;
  /** DP6-02: Platform's withdrawal documents of the wallet's identities, newest first. */
  withdrawals: Withdrawal[];
  /** What the next `withdraw` comes to: Platform's answer, an unanswered broadcast whose document
   * is not found (`unknown`), or one whose document is (`landed`); `lostLanded`: unanswered and not
   * found, then it executes before the next withdrawal, which reads it back and is refused (D24). */
  nextWithdraw: "applied" | "unknown" | "landed" | "lostLanded" | "earlierWithdrawal" | "earlierMove" | "otherChange";
  /** `lostLanded`'s withdrawal, executing unseen, and what it takes. */
  lost: { doc: Withdrawal; total: bigint } | null;
}

export const newCreditsWorld = (patch: Partial<CreditsWorld> = {}): CreditsWorld => ({
  pending: [],
  stuck: [],
  contest: null,
  next: "applied",
  proves: "used",
  locks: 0,
  withdrawals: [],
  nextWithdraw: "applied",
  lost: null,
  ...patch,
});

/** Platform's withdrawal rules at the newest protocol version (credits): the reserve on Max (dpp's
 * minimum fee), the range, and the Core fee a payout carries (duffs). */
export const WITHDRAW_RULES = { fee: 400_000_000n, min: 1_190_000n, max: 50_000_000_000_000n, coreFeeDuffs: 190 } as const;

/** What a withdrawal of `credits` pays out (duffs). */
export const withdrawPayout = (credits: bigint) => Number(credits / 1000n) - WITHDRAW_RULES.coreFeeDuffs;

/** A withdrawal document id (Base58, 44 characters). */
export const withdrawalId = (n: number) => `Wd${String(n).padStart(4, "0")}`.padEnd(44, "x");

/** A top-up funding step, as the engine names it (`topup/<index>-<k>/funding`). */
export const topUpStep = (index: number, k: number) => `topup/${index}-${k}/funding`;

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });

export interface TopUpDeps {
  wallet(w: World, walletId: string): FixtureWallet;
  dashpay(w: World, walletId: string, identity?: string): DashPayWorld;
  grant(w: World, id: string, walletId: string, kinds: ["platformOp"]): FixtureGrant | null;
  useGrant(w: World, id: string): void;
  /** Refuses `g` unless it was issued for `pays`. */
  named(g: FixtureGrant | null, pays: PlatformPaymentTarget): void;
  costs: CostTable;
}

export const creditsOf = (dp: DashPayWorld): CreditsWorld => (dp.credits ??= newCreditsWorld());

/** The identity's main name while it is not the contested `label`: its temporary name. */
function temporaryOf(dp: DashPayWorld, identity: string, label: string): string | null {
  const main = dp.identities.find((i) => i.identity === identity)?.mainName ?? null;
  return main !== null && main !== label ? main : null;
}

/** `contest_status` with no contest set: the status's own contest, its votes counted. */
function derivedContest(dp: DashPayWorld, identity: string, label: string): ContestStatus {
  const s = dp.status;
  const vote = s.kind === "contestPending" && s.identity === identity ? openVotes(s).find((v) => v.label === label) : undefined;
  if (!vote) throw fail("invalid_argument", "no contest of that label", { kind: "reason", reason: "no contest" });
  return {
    label,
    state: { kind: "open" },
    endsAt: vote.endsAt,
    contenders: [
      { identity, votes: 12, isSelf: true },
      { identity: IDENTITY.mallory, votes: 4, isSelf: false },
    ],
    lockVotes: 2,
    abstainVotes: 1,
    // The engine's `temporary_name` pref, which only a registered temporary name sets.
    temporaryName: dp.temporaryName ?? temporaryOf(dp, identity, label),
  };
}

/** The engine's plan (withdrawal.rs `Rules::credits`): Max is the balance less the fee in whole
 * duffs, capped at the maximum; an explicit amount must lie in the range and leave the fee. */
function withdrawPlan(balance: bigint, amount: WithdrawAmount): bigint {
  const R = WITHDRAW_RULES;
  if (amount.kind !== "credits") {
    const free = balance > R.fee ? balance - R.fee : 0n;
    const whole = free - (free % 1000n);
    const credits = whole < R.max ? whole : R.max;
    if (credits < R.min) throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(R.min + R.fee), available: String(balance) });
    return credits;
  }
  const credits = BigInt(amount.credits);
  if (credits < R.min || credits > R.max) throw fail("credits.withdrawal_out_of_range", "credits outside the payout range", { kind: "creditRange", min: String(R.min), max: String(R.max) });
  if (balance < credits + R.fee) throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(credits + R.fee), available: String(balance) });
  return credits;
}

/** A top-up from Platform's rules (credits): dpp's fee (a base and a per-input cost, one input's
 * totalling the fee below), the band (three fees), the least input and the least an identity is
 * funded with. */
export const FROM_PLATFORM_RULES = { fee: 1_000_000n, band: 3_000_000n, min: 200_000n } as const;
const feeFor = (inputs: number) => 500_000n + 500_000n * BigInt(inputs);
/** The engine's bound on the fee Platform meters for a top-up from `inputs` addresses
 * (`credit_costs::top_up_metered_bound` at the fixture's fee version, rounded up). */
const boundFor = (inputs: number) => 30_000_000n + 31_500_000n * BigInt(inputs);
/** What input 0 keeps (`Limits::keep`): the band, and at least the bound. */
const keepFor = (inputs: number) => {
  const band = 3n * feeFor(inputs);
  const bound = boundFor(inputs);
  return band > bound ? band : bound;
};
const MIN_INPUT = 100_000n;

/** The engine's plan (`top_up_plan`): input 0 is the first funded address that keeps `keepFor` the
 * inputs the plan takes, so the plan is made again with that count's until it holds; Max is what
 * the taken addresses hold less it. */
function fromPlatformPlan(addresses: readonly PlatformAddressRow[], amount: WithdrawAmount): { credits: bigint; inputs: PlatformAddressRow[]; debit: bigint; fee: bigint } {
  const R = FROM_PLATFORM_RULES;
  const ordered = [...addresses].sort((a, b) => (a.address < b.address ? -1 : 1)).filter((a) => BigInt(a.credits) > 0n);
  const usable = ordered.reduce((n, a) => n + BigInt(a.credits), 0n);
  const wanted = amount.kind === "credits" ? BigInt(amount.credits) : null;
  if (wanted !== null && wanted < R.min) throw fail("credits.send_out_of_range", "below the minimum", { kind: "creditMinimum", min: String(R.min) });
  let count = 1;
  for (;;) {
    const reserve = keepFor(count);
    const first = ordered.findIndex((a) => BigInt(a.credits) >= reserve + MIN_INPUT);
    const candidates = first < 0 ? [] : [ordered[first], ...ordered.slice(first + 1).filter((a) => BigInt(a.credits) >= MIN_INPUT)];
    const held = candidates.reduce((n, a) => n + BigInt(a.credits), 0n);
    const max = held > reserve ? held - reserve : 0n;
    const credits = wanted ?? max;
    if (credits < R.min) throw fail("credits.send_out_of_range", "below the minimum", { kind: "creditMinimum", min: String(R.min) });
    if (candidates.length === 0 || credits > max)
      throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(credits + reserve), available: String(usable) });
    const inputs: PlatformAddressRow[] = [];
    let left = credits;
    for (const [i, a] of candidates.entries()) {
      if (left === 0n) break;
      const room = BigInt(a.credits) - (i === 0 ? reserve : 0n);
      let claim = room < left ? room : left;
      if (i > 0 && claim < MIN_INPUT && inputs.length > 0) {
        const short = MIN_INPUT - claim;
        const prev = inputs[inputs.length - 1];
        prev.credits = String(BigInt(prev.credits) - short);
        claim = MIN_INPUT;
      }
      inputs.push({ address: a.address, credits: String(claim) });
      left -= claim;
      if (inputs.length > 1 && claim === MIN_INPUT && left < 0n) left = 0n;
    }
    if (inputs.length > count) {
      count = inputs.length;
      continue;
    }
    // The grant covers the fee bound.
    const debit = credits + boundFor(inputs.length);
    return { credits, inputs, debit, fee: feeFor(inputs.length) };
  }
}

const changed = ({ world, emit }: Ctx, walletId: string) =>
  emit({ kind: "platform", network: world.launch.network.dirName, walletId, change: { domain: "identities" } });

function apply(d: TopUpDeps, ctx: Ctx, walletId: string, dp: DashPayWorld, identity: string, added: bigint): string {
  let balance = "0";
  dp.identities = dp.identities.map((i) => {
    if (i.identity !== identity) return i;
    balance = String(BigInt(i.balance ?? "0") + added);
    return { ...i, balance, balanceStale: false, creditLevel: BigInt(balance) < BigInt(d.costs.emptyCredits) ? "empty" : BigInt(balance) <= BigInt(d.costs.lowCredits) ? "low" : "ok" };
  });
  changed(ctx, walletId);
  return balance;
}

/** Input 0 pays the fee from what it kept; addresses left empty go. */
function debitInputs(p: PlatformWorld, inputs: readonly PlatformAddressRow[], fee: bigint) {
  p.addresses = p.addresses
    .map((a) => {
      const i = inputs.findIndex((x) => x.address === a.address);
      return i < 0 ? a : { ...a, credits: String(BigInt(a.credits) - BigInt(inputs[i].credits) - (i === 0 ? fee : 0n)) };
    })
    .filter((a) => BigInt(a.credits) > 0n);
}

/** A held top-up from Platform that executed in its exit's place: it lands as a done one does. */
export function landHeldTopUp(d: TopUpDeps, ctx: Ctx, id: string): void {
  const p = ctx.world.pending.platform;
  const held = p?.heldTopUps?.[id];
  if (!p || !held) return;
  const fee = feeFor(held.inputs.length);
  debitInputs(p, held.inputs, fee);
  apply(d, ctx, held.walletId, d.dashpay(ctx.world, held.walletId, held.identity), held.identity, BigInt(held.credits));
  p.activity = p.activity.map((a) => (a.id === id ? { ...a, credits: String(BigInt(held.credits) + fee), feeCredits: String(fee) } : a));
}

export function topUpHandlers(d: TopUpDeps): Handlers {

  /** The quote's refusals, in the engine's order; the total once nothing refuses. */
  function check(world: World, walletId: string, identity: string, duffs: number) {
    const dp = d.dashpay(world, walletId, identity);
    const me = dp.identities.find((i) => i.identity === identity)!;
    const c = creditsOf(dp);
    if (duffs < d.costs.topUpMinDuffs) throw fail("credits.below_minimum", "below the minimum", { kind: "limit", duffs: d.costs.topUpMinDuffs });
    const pending = c.pending.find((p) => p.identityIndex === me.index);
    if (pending) throw fail("credits.top_up_pending", "a top-up is pending", { kind: "txid", txid: pending.txid });
    const { feeDuffs, totalDuffs, refusal } = lockPaidBy(d.wallet(world, walletId), duffs);
    if (refusal) throw fail("invalid_argument", refusal);
    const available = fundable(d.wallet(world, walletId));
    if (available < totalDuffs) {
      const held = fundingHeld(world, d.wallet(world, walletId));
      throw fail("credits.funding_insufficient", "funding insufficient", { kind: "duffs", needed: totalDuffs, available, ...held });
    }
    if (d.wallet(world, walletId).coins.some(refusesFunding)) throw fail("credits.coins_locked", "coins locked");
    return { dp, me, c, feeDuffs, totalDuffs };
  }

  /** A top-up from Platform's refusals before the grant, in the engine's order. */
  function fromPlatformChecks(world: World, amount: WithdrawAmount) {
    const override = experimentalOverride(world.settings.ui, world.launch.network.dirName, EXP.platformAddressSends);
    const off = override !== undefined ? !override : world.launch.network.kind === "mainnet" && world.addressSendsOff === true;
    if (off) throw fail("platform.feature_off", PLATFORM_ADDRESS_SENDS, { kind: "feature", feature: PLATFORM_ADDRESS_SENDS });
    const p = world.pending.platform;
    if (p === null || p.sendsActive === false) throw fail("platform.feature_off", "platform_addresses", { kind: "feature", feature: "platform_addresses" });
    const held = p.activity.find(isHeldOp);
    if (held) throw fail("credits.move_pending", "a move is pending", { kind: "artifact", artifact: held.id });
    return { p, ...fromPlatformPlan(p.addresses, amount) };
  }

  /** What a top-up of `duffs` adds: its lock in credits less the table's fee. */
  const creditsFor = (duffs: number) => BigInt(duffs) * BigInt(d.costs.creditsPerDuff) - BigInt(d.costs.topUpFee);

  return {
    // The answer arrives as `Platform{Identities}` in the engine; the fixture's balance is current.
    identity_refresh_balance: ({ walletId, identity }, { world }) => d.dashpay(world, walletId, identity).identities.find((i) => i.identity === identity)!.balance,
    contest_status: ({ walletId, identity, label }, { world }) => {
      const dp = d.dashpay(world, walletId, identity);
      const set = creditsOf(dp).contest;
      return set && set.label === label ? set : derivedContest(dp, identity, label);
    },
    credits_top_up_quote: ({ walletId, identity, duffs }, { world }) => {
      const { feeDuffs, totalDuffs } = check(world, walletId, identity, duffs);
      return { feeDuffs, totalDuffs, credits: String(creditsFor(duffs)), grant: { maxDuffs: totalDuffs, maxCredits: "0" } };
    },
    credits_top_up: ({ walletId, identity, duffs, grant }, ctx) => {
      const { world } = ctx;
      const { dp, me, c, totalDuffs } = check(world, walletId, identity, duffs);
      const stuck = c.stuck.find((s) => s.identityIndex === me.index);
      if (stuck) throw fail(stuck.state === "willBeSent" ? "platform.will_be_sent" : "platform.broadcast_unknown", "funding outcome unknown", { kind: "artifact", artifact: stuck.step });
      const g = d.grant(world, grant, walletId, ["platformOp"]);
      if (g?.grant.purpose.kind !== "platformOp") throw fail("platform.grant_invalid", "grant invalid");
      if (g.grant.purpose.maxDuffs < totalDuffs)
        throw fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "funding", needed: String(totalDuffs), remaining: String(g.grant.purpose.maxDuffs) });
      d.useGrant(world, grant);
      if (c.next === "broadcastUnknown") {
        c.locks += 1;
        const step = topUpStep(me.index, c.locks);
        c.stuck = [...c.stuck, { step, identityIndex: me.index, identity, state: "maybeSent", workedOn: null }];
        throw fail("platform.broadcast_unknown", "funding outcome unknown", { kind: "artifact", artifact: step });
      }
      c.locks += 1;
      const txid = (0xa0 + c.locks).toString(16).repeat(32);
      const added = creditsFor(duffs);
      let state: TopUpState;
      switch (c.next) {
        case "applied":
        case "alreadyApplied":
          state = { kind: "applied", creditsAdded: String(added), balance: apply(d, ctx, walletId, dp, identity, added) };
          break;
        case "consumptionUnknown":
          state = { kind: "consumptionUnknown", balance: me.balance };
          break;
        case "proofWaiting":
          state = { kind: "proofWaiting" };
          break;
        case "notApplied":
          state = { kind: "notApplied", error: "platform.unavailable" };
          break;
      }
      if (state.kind !== "applied")
        c.pending = [...c.pending, { txid, identity, identityIndex: me.index, duffs, proved: state.kind !== "proofWaiting", consumptionUnknown: state.kind === "consumptionUnknown" }];
      changed(ctx, walletId);
      return { txid, state } satisfies TopUpOutcome;
    },
    // C-routes D-C3, in the engine's order: mainnet, address funds, a hold, the plan, the grant.
    credits_top_up_from_platform_quote: ({ walletId, identity, amount }, { world }) => {
      d.dashpay(world, walletId, identity);
      const { credits, inputs, debit, fee } = fromPlatformChecks(world, amount);
      return { credits: String(credits), feeCredits: String(fee), debitCredits: String(debit), inputs, grant: { maxDuffs: 0, maxCredits: String(debit) } };
    },
    credits_top_up_from_platform: ({ walletId, identity, amount, feeInput, grant }, ctx) => {
      const { world } = ctx;
      const dp = d.dashpay(world, walletId, identity);
      const { p, credits, inputs, debit, fee } = fromPlatformChecks(world, amount);
      // As the engine: the fee source and its claim Confirm showed, or nothing (before the grant).
      if (feeInput && (inputs[0]?.address !== feeInput.address || inputs[0]?.credits !== feeInput.credits))
        throw fail("credits.quote_changed", "the fee input changed since this top-up was quoted");
      asQuoted(amount, String(credits), String(debit));
      preCheck(p);
      const g = d.grant(world, grant, walletId, ["platformOp"]);
      if (g?.grant.purpose.kind !== "platformOp") throw fail("platform.grant_invalid", "grant invalid");
      if (BigInt(g.grant.purpose.maxCredits) < debit)
        throw fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "credits", needed: String(debit), remaining: g.grant.purpose.maxCredits });
      d.useGrant(world, grant);
      const next = p.nextTopUp;
      p.nextTopUp = "done";
      const id = `ti-${p.activity.length + 1}`;
      const at = nextRowAt(p);
      const state = next === "done" ? "done" : next === "pending" ? "pending" : "failed";
      const mayLand = next === "pending" || next === "held";
      let balance: string | null = null;
      if (state === "done") {
        debitInputs(p, inputs, fee);
        balance = apply(d, ctx, walletId, dp, identity, credits);
      } else if (mayLand) {
        p.heldInputs = { ...p.heldInputs, [id]: inputs.map((x) => x.address) };
        p.heldTopUps = { ...p.heldTopUps, [id]: { walletId, identity, inputs, credits: String(credits) } };
      }
      p.activity = [
        { id, kind: "toIdentity", state, credits: String(state === "done" ? credits + fee : credits), address: null, to: identity, expectedDuffs: null, feeCredits: state === "done" ? String(fee) : null, at, mayLand, estimated: false },
        ...p.activity,
      ];
      return { id, credits: String(credits), feeCredits: state === "done" ? String(fee) : null, state, mayLand, balance } satisfies TopUpFromPlatformOutcome;
    },
    credits_pending_top_ups: ({ walletId }, { world }) => creditsOf(d.dashpay(world, walletId)).pending,
    credits_stuck_top_up_fundings: ({ walletId }, { world }) => creditsOf(d.dashpay(world, walletId)).stuck,
    // Applies the lock: the fixture's proof always arrives in the resume's wait.
    credits_resume_top_up: ({ walletId, txid, grant }, ctx) => {
      const dp = d.dashpay(ctx.world, walletId);
      const c = creditsOf(dp);
      const row = c.pending.find((p) => p.txid === txid);
      if (!row) throw fail("invalid_argument", "no top-up lock has that txid", { kind: "reason", reason: "no top-up lock has that txid" });
      const g = d.grant(ctx.world, grant, walletId, ["platformOp"]);
      if (g?.grant.purpose.kind !== "platformOp" || g.grant.purpose.maxDuffs < 1) throw fail("platform.grant_invalid", "grant invalid");
      d.useGrant(ctx.world, grant);
      c.pending = c.pending.filter((p) => p !== row);
      const added = creditsFor(row.duffs);
      const identity = row.identity ?? dp.identities.find((i) => i.index === row.identityIndex)!.identity;
      return { txid, state: { kind: "applied", creditsAdded: String(added), balance: apply(d, ctx, walletId, dp, identity, added) } };
    },
    credits_withdraw_quote: ({ walletId, identity, amount }, { world }) => {
      const me = d.dashpay(world, walletId, identity).identities.find((i) => i.identity === identity)!;
      const credits = withdrawPlan(BigInt(me.balance ?? "0"), amount);
      return { credits: String(credits), feeCredits: String(WITHDRAW_RULES.fee), expectedDuffs: withdrawPayout(credits), grant: { maxDuffs: 0, maxCredits: String(credits + WITHDRAW_RULES.fee) } };
    },
    // The engine's order (m4 §2.8): what the grant was issued for, the destination, the plan on the
    // balance, the grant's budget, then the broadcast. Platform's fee is the reserve here; the real one
    // is metered and lower.
    credits_withdraw: ({ walletId, identity, to, amount, grant }, ctx) => {
      const { world } = ctx;
      const dp = d.dashpay(world, walletId, identity);
      const me = dp.identities.find((i) => i.identity === identity)!;
      if (amount.kind === "all") throw fail("credits.quote_changed", "everything is withdrawn as its quote showed it");
      const g = d.grant(world, grant, walletId, ["platformOp"]);
      d.named(g, { kind: "withdrawal", identity, to, amount });
      if (classifyAddress(world.launch.network.dirName, to).kind !== "core")
        throw fail("invalid_argument", "not a Dash address of the network", { kind: "reason", reason: "not a Dash address of the network" });
      const credits = withdrawPlan(BigInt(me.balance ?? "0"), amount);
      const total = credits + WITHDRAW_RULES.fee;
      asQuoted(amount, String(credits), String(total));
      const expectedDuffs = withdrawPayout(credits);
      const c = creditsOf(dp);
      // D24: the unconfirmed one is read back before the grant; it went through, so nothing is sent.
      const lost = c.lost;
      if (lost) {
        c.lost = null;
        c.nextWithdraw = "applied";
        c.withdrawals = [lost.doc, ...c.withdrawals];
        apply(d, ctx, walletId, dp, identity, -lost.total);
        throw fail("credits.withdrawal_landed", "the earlier withdrawal went through", { kind: "artifact", artifact: lost.doc.id });
      }
      // Nobody can tell what became of an earlier one: said once, before the grant.
      if (c.nextWithdraw === "earlierWithdrawal" || c.nextWithdraw === "earlierMove") {
        const code = c.nextWithdraw === "earlierMove" ? "credits.earlier_unknown" : "credits.earlier_withdrawal_unknown";
        c.nextWithdraw = "applied";
        throw fail(code, "an earlier withdrawal may have gone through");
      }
      // Another change of the identity may still arrive: an app's approval, or its disconnect.
      if (c.nextWithdraw === "otherChange") {
        c.nextWithdraw = "applied";
        throw fail("credits.move_pending", "another change is pending", { kind: "artifact", artifact: identity });
      }
      if (g?.grant.purpose.kind !== "platformOp") throw fail("platform.grant_invalid", "grant invalid");
      if (BigInt(g.grant.purpose.maxCredits) < total)
        throw fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "credits", needed: String(total), remaining: g.grant.purpose.maxCredits });
      d.useGrant(world, grant);
      const id = withdrawalId(c.withdrawals.length + 1);
      const at = FIXTURE_NOW.getTime() + c.withdrawals.length * 1000;
      if (c.nextWithdraw === "lostLanded")
        c.lost = { doc: { id, credits: String(credits), expectedDuffs, to: to.trim(), status: "queued", createdAt: at, updatedAt: at }, total };
      if (c.nextWithdraw === "unknown" || c.nextWithdraw === "lostLanded")
        throw fail("platform.broadcast_unknown", "withdrawal outcome unknown", { kind: "artifact", artifact: id });
      c.withdrawals = [{ id, credits: String(credits), expectedDuffs, to: to.trim(), status: "queued", createdAt: at, updatedAt: at }, ...c.withdrawals];
      const remaining = apply(d, ctx, walletId, dp, identity, -total);
      return { credits: String(credits), expectedDuffs, remainingCredits: c.nextWithdraw === "landed" ? null : remaining, withdrawal: id, receipt: `${identity}/${c.withdrawals.length}/${id}` } satisfies WithdrawOutcome;
    },
    credits_withdrawals: ({ walletId, identity }, { world }) => creditsOf(d.dashpay(world, walletId, identity)).withdrawals,
    credits_withdrawal_received: ({ receipt }) => {
      if (receipt.split("/").length !== 3) throw fail("invalid_argument", "no receipt of a withdrawal or transfer", { kind: "reason", reason: "no receipt of a withdrawal or transfer" });
      return null;
    },
    credits_resolve_top_up: ({ walletId, txid }, ctx) => {
      const c = creditsOf(d.dashpay(ctx.world, walletId));
      const row = c.pending.find((p) => p.txid === txid && p.proved);
      if (!row) throw fail("invalid_argument", "no pending top-up of that txid is proved", { kind: "reason", reason: "no pending top-up of that txid is proved" });
      if (c.proves === "nothing") throw fail("platform.unavailable", "fixture: no proved state");
      if (c.proves === "unused") {
        c.pending = c.pending.map((p) => (p === row ? { ...p, consumptionUnknown: false } : p));
        throw fail("credits.top_up_pending", "a top-up is pending", { kind: "txid", txid });
      }
      c.pending = c.pending.filter((p) => p !== row);
      changed(ctx, walletId);
      return null;
    },
  };
}
