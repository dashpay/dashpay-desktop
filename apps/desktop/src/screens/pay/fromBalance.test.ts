import { afterEach, describe, expect, it, vi } from "vitest";
import { isValidElement, type ReactElement, type ReactNode } from "react";
import type { ShieldedSpendOutcome, ContactActivityItem, ContactDetailInfo, ContactPayQuoteInfo, PaymentLockInfo, PlatformActivity } from "../../api/generated/types";
import { resetShielded, shieldedEstimate, shieldedFor } from "../../shielded/flow";
import { appError, WALLET_A } from "../../onboarding/testWorld";
import { fakeVault } from "../../tools/testApi";
import { chosenReason, ContactPayFlow, coreRowDuffs, fromErrorText, fromRows, liveSources, outcomeText, plainOffer, totalText, type FromInputs } from "./fromBalance";

/** The words a rich message renders, and whether a verbatim name is among them. */
function plain(node: ReactNode): string {
  if (Array.isArray(node)) return node.map(plain).join("");
  if (isValidElement(node)) return plain((node as ReactElement<{ children?: ReactNode }>).props.children);
  return node == null || typeof node === "boolean" ? "" : String(node);
}
function namesItself(node: ReactNode): boolean {
  if (Array.isArray(node)) return node.some(namesItself);
  if (!isValidElement(node)) return false;
  const el = node as ReactElement<{ className?: string; children?: ReactNode }>;
  return el.props.className === "verbatim" || namesItself(el.props.children);
}

const amount = (d: number) => `${d / 1e8} tDASH`;
const credits = (c: string) => amount(Number(BigInt(c) / 1000n));
const base: FromInputs = { coreDuffs: 5e8, mixedDuffs: 1e8, mixedAvailable: 1e8, shielded: 2e8, platform: 3e8, amount, discreet: false, acceptsToo: false };

it("Shielded says how much of it one payment can move, and only while that is less than it holds", () => {
  const says = (shielded: number, shieldedMost: number) => fromRows({ ...base, shielded, shieldedMost }).find((r) => r.source === "shielded")!.balance;
  expect(says(2e8, 1e8)).toBe("1 of 2 tDASH");
  expect(says(1e8, 2e8)).toBe("1 tDASH");
  expect(says(0, 0)).toBe("0 tDASH");
});

describe("the From step for a payment to a username", () => {
  const address = { ...base, directAddress: true };
  const reasons = (i: FromInputs) => Object.fromEntries(fromRows(i).map((r) => [r.source, [r.reason, r.next ?? null]]));

  it("every balance whose own kind of address they publish pays, whatever is picked now", () => {
    const published = { core: "yCore", platform: "tdash1platform", shielded: "tdash1zshielded" };
    for (const dest of ["core", "shielded", "platform"] as const)
      expect(reasons({ ...address, dest, payUser: published })).toEqual({ core: [null, null], mixed: [null, null], shielded: [null, null], platform: [null, null] });
  });

  it("a balance that cannot pay them names the balance that does, and the move into it; Shielded pays their Dash address too", () => {
    const shieldedOnly = { core: null, platform: null, shielded: "tdash1zshielded" };
    const why = "This username is paid from your Shielded balance. Move funds there first.";
    expect(reasons({ ...address, dest: "shielded", payUser: shieldedOnly })).toEqual({
      core: [null, null], mixed: [why, "mixedToShielded"], shielded: [null, null], platform: [why, "platformToShielded"],
    });
    const coreOnly = { core: "yCore", platform: null, shielded: null };
    const toCore = "This username is paid from your Dash wallet. Move funds there first.";
    expect(reasons({ ...address, dest: "core", payUser: coreOnly })).toEqual({
      core: [null, null], mixed: [null, null], shielded: [null, null], platform: [toCore, "platformToCore"],
    });
  });

  it("Mixed, which reaches Platform only through Shielded, says so", () => {
    const platformOnly = { core: null, platform: "tdash1platform", shielded: null };
    expect(reasons({ ...address, dest: "platform", payUser: platformOnly }).mixed).toEqual([
      "Mixed funds can't go to Platform directly. Move them to Shielded first, then to Platform.", "mixedToShielded",
    ]);
  });

  it("the Dash wallet pays their Shielded address when they publish no Dash one; Platform alone it cannot pay", () => {
    expect(reasons({ ...address, dest: "shielded", payUser: { core: null, platform: null, shielded: "tdash1zshielded" } }).core).toEqual([null, null]);
    expect(reasons({ ...address, dest: "platform", payUser: { core: null, platform: "tdash1platform", shielded: null } }).core).toEqual([
      "This username is paid from your Platform balance. Move funds there first.", "coreToPlatform",
    ]);
  });
});

describe("a Platform address Platform pays no more", () => {
  const old = "This Platform address is too old to receive. Ask for a new one.";
  const said = (over: Partial<FromInputs>) => fromRows({ ...base, dest: "platform", platformEnded: true, ...over }).map((r) => [r.source, r.reason, r.next ?? null]);

  it("is refused from every other balance with no move offered first", () => {
    const rows = said({ directAddress: true });
    expect(rows).toHaveLength(4);
    for (const [source, reason, next] of rows) expect([reason, next], String(source)).toEqual([source === "platform" ? null : old, null]);
  });

  it("is refused the same for a username that publishes only it", () => {
    const rows = said({ directAddress: false, payUser: { core: null, platform: "tdash1platform", shielded: null } });
    for (const [source, reason, next] of rows) expect([reason, next], String(source)).toEqual([source === "platform" ? null : old, null]);
  });
});

describe("the From step (C-funding P16)", () => {
  it("shows the hand-picked coins in the Dash wallet row under coin control, the plain pool otherwise", () => {
    expect(fromRows({ ...base, coreDuffs: coreRowDuffs(true, 1e8, 5e8) })[0]).toMatchObject({ source: "core", balance: "1 tDASH" });
    expect(fromRows({ ...base, coreDuffs: coreRowDuffs(false, 1e8, 5e8) })[0]).toMatchObject({ source: "core", balance: "5 tDASH" });
    expect(coreRowDuffs(true, undefined, 5e8)).toBeUndefined();
  });

  it("lists Mixed separately and explains when none of it can pay", () => {
    expect(fromRows({ ...base, mixedDuffs: 2e8, mixedAvailable: 1e8 })[1]).toMatchObject({
      source: "mixed", balance: "2 tDASH", detail: "1 tDASH available to send", reason: null,
    });
    expect(fromRows({ ...base, mixedDuffs: 0, mixedAvailable: 0, chosen: "mixed" })[1]).toMatchObject({
      source: "mixed", reason: "No fully mixed funds available to send.",
    });
  });

  it("lists Mixed on a phone only while it can send something, says why it cannot, or is the choice: never \"Mixed 0.00\"", () => {
    const sources = (i: Partial<FromInputs>) => fromRows({ ...base, compact: true, ...i }).map((r) => r.source);
    expect(sources({ mixedDuffs: 0, mixedAvailable: 0 })).toEqual(["core", "shielded", "platform"]);
    // A balance held after mixing that none of can be sent: in CoinJoin (said under the Dash wallet), not a source.
    expect(sources({ mixedDuffs: 4e8, mixedAvailable: 0, mixedHeld: 4e8 })).toEqual(["core", "shielded", "platform"]);
    // Its read failed, or waits with a balance there: listed (it says why, or is read soon).
    expect(sources({ mixedDuffs: 4e8, mixedAvailable: undefined, mixedFailed: true })).toEqual(["core", "mixed", "shielded", "platform"]);
    expect(sources({ mixedDuffs: 4e8, mixedAvailable: undefined })).toEqual(["core", "mixed", "shielded", "platform"]);
    expect(sources({ mixedDuffs: 0, mixedAvailable: 0, chosen: "mixed" })).toEqual(["core", "mixed", "shielded", "platform"]);
    expect(sources({ mixedDuffs: 4e8, mixedAvailable: 1e8 })).toEqual(["core", "mixed", "shielded", "platform"]);
    // A window lists its four tiles always.
    expect(fromRows({ ...base, mixedDuffs: 0, mixedAvailable: 0 }).map((r) => r.source)).toEqual(["core", "mixed", "shielded", "platform"]);
  });

  it("says why a Mixed balance none of which can be sent cannot pay, never that there are no mixed funds (#2085)", () => {
    // Listed as the choice: once picked, it says why it cannot pay.
    const mixed = (i: Partial<FromInputs>) => fromRows({ ...base, mixedDuffs: 4_200_042_000, chosen: "mixed", ...i })[1];
    expect(mixed({ mixedAvailable: 0, mixedHeld: 4_200_042_000 })).toMatchObject({
      balance: "42.00042 tDASH", reason: "None of your mixed coins can be sent right now. Some are held after mixing: Return to wallet on the CoinJoin page frees them.",
    });
    expect(mixed({ mixedAvailable: 0, mixedHeld: 0 }).reason).toBe("None of your mixed coins can be sent right now. They're confirming, locked, or in use.");
    expect(mixed({ mixedAvailable: undefined })).toMatchObject({ reason: null, detail: undefined });
    expect(mixed({ mixedAvailable: undefined, mixedFailed: true }).reason).toBe("Could not read what Mixed can send.");
    expect(mixed({ mixedAvailable: 1e8, mixedHeld: 4_100_042_000 })).toMatchObject({ reason: null, detail: "1 tDASH available to send" });
    expect(mixed({ mixedDuffs: 0, mixedAvailable: undefined }).reason).toBe("No fully mixed funds available to send.");
    expect(mixed({ mixedDuffs: 0, mixedAvailable: 0, mixedHeld: 40_000 }).reason).toBe("No fully mixed funds available to send.");
  });

  it("lists the four sources in order", () => {
    expect(fromRows(base).map((r) => [r.source, r.label, r.balance])).toEqual([
      ["core", "Dash wallet", "5 tDASH"],
      ["mixed", "Mixed", "1 tDASH"],
      ["shielded", "Shielded balance", "2 tDASH"],
      ["platform", "Platform balance", "3 tDASH"],
    ]);
  });

  it("lets every source be picked for every kind of address, and says how one that moves first pays it", () => {
    const rows = (dest?: "core" | "shielded" | "platform") =>
      fromRows({ ...base, mixedDuffs: 2e8, mixedAvailable: 2e8, directAddress: true, dest, recipientPool: dest === "core" ? undefined : dest }).map((r) => [r.source, r.reason, r.next ?? null]);
    // No address yet, or a Dash address: every source pays it (Shielded and Platform in two steps, Pay.tsx).
    expect(rows()).toEqual([["core", null, null], ["mixed", null, null], ["shielded", null, null], ["platform", null, null]]);
    expect(rows("core")).toEqual([["core", null, null], ["mixed", null, null], ["shielded", null, null], ["platform", null, null]]);
    expect(rows("shielded")).toEqual([
      ["core", null, null],
      ["mixed", "Mixed can't send to a Shielded address directly. Move funds to your Shielded balance, then send from there.", "mixedToShielded"],
      ["shielded", null, null],
      ["platform", "Platform balance can't send to a Shielded address directly. Move funds to your Shielded balance, then send from there.", "platformToShielded"],
    ]);
    expect(rows("platform")).toEqual([
      ["core", "Dash wallet can't send to a Platform address directly. Move funds to your Platform balance, then send from there.", "coreToPlatform"],
      ["mixed", "Mixed funds can't go to Platform directly. Move them to Shielded first, then to Platform.", "mixedToShielded"],
      ["shielded", "Shielded balance can't send to a Platform address directly. Move funds to your Platform balance, then send from there.", "shieldedToPlatform"],
      ["platform", null, null],
    ]);
    // A build that cannot spend from Shielded says so for an address too.
    expect(fromRows({ ...base, directAddress: true, dest: "core", shieldedSpendsOff: true })[2].reason).toBe("Not available in this version");
  });

  it("lists a source that cannot pay with its reason, never hides it", () => {
    const rows = fromRows({ ...base, platform: "absent", shielded: 0 });
    expect(rows.find((r) => r.source === "shielded")?.reason).toBe("No balance to send from.");
    expect(rows.find((r) => r.source === "platform")?.reason).toBe("No balance to send from.");
    expect(rows.find((r) => r.source === "core")?.reason).toBeNull();
    expect(rows).toHaveLength(4);
  });

  it("pays a contact from Shielded where this build can spend from it", () => {
    expect(fromRows(base).find((r) => r.source === "shielded")?.reason).toBeNull();
    expect(fromRows({ ...base, shieldedSpendsOff: false }).find((r) => r.source === "shielded")?.reason).toBeNull();
    expect(fromRows({ ...base, shieldedSpendsOff: true }).find((r) => r.source === "shielded")?.reason).toBe("Not available in this version");
  });

  it("offers Shielded but not Platform for a mainnet contact", () => {
    const rows = fromRows({ ...base, live: liveSources("mainnet") });
    expect(rows.map((r) => r.reason)).toEqual([null, null, null, "Not available on this network yet."]);
    expect(chosenReason(rows, "platform")).toBe("Not available on this network yet.");
    expect(chosenReason(rows, "shielded")).toBeNull();
    expect(fromRows({ ...base, live: liveSources("mainnet"), shieldedSpendsOff: true }).find((r) => r.source === "shielded")?.reason).toBe("Not available in this version");
    expect(fromRows({ ...base, live: liveSources("testnet") }).find((r) => r.source === "platform")?.reason).toBeNull();
    expect(fromRows({ ...base, live: liveSources("testnet") }).find((r) => r.source === "shielded")?.reason).toBeNull();
  });

  it("offers Platform on mainnet for a pasted Platform address: the engine sends address to address there", () => {
    const rows = fromRows({ ...base, live: liveSources("mainnet"), directAddress: true, recipientPool: "platform" });
    expect(rows.find((r) => r.source === "platform")?.reason).toBeNull();
    expect(chosenReason(rows, "platform")).toBeNull();
    expect(fromRows({ ...base, live: liveSources("mainnet"), directAddress: true, recipientPool: "shielded", dest: "shielded" }).find((r) => r.source === "platform")?.next).toBe("platformToShielded");
  });

  it("leaves Accept and pay to the Dash wallet", () => {
    expect(fromRows({ ...base, acceptsToo: true }).find((r) => r.source === "platform")?.reason).toBe("Accept and pay can only use your Dash wallet balance.");
  });

  it("says an empty balance has nothing to pay with, in MG's words", () => {
    expect(fromRows({ ...base, platform: 0 }).find((r) => r.source === "platform")?.reason).toBe("No balance to send from.");
    expect(fromRows({ ...base, platform: 0, acceptsToo: true }).find((r) => r.source === "platform")?.reason).toBe("Accept and pay can only use your Dash wallet balance.");
  });

  it("shows no balance in discreet mode or while unread", () => {
    expect(fromRows({ ...base, discreet: true }).map((r) => r.balance)).toEqual([null, null, null, null]);
    expect(fromRows({ ...base, platform: "loading" }).find((r) => r.source === "platform")).toMatchObject({ balance: null, reason: null });
  });

  it("never moves a choice to the Dash wallet: a source that can no longer pay gives its reason", () => {
    expect(chosenReason(fromRows(base), "platform")).toBeNull();
    // A balance read late, or refreshed to nothing, after Platform was chosen.
    expect(chosenReason(fromRows({ ...base, platform: "loading" }), "platform")).toBeNull();
    expect(chosenReason(fromRows({ ...base, platform: 0 }), "platform")).toBe("No balance to send from.");
    expect(chosenReason(fromRows({ ...base, shielded: 0 }), "shielded")).toBe("No balance to send from.");
    expect(chosenReason(fromRows({ ...base, platform: 0 }), "core")).toBeNull();
  });
});

describe("a Shielded payment waiting on a hold", () => {
  const HELD = "Part of your Shielded balance is held by an earlier payment that may still go through. You can send from Shielded once it settles.";
  const live = new Set(["core", "shielded", "platform"] as const);
  const hold = { count: 1, credits: "300000000000", duffs: 3e8 };
  const short = (needed: string, available: string) => appError("shielded.insufficient_funds", { kind: "credits", needed, available });

  it("an empty Shielded balance a hold took says so, not that there is nothing to pay with", () => {
    const shielded = (i: Partial<FromInputs>) => fromRows({ ...base, live, ...i }).find((r) => r.source === "shielded")?.reason;
    expect(shielded({ shielded: 0, shieldedHold: hold })).toBe(HELD);
    expect(shielded({ shielded: 0 })).toBe("No balance to send from.");
    expect(shielded({ shieldedHold: hold })).toBeNull();
    expect(shielded({ shielded: 0, shieldedHold: hold, acceptsToo: true })).toBe("Accept and pay can only use your Dash wallet balance.");
    expect(fromRows({ ...base, live, platform: 0, shieldedHold: hold }).find((r) => r.source === "platform")?.reason).toBe("No balance to send from.");
  });

  it("more notes than one move carries says how much fits", () => {
    const many = appError("shielded.too_many_notes", { kind: "spendNotes", notes: 7, max: 6, most: "59940000000" });
    expect(fromErrorText(appError("platform.grant_invalid"), "70000000000", credits)).toBe("The authorization expired. Send again.");
    expect(fromErrorText(many, "70000000000", credits)).toBe(`That's too many Shielded amounts for one move. Move up to ${credits("59940000000")} first, then the rest.`);
  });

  it("a shortfall the held amount would cover is the hold's, with no Try again", () => {
    const text = fromErrorText(short("400000000000", "200000000000"), "400000000000", credits, hold);
    expect(text).toBe(HELD);
    expect(text).not.toMatch(/try again/i);
    // More than the balance and the hold together, or no hold: the plain shortfall.
    expect(fromErrorText(short("600000000000", "200000000000"), "600000000000", credits, hold)).not.toBe(HELD);
    expect(fromErrorText(short("400000000000", "200000000000"), "400000000000", credits)).not.toBe(HELD);
  });
});

describe("a payment from a balance's copy (D-C5 Copy)", () => {
  it("says the outcome", () => {
    const sent = outcomeText("sent", "@bob");
    expect(plain(sent.text)).toBe("The payment is on its way to @bob’s wallet.");
    expect(namesItself(sent.text)).toBe(true);
    expect(outcomeText("pending", "@bob")).toEqual({ title: "Payment status unknown", text: "We couldn't confirm this payment. It may still go through. Don't pay again until it's settled." });
    expect(outcomeText("notSent", "@bob").title).toBe("Payment not sent");
  });

  it("names the minimum below it, and a pending Platform transfer", () => {
    const range = { code: "credits.withdrawal_out_of_range", message: "", data: { kind: "creditRange", min: "1190000", max: "50000000000000" } };
    expect(fromErrorText(range, "1000", credits)).toBe("The smallest payment from here is 0.0000119 tDASH. Send a smaller amount from your Dash wallet.");
    expect(fromErrorText({ code: "credits.move_pending", message: "", data: null }, "1", credits)).toBe("Another Platform transfer is still being confirmed. Try again when it is done.");
    expect(fromErrorText({ code: "platform.feature_off", message: "", data: null }, "1", credits)).toBe("Not available on this network yet.");
  });

  it("says a Shielded refusal in Shielded's words, never as a bare code", () => {
    const err = (code: string, data: Record<string, unknown> | null = null) => ({ code, message: "", data }) as never;
    const below = fromErrorText(err("shielded.below_minimum", { kind: "number", value: 1_000_000_000 }), "1000", credits);
    expect(below).toContain("0.01 tDASH");
    expect(fromErrorText(err("shielded.insufficient_funds", { kind: "credits", needed: "20000000000", available: "10000000000" }), "20000000000", credits)).toContain("0.1 tDASH");
    for (const code of ["shielded.insufficient_funds", "shielded.below_minimum", "shielded.not_synced", "shielded.pool_too_small", "shielded.spend_refused", "shielded.unrecorded_spend"]) {
      expect(fromErrorText(err(code), "1000", credits)).not.toContain(code);
    }
    expect(fromErrorText(err("shielded.unrecorded_spend"), "1000", credits)).toBe("A shielded payment from before the restart may still go through. Confirm to send anyway.");
  });

  it("names no amount a masked formatter hides (discreet mode)", () => {
    const short = { code: "platform.insufficient_credits", message: "", data: { kind: "credits", needed: "10002000000", available: "4000000000" } };
    expect(fromErrorText(short, "10000000000", credits)).toContain("0.04 tDASH");
    const masked = fromErrorText(short, "10000000000", () => "••••");
    expect(masked).not.toMatch(/\d\.\d/);
    expect(masked).toContain("••••");
  });
});

const QUOTE: ContactPayQuoteInfo = { source: "platform", credits: "10000000000", expectedDuffs: 9_999_774, feeCredits: "2000000", grant: { maxDuffs: 0, maxCredits: "10006000000" } };
const SHIELDED_QUOTE: ContactPayQuoteInfo = { ...QUOTE, source: "shielded", feeCredits: "41000000", grant: { maxDuffs: 0, maxCredits: "10041000000" } };

const noContactReads = { dashpayContact: vi.fn(() => Promise.resolve(null)), contactActivity: vi.fn(() => Promise.resolve({ items: [], nextCursor: null })) };

function payFlow(contactPay: () => Promise<never>, lock = { encrypted: false }, platformActivity: () => Promise<PlatformActivity[] | null> = () => Promise.resolve([])) {
  const vault = fakeVault(lock);
  return new ContactPayFlow({ ...vault.api, ...noContactReads, contactPay: vi.fn(contactPay), platformActivity: vi.fn(platformActivity) }, WALLET_A, "me", "bob");
}

const payout = (over: Partial<PlatformActivity>): PlatformActivity =>
  ({ id: "move-9", kind: "contactPayment", state: "done", credits: "10002000000", address: null, to: null, expectedDuffs: 9_999_774, feeCredits: "2000000", at: 0, mayLand: false, estimated: false, contact: { identity: "bob", username: null, displayName: null, avatarUrl: null }, ...over }) as PlatformActivity;

/** Activity reads as a payment meets them: nothing as it starts, `rows` from then on. */
const readsAfterPaying = (rows: PlatformActivity[]) => {
  let reads = 0;
  return () => Promise.resolve(reads++ === 0 ? [] : rows);
};

describe("a payment from a balance's flow", () => {
  // A payment from Shielded marks an outside spend (shielded/flow.ts): forget it after each test.
  afterEach(() => resetShielded());

  it.each([QUOTE, SHIELDED_QUOTE])("asks for a grant for this very payment from $source", async (quote) => {
    const vault = fakeVault({ encrypted: false });
    const authorize = vi.fn(vault.api.authorize);
    const flow = new ContactPayFlow({ ...vault.api, ...noContactReads, authorize, contactPay: vi.fn(() => Promise.reject(appError("internal"))), platformActivity: vi.fn(() => Promise.resolve([])) }, WALLET_A, "me", "bob");
    await flow.pay(quote, null, []);
    expect(authorize.mock.calls[0][0]).toEqual({ kind: "platformOp", ...quote.grant, to: { kind: "contact", identity: "me", contact: "bob", credits: quote.credits, source: quote.source } });
  });

  it("a failure after the call was sent may have paid: unknown, never 'nothing was paid'", async () => {
    const lost = payFlow(() => Promise.reject(new Error("the connection to the engine closed")));
    await lost.pay(QUOTE, null, []);
    expect(lost.step).toBe("lost");
    const internal = payFlow(() => Promise.reject(appError("internal")));
    await internal.pay(QUOTE, null, []);
    expect(internal.step).toBe("lost");
  });

  it("an outcome the engine could not confirm may already be out: unknown and held, never 'nothing was paid'", async () => {
    for (const code of ["platform.broadcast_unknown", "platform.will_be_sent"] as const) {
      const flow = payFlow(() => Promise.reject(appError(code)));
      await flow.pay(QUOTE, null, []);
      expect([code, flow.step, flow.unresolved !== null]).toEqual([code, "lost", true]);
    }
    const refused = payFlow(() => Promise.reject(appError("platform.insufficient_credits")));
    await refused.pay(QUOTE, null, []);
    expect([refused.step, refused.unresolved]).toEqual(["refused", null]);
  });

  it("a lost reply keeps the contact held after the sheet closes, until a later read settles it", async () => {
    const flow = payFlow(() => Promise.reject(appError("internal")));
    await flow.pay(QUOTE, null, []);
    flow.reset();
    expect([flow.step, flow.unresolved !== null]).toEqual(["confirm", true]);
    const { lostAt, since } = flow.unresolved!;
    const row = (over: Partial<PlatformActivity>): PlatformActivity =>
      ({ id: "move-9", kind: "contactPayment", state: "done", credits: "10002000000", address: null, to: null, expectedDuffs: 9_999_774, feeCredits: "2000000", at: since + 1, mayLand: false, estimated: false, contact: { identity: "bob", username: null, displayName: null, avatarUrl: null }, ...over }) as PlatformActivity;
    // A read from before the loss, a failed read, or a payout that may still land: still held.
    expect(flow.reconcile([row({})], lostAt - 1)).toBeNull();
    expect(flow.reconcile(undefined, lostAt + 1)).toBeNull();
    expect(flow.reconcile([row({ state: "pending", mayLand: true })], lostAt + 1)).toBeNull();
    expect(flow.reconcile([row({ state: "failed", mayLand: true })], lostAt + 1)).toBeNull();
    expect(flow.unresolved).not.toBeNull();
    // Recorded as sent: it was. An older payout, or another contact's, says nothing of this one.
    expect(flow.reconcile([row({})], lostAt + 1)).toBe("sent");
    expect(flow.unresolved).toBeNull();
    // With no list from when it started, only a row's time tells it from an older payment's.
    const again = payFlow(() => Promise.reject(new Error("closed")), undefined, () => Promise.reject(new Error("offline")));
    await again.pay(QUOTE, null, []);
    const at = again.unresolved!.lostAt + 1;
    const older = row({ at: again.unresolved!.since - 60 });
    const other = row({ contact: { identity: "carol", username: null, displayName: null, avatarUrl: null } });
    expect(again.reconcile([older, other, row({ state: "failed", mayLand: false })], at)).toBe("notSent");
  });

  it("payout rows the read before the attempt listed say nothing of it; a new one does, named or not", async () => {
    const flow = payFlow(() => Promise.reject(appError("internal")), undefined, () => Promise.resolve([payout({ id: "move-1" })]));
    await flow.pay(QUOTE, null, []);
    const at = flow.unresolved!.lostAt;
    expect(flow.reconcile([payout({ id: "move-1" })], at)).toBe("notSent");
    const again = payFlow(() => Promise.reject(appError("internal")), undefined, () => Promise.resolve([payout({ id: "move-1" })]));
    await again.pay(QUOTE, null, []);
    expect(again.reconcile([payout({ id: "move-1" }), payout({ id: "move-2", state: "pending", mayLand: true, contact: undefined })], at)).toBeNull();
    expect(again.reconcile([payout({ id: "move-1" }), payout({ id: "move-2", contact: undefined })], again.unresolved!.lostAt)).toBe("sent");
  });

  it("an earlier payment to the contact, listed or not when this one started, never settles it as sent", async () => {
    // Its row landed after the screen last read the activity: the read as this one starts lists it.
    let rows = [payout({ id: "move-1", at: Math.floor(Date.now() / 1000) + 5 })];
    const flow = payFlow(() => Promise.reject(appError("internal")), undefined, () => Promise.resolve(rows));
    await flow.pay(QUOTE, null, []);
    expect(await flow.recheck()).toBe("notSent");
    await flow.pay(QUOTE, null, []);
    rows = [payout({ id: "move-2" }), ...rows];
    expect(await flow.recheck()).toBe("sent");
    // Another contact's, which the engine can no longer name after a reload, isn't this one's either.
    const alice = payout({ id: "move-1", contact: { identity: "alice", username: null, displayName: null, avatarUrl: null } });
    rows = [alice];
    await flow.pay(QUOTE, null, []);
    rows = [{ ...alice, contact: undefined }];
    expect(await flow.recheck()).toBe("notSent");
    // That read failed: the payment still goes out, and the rows' times tell them apart.
    let offline = true;
    const contactPay = vi.fn(() => Promise.reject(appError("internal")));
    const blind = payFlow(contactPay, undefined, () => (offline ? Promise.reject(new Error("offline")) : Promise.resolve(rows)));
    await blind.pay(QUOTE, null, []);
    offline = false;
    expect(contactPay).toHaveBeenCalledTimes(1);
    rows = [payout({ id: "move-1", at: blind.unresolved!.since - 60 })];
    expect(await blind.recheck()).toBe("notSent");
  });

  it("a list of earlier payments that doesn't come holds a payment for five seconds at most", async () => {
    vi.useFakeTimers();
    try {
      const contactPay = vi.fn(() => Promise.reject(appError("internal")));
      const flow = payFlow(contactPay, undefined, () => new Promise(() => {}));
      const paid = flow.pay(QUOTE, null, []);
      await vi.advanceTimersByTimeAsync(4900);
      expect([flow.step, contactPay.mock.calls.length]).toEqual(["running", 0]);
      await vi.advanceTimersByTimeAsync(200);
      await paid;
      expect([flow.step, contactPay.mock.calls.length, flow.unresolved?.known]).toEqual(["lost", 1, null]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("Check again reads after the loss; a failed read settles nothing", async () => {
    let rows: Promise<PlatformActivity[] | null> = Promise.resolve([]);
    const flow = payFlow(() => Promise.reject(appError("internal")), undefined, () => rows);
    await flow.pay(QUOTE, null, []);
    rows = Promise.reject(new Error("offline"));
    expect(await flow.recheck()).toBeNull();
    expect(flow.unresolved).not.toBeNull();
    rows = Promise.resolve([payout({ state: "pending", mayLand: true })]);
    expect(await flow.recheck()).toBeNull();
    rows = Promise.resolve([payout({})]);
    expect(await flow.recheck()).toBe("sent");
    expect([flow.unresolved, flow.checking]).toEqual([null, false]);
  });

  it("a lost reply's result takes how it settled while it is still shown, from the same reads, and drops it with the sheet", async () => {
    let rows: Promise<PlatformActivity[] | null> = Promise.resolve([]);
    const flow = payFlow(() => Promise.reject(appError("internal")), undefined, () => rows);
    await flow.pay(QUOTE, null, []);
    rows = Promise.reject(new Error("offline"));
    expect([flow.step, flow.settled]).toEqual(["lost", null]);
    expect(await flow.recheck()).toBeNull();
    rows = Promise.resolve([payout({ state: "pending", mayLand: true })]);
    expect(await flow.recheck()).toBeNull();
    expect(flow.settled).toBeNull();
    rows = Promise.resolve([payout({})]);
    expect(await flow.recheck()).toBe("sent");
    expect([flow.step, flow.settled]).toEqual(["lost", "sent"]);
    flow.reset();
    expect([flow.step, flow.settled]).toEqual(["confirm", null]);
    const failed = payFlow(() => Promise.reject(appError("internal")), undefined, readsAfterPaying([payout({ state: "failed", mayLand: false })]));
    await failed.pay(QUOTE, null, []);
    expect(await failed.recheck()).toBe("notSent");
    expect(failed.settled).toBe("notSent");
    // Settled after its sheet closed: nothing is shown, so nothing is kept.
    const later = payFlow(() => Promise.reject(appError("internal")), undefined, readsAfterPaying([payout({})]));
    await later.pay(QUOTE, null, []);
    later.reset();
    expect(await later.recheck()).toBe("sent");
    expect(later.settled).toBeNull();
  });

  it("a reply lost again after an earlier one settled shows unknown, never the earlier settlement", async () => {
    const flow = payFlow(() => Promise.reject(appError("internal")), undefined, readsAfterPaying([payout({ state: "failed", mayLand: false })]));
    await flow.pay(QUOTE, null, []);
    expect(await flow.recheck()).toBe("notSent");
    expect([flow.step, flow.settled, flow.unresolved]).toEqual(["lost", "notSent", null]);
    // Paid again from there, with no reset in between: this reply is lost too and nothing has settled it.
    await flow.pay(QUOTE, null, []);
    expect([flow.step, flow.settled, flow.unresolved !== null]).toEqual(["lost", null, true]);
  });

  it("no payment starts while a lost reply is unsettled", async () => {
    const contactPay = vi.fn(() => Promise.reject(appError("internal")));
    const flow = new ContactPayFlow({ ...fakeVault({ encrypted: false }).api, ...noContactReads, contactPay, platformActivity: vi.fn(() => Promise.resolve([])) }, WALLET_A, "me", "bob");
    await flow.pay(QUOTE, null, []);
    flow.reset();
    await flow.pay(QUOTE, null, []);
    expect(contactPay).toHaveBeenCalledTimes(1);
  });

  it("a lost Shielded reply never settles from Platform activity, which never lists Shielded payouts", async () => {
    const flow = payFlow(() => Promise.reject(appError("platform.broadcast_unknown")));
    await flow.pay(SHIELDED_QUOTE, null, []);
    expect(flow.unresolved?.source).toBe("shielded");
    expect(flow.reconcile([], flow.unresolved!.lostAt + 1)).toBeNull();
    expect(flow.unresolved).not.toBeNull();
  });

  it("a lost Shielded reply is held while the engine holds the contact, then settles from the contact's payments", async () => {
    const item = (reference: string): ContactActivityItem => ({ txid: reference, direction: "sent", amount: 9_999_774, height: null, timestamp: null, source: "shielded", reference, coreTxid: null });
    const LOCK: PaymentLockInfo = { txid: "sh-new", since: 0, source: "shielded", reference: "sh-new" };
    let lock: PaymentLockInfo | null = LOCK;
    let items: ContactActivityItem[] = [item("sh-old")];
    const reads = {
      dashpayContact: vi.fn(() => Promise.resolve({ paymentLock: lock } as ContactDetailInfo)),
      contactActivity: vi.fn(() => Promise.resolve({ items, nextCursor: null })),
    };
    const make = () => new ContactPayFlow({ ...fakeVault({ encrypted: false }).api, ...reads, contactPay: vi.fn(() => Promise.reject(appError("internal"))), platformActivity: vi.fn(() => Promise.resolve([])) }, WALLET_A, "me", "bob");
    const flow = make();
    await flow.pay(SHIELDED_QUOTE, null, []);
    // The engine's lock holds: so does the form, whatever the payments say.
    items = [item("sh-new"), item("sh-old")];
    expect(await flow.recheck()).toBeNull();
    expect(flow.unresolved).not.toBeNull();
    // The lock gone and a payout row new since the attempt: sent.
    lock = null;
    expect(await flow.recheck()).toBe("sent");
    // The lock gone and only the payouts listed before the attempt: not sent.
    items = [item("sh-old")];
    const again = make();
    await again.pay(SHIELDED_QUOTE, null, []);
    expect(await again.recheck()).toBe("notSent");
    // A read that fails, or one that started before the loss, settles nothing.
    const failed = make();
    await failed.pay(SHIELDED_QUOTE, null, []);
    reads.dashpayContact.mockImplementationOnce(() => Promise.reject(new Error("offline")));
    expect(await failed.recheck()).toBeNull();
    expect(failed.reconcileShielded(null, [], failed.unresolved!.lostAt - 1)).toBeNull();
    expect(failed.reconcileShielded(undefined, [], failed.unresolved!.lostAt + 1)).toBeNull();
    expect(failed.unresolved).not.toBeNull();
  });

  it("refuses a Shielded payment before its grant when the contact's payments can't be read first", async () => {
    const contactPay = vi.fn(() => Promise.reject(appError("internal")));
    const contactActivity = vi.fn(() => Promise.reject(appError("platform.unavailable")));
    const flow = new ContactPayFlow({ ...fakeVault({ encrypted: false }).api, ...noContactReads, contactActivity, contactPay, platformActivity: vi.fn(() => Promise.resolve([])) }, WALLET_A, "me", "bob");
    await flow.pay(SHIELDED_QUOTE, null, []);
    expect([flow.step, flow.unresolved]).toEqual(["refused", null]);
    expect(contactPay).not.toHaveBeenCalled();
    // And a lost reply with no list from before the attempt never reads as not sent.
    const lost = payFlow(() => Promise.reject(appError("internal")));
    await lost.pay(SHIELDED_QUOTE, null, []);
    lost.unresolved = { ...lost.unresolved!, known: null };
    expect(lost.reconcileShielded(null, [], lost.unresolved.lostAt + 1)).toBeNull();
  });

  it("a Shielded payout refused for the pool's note floor may be held by the engine: lost, not refused", async () => {
    const flow = payFlow(() => Promise.reject(appError("shielded.pool_too_small")));
    await flow.pay(SHIELDED_QUOTE, null, []);
    expect([flow.step, flow.unresolved?.source]).toEqual(["lost", "shielded"]);
  });

  it("passes the user's choice to send although an unrecorded Shielded payment may still go through", async () => {
    const contactPay = vi.fn((_w: string, _i: string, _c: string, _p: { confirmUnrecorded: boolean }) => Promise.reject(appError("shielded.unrecorded_spend")));
    const flow = new ContactPayFlow({ ...fakeVault({ encrypted: false }).api, ...noContactReads, contactPay: contactPay as never, platformActivity: vi.fn(() => Promise.resolve([])) }, WALLET_A, "me", "bob");
    await flow.pay(SHIELDED_QUOTE, null, []);
    expect(flow.step).toBe("refused");
    await flow.pay(SHIELDED_QUOTE, null, [], true);
    expect(contactPay.mock.calls.map((c) => c[3].confirmUnrecorded)).toEqual([false, true]);
  });

  it("a payout the engine never recorded was not sent", async () => {
    const flow = payFlow(() => Promise.reject(appError("internal")));
    await flow.pay(QUOTE, null, []);
    expect(flow.reconcile([], flow.unresolved!.lostAt + 1)).toBe("notSent");
  });

  it("a coded refusal is one: nothing was paid", async () => {
    const refused = payFlow(() => Promise.reject(appError("credits.move_pending")));
    await refused.pay(QUOTE, null, []);
    expect([refused.step, refused.unresolved]).toEqual(["refused", null]);
  });

  it("a prompt cancelled (the sheet went with a lock) leaves the flow idle, nothing sent", async () => {
    const send = vi.fn(() => Promise.reject(new Error("never called")));
    const flow = payFlow(send, { encrypted: true });
    const paying = flow.pay(QUOTE, null, []);
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    flow.grants.cancel();
    await paying;
    expect([flow.step, flow.running]).toEqual(["confirm", false]);
    expect(send).not.toHaveBeenCalled();
  });
});

describe("the confirm's total", () => {
  it("is the amount and the quoted Platform fee, each named", () => {
    const quote = { ...QUOTE, credits: "10000000000", feeCredits: "2000000" };
    const shown = (c: string) => `${c} cr`;
    const total = totalText(quote, "Bob", shown);
    expect(plain(total)).toBe(`About ${String(10_000_000_000n + 2_000_000n)} cr leaves your Platform balance: 10000000000 cr to Bob and about 2000000 cr in Platform fees.`);
    expect(namesItself(total)).toBe(true);
  });
});

describe("what Pay offers from any coins", () => {
  const COIN = 100_000_000;
  it("while the mixer runs, offers no more than the Dash wallet row, which leaves out the funds set aside for mixing", () => {
    expect(plainOffer(10 * COIN, "any", 6 * COIN, "mixing")).toBe(6 * COIN);
    expect(plainOffer(10 * COIN, "any", 6 * COIN, "stopping")).toBe(6 * COIN);
    expect(plainOffer(5 * COIN, "any", 6 * COIN, "mixing")).toBe(5 * COIN);
  });

  it("offers what the coins can pay while the mixer is off, for hand-picked coins, or before the row is read", () => {
    expect(plainOffer(10 * COIN, "any", 6 * COIN, "idle")).toBe(10 * COIN);
    expect(plainOffer(10 * COIN, "any", 6 * COIN, undefined)).toBe(10 * COIN);
    expect(plainOffer(10 * COIN, "selected", 6 * COIN, "mixing")).toBe(10 * COIN);
    expect(plainOffer(10 * COIN, "any", undefined, "mixing")).toBe(10 * COIN);
    expect(plainOffer(undefined, "any", 6 * COIN, "mixing")).toBeUndefined();
  });
});

describe("the Shielded estimate beside a contact payment", () => {
  afterEach(() => resetShielded());

  async function estimated() {
    const vault = fakeVault({ encrypted: false });
    const shieldedSend = vi.fn(async (): Promise<ShieldedSpendOutcome> => ({ credits: "50000000000", balance: "0", to: "tdash1to", state: "done", unresolved: null, pendingReason: null }));
    const sheet = shieldedFor({ ...vault.api, shieldedSend } as never, WALLET_A);
    sheet.begin("send");
    sheet.next({ kind: "send", credits: "50000000000", to: "tdash1to", memo: null });
    await sheet.run({ maxDuffs: 0, maxCredits: "50000000000" }, false, undefined, { deltaDuffs: 50_000_000, amountCredits: "50000000000", baselineDuffs: 100_000_000 });
    expect(shieldedEstimate(WALLET_A)?.duffs).toBe(150_000_000);
  }

  it("says whom it pays, and what the user was warned of", async () => {
    const contactPay = vi.fn((..._: unknown[]) => Promise.resolve({} as never));
    const flow = new ContactPayFlow({ ...fakeVault({ encrypted: false }).api, ...noContactReads, contactPay: contactPay as never, platformActivity: vi.fn(() => Promise.resolve([])) }, WALLET_A, "me", "bob");
    await flow.pay(QUOTE, null, ["warned"]);
    expect(contactPay.mock.calls[0][3]).toMatchObject({ payee: { identity: "bob", shielded: null, dash: null }, acceptEarlier: ["warned"] });
  });

  it("drops it once a payment from Shielded runs; a payment from Platform keeps it", async () => {
    await estimated();
    await payFlow(() => Promise.resolve({} as never)).pay(QUOTE, null, []);
    expect(shieldedEstimate(WALLET_A)?.duffs).toBe(150_000_000);
    await payFlow(() => Promise.resolve({} as never)).pay({ ...QUOTE, source: "shielded" }, null, []);
    expect(shieldedEstimate(WALLET_A)).toBeNull();
  });
});
