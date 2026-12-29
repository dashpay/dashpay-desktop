// C-funding F16, F17, F19: the "Pay with" step's rows and their reasons, and the fixture's Shielded quote.

import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import type { ShieldedCheckName, ShieldedReadiness, UnrecordedSpend } from "../api/generated/types";
import { appError } from "../onboarding/testWorld";
import { costs, platformQuote, SHIELDED_DENOMINATION, shieldedQuote, shieldedReadiness } from "../fixture/registration";
import { noIdentity } from "../fixture/dashpay";
import { newPlatformWorld } from "../fixture/pending";
import { newShieldedWorld, type ShieldedWorld } from "../fixture/shielded";
import { FIXTURE_NOW, secs } from "../fixture/wallet";
import { dashpayKeys, platformSourceOf } from "./queries";
import { READINESS_FAILED, SHIELDED_NOT_OFFERED } from "./status";
import { LIVE_SOURCES, PAY_WITH_COPY, PRIVACY_COPY, payWithRows, platformFunds, platformReason, privacyHeading, privacyStep, shieldedReason, type PayWithInputs, type PaySource } from "./payWith";

const amount = (duffs: number) => `${duffs / 1e8} Dash`;
const clock = (secs: number) => `T${secs}`;
const CHECKS: ShieldedCheckName[] = ["poolActive", "featureOn", "denomination", "balance", "noUnsettledSpend", "synced", "rested", "poolSize"];

/** Every check ready but `failed`. */
const readiness = (failed: ShieldedCheckName | null, readyAt: number | null = null): ShieldedReadiness => ({
  denomination: "3000000000",
  checks: CHECKS.map((check) => ({ check, ready: check !== failed })),
  readyAt,
  poolNotes: failed === "poolSize" ? 120 : null,
  poolRequired: 250,
  change: "7000000000",
});

const inputs = (i: Partial<PayWithInputs> = {}): PayWithInputs => ({
  core: { availableDuffs: 10e8, totalDuffs: 3_002_260 },
  platformDuffs: 5e8,
  platform: { quote: platformQuote("alice-77", newPlatformWorld(), false, noIdentity()) },
  shieldedDuffs: 2e8,
  readiness: readiness(null),
  amount,
  clock,
  discreet: false,
  ...i,
});

const reasons = (i: PayWithInputs) => Object.fromEntries(payWithRows(i).map((r) => [r.source, r.reason]));

describe("Pay with rows (F19)", () => {
  it("lists Dash wallet, Platform and Shielded with their balances", () => {
    const rows = payWithRows(inputs());
    expect(rows.map((r) => [r.source, r.label, r.balance])).toEqual([
      ["core", PAY_WITH_COPY.core, "10 Dash"],
      ["platform", PAY_WITH_COPY.platform, "5 Dash"],
      ["shielded", PAY_WITH_COPY.shielded, "2 Dash"],
    ]);
  });

  it("shows no balance in discreet mode or while unread", () => {
    expect(payWithRows(inputs({ discreet: true })).map((r) => r.balance)).toEqual([null, null, null]);
    expect(payWithRows(inputs({ core: null, platformDuffs: null, shieldedDuffs: null })).map((r) => r.balance)).toEqual([null, null, null]);
  });

  it("Dash wallet, Platform and Shielded are offered; a source this build cannot start says so", () => {
    expect(LIVE_SOURCES).toEqual(new Set(["core", "platform", "shielded"]));
    expect(reasons(inputs())).toEqual({ core: null, platform: null, shielded: null });
    expect(reasons(inputs({ live: new Set<PaySource>(["core"]) }))).toEqual({ core: null, platform: PAY_WITH_COPY.notOffered, shielded: PAY_WITH_COPY.notOffered });
  });

  it("F9: Platform's reason is its quote's refusal", () => {
    const refused = (code: Parameters<typeof appError>[0], data: Parameters<typeof appError>[1] = null) => reasons(inputs({ platform: { error: appError(code, data) } })).platform;
    // The planned debit, rounded up to a duff.
    expect(refused("platform.insufficient_credits", { kind: "credits", needed: "2126000001", available: "5" })).toBe(PAY_WITH_COPY.short("0.02126001 Dash"));
    expect(refused("credits.move_pending", { kind: "artifact", artifact: "m1" })).toBe(PAY_WITH_COPY.movePending);
    // Mainnet's flag, and a network without Platform.
    expect(refused("platform.feature_off", { kind: "feature", feature: "platform_registration" })).toBe(PAY_WITH_COPY.notOffered);
    expect(refused("platform.unavailable")).toBe("Dash Platform did not answer. Try again.");
    expect(platformReason(undefined, amount)).toBe("Reading your balances…");
  });

  it("a refusal of the Platform quote is an answer; a read that failed keeps the last one", () => {
    const quote = platformQuote("alice-77", newPlatformWorld(), false, noIdentity());
    const error = appError("credits.move_pending", { kind: "artifact", artifact: "m1" });
    const failed = appError("platform.unavailable");
    expect(platformSourceOf({ data: undefined, isFetched: false, error: null })).toBeUndefined();
    expect(platformSourceOf({ data: { quote }, isFetched: true, error: failed })).toEqual({ quote });
    expect(platformSourceOf({ data: { error }, isFetched: true, error: failed })).toEqual({ error });
    expect(platformSourceOf({ data: undefined, isFetched: true, error: failed })).toEqual({ error: failed });
    expect(reasons(inputs({ platform: { error } })).platform).toBe(PAY_WITH_COPY.movePending);
    for (const e of [appError("platform.insufficient_credits"), appError("platform.feature_off")]) expect(platformFunds({ error: e })).toBe("no");
    // Another move is checked before the balance: it says nothing of the amount.
    for (const e of [error, failed, appError("platform.timeout"), new Error("?"), null]) expect(platformFunds({ error: e })).toBe("unknown");
  });

  it("Dash wallet short of the quote names the least it needs", () => {
    expect(reasons(inputs({ core: { availableDuffs: 1_000, totalDuffs: 3_002_260 } })).core).toBe(PAY_WITH_COPY.short("0.0300226 Dash"));
  });

  it("mixed Dash says that username funding needs unmixed Dash", () => {
    expect(reasons(inputs({ core: { availableDuffs: 1_000, totalDuffs: 3_002_260 }, coreMixedDuffs: 3_002_260 })).core).toBe(PAY_WITH_COPY.unmixed);
    expect(PAY_WITH_COPY.unmixed).toContain("Only unmixed Dash can pay for a username");
  });

  it("keeps the price-only reason in discreet mode", () => {
    expect(reasons(inputs({ core: { availableDuffs: 1_000, totalDuffs: 3_002_260 }, coreMixedDuffs: 3_002_260, discreet: true })).core).toBe(PAY_WITH_COPY.short("0.0300226 Dash"));
  });

  it("Shielded not offered here says so over any readiness reason; offered, its readiness reason", () => {
    expect(reasons(inputs({ readiness: readiness("balance"), live: new Set<PaySource>(["core"]) })).shielded).toBe(PAY_WITH_COPY.notOffered);
    expect(reasons(inputs({ readiness: readiness("balance") })).shielded).toBe(PAY_WITH_COPY.short("0.03 Dash"));
  });
});

describe("Shielded readiness reasons (F16, F17)", () => {
  const reason = (r: ShieldedReadiness | null) => shieldedReason(r, amount, clock);

  it("each failed check has its one reason, in the engine's order", () => {
    expect(reason(readiness(null))).toBeNull();
    expect(reason(null)).toBeNull();
    for (const check of ["poolActive", "featureOn", "denomination"] as const) expect(reason(readiness(check))).toBe(PAY_WITH_COPY.notOffered);
    expect(reason(readiness("balance"))).toBe(PAY_WITH_COPY.short("0.03 Dash"));
    expect(reason(readiness("noUnsettledSpend"))).toBe(PAY_WITH_COPY.unsettled);
    expect(reason(readiness("synced"))).toBe(PAY_WITH_COPY.syncing);
    expect(reason(readiness("rested", 1_700_000_000))).toBe(PAY_WITH_COPY.resting("T1700000000"));
    expect(reason(readiness("poolSize"))).toBe(PAY_WITH_COPY.syncing);
    // The first failure wins.
    const two = readiness("synced");
    two.checks = two.checks.map((c) => (c.check === "noUnsettledSpend" ? { ...c, ready: false } : c));
    expect(reason(two)).toBe(PAY_WITH_COPY.unsettled);
  });

  it("notes not rested with no time read (clock unknown, first scan running) say syncing", () => {
    expect(reason(readiness("rested", null))).toBe(PAY_WITH_COPY.syncing);
  });

  it("an unsettled spend that is a hold says so and offers no Try again", () => {
    const hold = { count: 1, credits: "30000000000", duffs: 30_000_000 };
    const held = shieldedReason(readiness("noUnsettledSpend"), amount, clock, hold);
    expect(held).toBe(PAY_WITH_COPY.held);
    expect(held).toBe("Part of your Shielded balance is held by an earlier payment that may still go through. You can pay from Shielded once it settles.");
    expect(held).not.toMatch(/try again/i);
    // A listed spend that holds nothing (a scan saw its notes spent) is still settling.
    expect(shieldedReason(readiness("noUnsettledSpend"), amount, clock, null)).toBe(PAY_WITH_COPY.unsettled);
    // The row says the same once Shielded is offered, and only for that check.
    const live = new Set<PaySource>(["core", "shielded"]);
    expect(reasons(inputs({ readiness: readiness("noUnsettledSpend"), shieldedHold: hold, live })).shielded).toBe(PAY_WITH_COPY.held);
    expect(reasons(inputs({ readiness: readiness("noUnsettledSpend"), shieldedHold: null, live })).shielded).toBe(PAY_WITH_COPY.unsettled);
    expect(reasons(inputs({ readiness: readiness("synced"), shieldedHold: hold, live })).shielded).toBe(PAY_WITH_COPY.syncing);
    expect(reasons(inputs({ readiness: readiness("noUnsettledSpend"), shieldedHold: hold, live: new Set<PaySource>(["core", "platform"]) })).shielded).toBe(PAY_WITH_COPY.notOffered);
  });

  it("a balance short only because of a hold says the hold, not Not enough", () => {
    // The denomination is 3000000000 credits (3,000,000 duffs).
    const hold = (credits: string) => ({ count: 1, credits, duffs: Number(BigInt(credits) / 1000n) });
    const short = PAY_WITH_COPY.short("0.03 Dash");
    expect(shieldedReason(readiness("balance"), amount, clock, hold("2000000000"), 1_000_000)).toBe(PAY_WITH_COPY.held);
    expect(shieldedReason(readiness("balance"), amount, clock, hold("1999999999"), 1_000_000)).toBe(short);
    expect(shieldedReason(readiness("balance"), amount, clock, null, 1_000_000)).toBe(short);
    expect(shieldedReason(readiness("balance"), amount, clock, hold("2000000000"), null)).toBe(short);
    const live = new Set<PaySource>(["core", "shielded"]);
    expect(reasons(inputs({ readiness: readiness("balance"), shieldedDuffs: 1_000_000, shieldedHold: hold("2000000000"), live })).shielded).toBe(PAY_WITH_COPY.held);
  });
});

describe("the fixture's Shielded quote", () => {
  const world = (w: Partial<ShieldedWorld> = {}): ShieldedWorld => ({ ...newShieldedWorld(), ...w });
  const failed = (w: ShieldedWorld | undefined) => shieldedReadiness(w).checks.find((c) => !c.ready)?.check ?? null;

  it("reads the Shielded world as the engine's readiness does", () => {
    expect(failed(world())).toBeNull();
    expect(failed(undefined)).toBe("poolActive");
    expect(failed(world({ balance: "1000" }))).toBe("balance");
    expect(failed(world({ scanning: true }))).toBe("synced");
    const later = secs(FIXTURE_NOW) + 600;
    expect(shieldedReadiness(world({ restingUntil: later }))).toMatchObject({ readyAt: later });
    expect(failed(world({ restingUntil: later }))).toBe("rested");
    // A deadline passed no longer holds the notes.
    expect(shieldedReadiness(world({ restingUntil: secs(FIXTURE_NOW) - 1 }))).toMatchObject({ readyAt: null });
    expect(failed(world({ restingUntil: secs(FIXTURE_NOW) - 1 }))).toBeNull();
    expect(failed(world({ active: false }))).toBe("poolActive");
    expect(failed(world({ unrecorded: [{} as UnrecordedSpend] }))).toBe("noUnsettledSpend");
    expect(failed(world({ held: [{ activityId: "sh-held-1", transition: "00", credits: "0" }] }))).toBe("noUnsettledSpend");
    // The pool's floor: an unknown count passes; a small one is checked last.
    expect(shieldedReadiness(world())).toMatchObject({ poolNotes: null, poolRequired: 250 });
    expect(failed(world({ poolNotes: 249 }))).toBe("poolSize");
    expect(failed(world({ poolNotes: 250 }))).toBeNull();
    expect(failed(world({ poolTooSmall: true }))).toBe("poolSize");
  });

  it("counts the change the create's notes hold above the denomination", () => {
    expect(shieldedReadiness(world({ balance: "10000000000", notes: undefined })).change).toBe("7000000000");
    expect(shieldedReadiness(world({ balance: "3000000000", notes: undefined })).change).toBe("0");
    expect(shieldedReadiness(world({ balance: "1000", notes: undefined })).change).toBeNull();
  });

  it("asks nothing in duffs and a grant for the denomination, which pays the name too", () => {
    const quote = shieldedQuote("alice-77", world());
    const maxCredits = String(SHIELDED_DENOMINATION);
    expect(quote).toMatchObject({ totalDuffs: 0, availableDuffs: 0, grant: { maxDuffs: 0, maxCredits } });
    expect(quote.writesCredits).toBe(String(costs("alice-77").credits));
    expect(shieldedQuote("alice-77", undefined).grant.maxCredits).toBe("0");
  });

  it("counts the temporary name in what the identity writes, as the start does", () => {
    const quote = shieldedQuote("alice", world({ balance: String(SHIELDED_DENOMINATION), notes: undefined }), "alice2");
    expect(quote.readiness?.denomination).toBe("25000000000");
    expect(quote.readiness?.checks.find((c) => c.check === "balance")?.ready).toBe(false);
    expect(quote.grant.maxCredits).toBe("25000000000");
    expect(BigInt(quote.writesCredits)).toBeGreaterThan(costs("alice").credits);
  });
});

describe("the Shielded readiness quote's cache key", () => {
  it("is under the wallet's quotes and is no username's", async () => {
    const client = new QueryClient();
    client.setQueryData(dashpayKeys.shieldedReadiness("w"), "shielded");
    for (const label of ["shielded", "funding"]) expect(client.getQueryData(dashpayKeys.labelQuote("w", label))).toBeUndefined();
    await client.invalidateQueries({ queryKey: dashpayKeys.quote("w") });
    expect(client.getQueryState(dashpayKeys.shieldedReadiness("w"))?.isInvalidated).toBe(true);
  });
});


describe("Make your username private (F19, mobile parity)", () => {
  const step = (i: Partial<PayWithInputs> = {}) => privacyStep(inputs(i));
  const sources = (i: Partial<PayWithInputs> = {}) => {
    const s = step(i);
    if (s.kind !== "sources") throw new Error(`a ${s.kind} step`);
    return s;
  };
  const tip = (i: Partial<PayWithInputs> = {}) => {
    const s = step(i);
    if (s.kind !== "tip") throw new Error(`a ${s.kind} step`);
    return s;
  };

  it("selects Shielded when it can pay", () => {
    const s = sources();
    expect(s.rows.map((r) => r.source)).toEqual(["shielded", "core"]);
    expect(s.preselect).toBe("shielded");
  });

  it("offers Shielded and the Dash wallet on mainnet, where Platform cannot pay", () => {
    const s = sources({ live: new Set(["core", "shielded"]) });
    expect(s.rows.map((r) => r.source)).toEqual(["shielded", "core"]);
    expect(s.preselect).toBe("shielded");
    expect(s.platform).toBeNull();
  });

  it("offers only the Dash wallet with both others turned off, even with an available private quote", () => {
    const s = sources({ live: new Set(["core"]) });
    expect(s.rows.map((r) => r.source)).toEqual(["core"]);
    expect(s.preselect).toBe("core");
    expect(s.platform).toBeNull();
  });

  it("opens on the Dash wallet where it is the only one listed, once its price is read; never one that cannot pay", () => {
    const alone = { live: new Set<PaySource>(["core"]) };
    expect(sources({ ...alone, core: null }).preselect).toBeNull();
    expect(step({ ...alone, core: { availableDuffs: 0, totalDuffs: 3_002_260 } }).kind).toBe("short");
    // A network that takes no private payment lists no Shielded either.
    expect(sources({ readiness: SHIELDED_NOT_OFFERED })).toMatchObject({ rows: [{ source: "core" }], preselect: "core" });
  });

  it("a failed readiness quote lists Shielded with why beside the Dash wallet, never a step stuck loading", () => {
    const failed = { readiness: READINESS_FAILED };
    expect(sources(failed)).toMatchObject({ rows: [{ source: "shielded", reason: "Dash Platform did not answer. Try again." }, { source: "core", reason: null }], preselect: null });
    expect(sources({ ...failed, shieldedClosed: true }).rows[0].reason).toBe("Shielded couldn't open");
    expect(sources({ ...failed, live: new Set<PaySource>(["core"]) }).rows.map((r) => r.source)).toEqual(["core"]);
    expect(step({ readiness: null }).kind).toBe("loading");
  });

  it("offers Platform behind Advanced only when its quote can pay (refused on mainnet)", () => {
    expect(sources().platform?.source).toBe("platform");
    expect(sources({ platform: { error: appError("platform.feature_off", { kind: "feature", feature: "platform_registration" }) } }).platform).toBeNull();
    expect(sources({ platform: undefined }).platform).toBeNull();
  });

  it("shows a tip card instead of the sources while Shielded cannot pay, each state its copy", () => {
    const nothing = tip({ readiness: readiness("balance"), shieldedDuffs: 0 });
    expect(nothing.tip).toEqual({ kind: "nothing", ...PRIVACY_COPY.tip.nothing("0.03 Dash") });
    expect(nothing.tip.text).toBe(
      "Paying privately takes at least 0.03 Dash in Shielded. Move it there, then wait a few hours.",
    );
    const partly = tip({ readiness: readiness("balance"), shieldedDuffs: 1_000_000 });
    expect(partly.tip.title).toBe("Not enough shielded funds");
    expect(partly.tip.text).toBe("Your Shielded balance has 0.01 Dash of the 0.03 Dash needed. Add 0.02 Dash more, then wait a few hours.");
    const resting = tip({ readiness: readiness("rested", 1_700_000_000) });
    expect(resting.tip).toMatchObject({ kind: "resting", title: "Funds are resting" });
    expect(resting.tip.text).toBe("Your Shielded funds are ready around T1700000000. Creating your username before then links it to where they came from.");
    const pool = tip({ readiness: readiness("poolSize") });
    expect(pool.tip).toMatchObject({ kind: "pool", title: "Privacy pool too small" });
    expect(pool.tip.text).toBe(
      "Not enough people use Shielded yet for a private payment (120 of 250). Try again later.",
    );
    expect(tip({ readiness: readiness("noUnsettledSpend") }).tip).toMatchObject({ kind: "wait", text: PAY_WITH_COPY.unsettled });
    expect(tip({ readiness: readiness("synced") }).tip).toMatchObject({ kind: "wait", text: PAY_WITH_COPY.syncing });
  });

  it("with the Dash wallet short too, never suggests shielding: Platform pays, or nothing can", () => {
    const poor = { core: { availableDuffs: 0, totalDuffs: 3_002_260 }, readiness: readiness("balance"), shieldedDuffs: 0 };
    const refused = { error: appError("platform.insufficient_credits", { kind: "credits", needed: "1", available: "0" }) };
    for (const i of [poor, { ...poor, core: { availableDuffs: 1_500_000, totalDuffs: 3_002_260 }, shieldedDuffs: 2_000_000 }, { ...poor, readiness: SHIELDED_NOT_OFFERED }, { ...poor, live: new Set<PaySource>(["core", "shielded"]) }, { ...poor, live: new Set<PaySource>(["core"]) }]) {
      const s = step({ ...i, platform: refused });
      expect(s.kind).toBe("short");
      expect(privacyHeading(s)).toEqual({ title: "Pay for your username" });
    }
    const platform = sources(poor);
    expect(platform.rows.map((r) => r.source)).toEqual(["platform"]);
    // Its payment is public: the user picks it.
    expect(platform.preselect).toBeNull();
    expect(step({ ...poor, platform: undefined }).kind).toBe("loading");
    expect(step({ ...poor, readiness: null }).kind).toBe("loading");
    // A Platform balance that could not be read is no refusal: both, and why neither can pay now.
    expect(sources({ ...poor, platform: { error: appError("platform.unavailable") } })).toMatchObject({ rows: [{ source: "core" }, { source: "platform", reason: "Dash Platform did not answer. Try again." }], preselect: null });
    // Nor is a Shielded one: it is listed with that, beside whatever can pay.
    const unread = { ...poor, readiness: READINESS_FAILED };
    const why = { source: "shielded", reason: "Dash Platform did not answer. Try again." };
    expect(sources({ ...unread, platform: refused })).toMatchObject({ rows: [why, { source: "core" }], preselect: null });
    expect(sources(unread)).toMatchObject({ rows: [why, { source: "platform" }], preselect: null });
    expect(sources({ ...unread, platform: { error: appError("platform.unavailable") } }).rows.map((r) => r.source)).toEqual(["shielded", "core", "platform"]);
    expect(step({ ...unread, platform: refused, live: new Set<PaySource>(["core"]) }).kind).toBe("short");
    // Enough in Shielded that has to wait: the wait, with nothing to shield or pay from the Dash wallet.
    for (const check of ["rested", "poolSize", "noUnsettledSpend"] as const) expect(tip({ ...poor, readiness: readiness(check, 1_700_000_000), shieldedDuffs: 2e8, platform: refused }).corePays).toBe(false);
    expect(tip({ readiness: readiness("balance"), shieldedDuffs: 0 }).corePays).toBe(true);
    expect(sources({ ...poor, readiness: readiness(null), shieldedDuffs: 2e8 }).preselect).toBe("shielded");
  });

  it("Shield your funds first waits while the funds rest or the pool is too small", () => {
    expect(tip({ readiness: readiness("rested", 1_700_000_000) }).shieldFirst).toBe(false);
    expect(tip({ readiness: readiness("poolSize") }).shieldFirst).toBe(false);
    expect(tip({ readiness: readiness("balance"), shieldedDuffs: 0 }).shieldFirst).toBe(true);
    expect(tip({ readiness: readiness("balance"), shieldedDuffs: 1_000_000 }).shieldFirst).toBe(true);
    expect(tip({ readiness: readiness("synced") }).shieldFirst).toBe(true);
  });

  it("discreet mode shows the price but no balance in a part-shielded tip", () => {
    const partly = tip({ readiness: readiness("balance"), shieldedDuffs: 1_000_000, discreet: true });
    expect(partly.tip.title).toBe("Not enough shielded funds");
    expect(partly.tip.text).not.toContain("0.01 Dash");
    expect(partly.tip.text).toContain("0.03 Dash");
  });

  it("a network without Shielded lists Dash wallet alone; an unread readiness waits", () => {
    for (const check of ["poolActive", "featureOn", "denomination"] as const) expect(sources({ readiness: readiness(check) }).rows.map((r) => r.source)).toEqual(["core"]);
    expect(sources({ live: new Set<PaySource>(["core"]) }).rows.map((r) => r.source)).toEqual(["core"]);
    expect(step({ readiness: null }).kind).toBe("loading");
  });

  it("drops the privacy pitch only when Shielded is not offered at all", () => {
    const plain = { title: "Pay for your username" };
    const privacy = { title: PRIVACY_COPY.title };
    expect(PRIVACY_COPY.titleNoShielded).toBe("Pay for your username");
    for (const check of ["poolActive", "featureOn", "denomination"] as const) expect(privacyHeading(step({ readiness: readiness(check) }))).toEqual(plain);
    expect(privacyHeading(step({ readiness: READINESS_FAILED }))).toEqual(privacy);
    expect(privacyHeading(step({ live: new Set<PaySource>(["core"]) }))).toEqual(plain);
    expect(privacyHeading(step())).toEqual(privacy);
    expect(privacyHeading(step({ readiness: null }))).toEqual(privacy);
    expect(privacyHeading(step({ readiness: readiness("balance"), shieldedDuffs: 0 }))).toEqual(privacy);
    expect(privacyHeading(step({ readiness: readiness("balance"), shieldedDuffs: 1_000_000 }))).toEqual(privacy);
    expect(privacyHeading(step({ readiness: readiness("rested", 1_700_000_000) }))).toEqual(privacy);
    expect(privacyHeading(step({ readiness: readiness("poolSize") }))).toEqual(privacy);
    expect(privacyHeading(step({ readiness: readiness("noUnsettledSpend") }))).toEqual(privacy);
    expect(privacyHeading(step({ readiness: readiness("synced") }))).toEqual(privacy);
  });
});
