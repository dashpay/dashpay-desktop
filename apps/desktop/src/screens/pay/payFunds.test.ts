import { describe, expect, it } from "vitest";
import { FEE_ROOM, SMALL_CHANGE, type FundedEstimate } from "../giftCards/funding";
import { fundsRefusal, fundsRows, lessFee, paidParts, payFunds, type FundsChoice } from "./payFunds";
import type { DraftSpec } from "./useDraft";

const DASH = 100_000_000;
/** What Shielded pays of `reach` alone, and beside the Dash wallet, whose coins' fee comes on top. */
const limitsOf = (reach: number | null | undefined) => (reach === undefined ? undefined : { alone: Math.max(0, (reach ?? 0) - FEE_ROOM), joint: Math.max(0, (reach ?? 0) - FEE_ROOM - 14_800) });
const funds = (choice: FundsChoice, own: number | undefined, reach: number | null | undefined, joined = true) => payFunds({ choice, own, reach, limits: limitsOf(reach), offered: true, joined });

describe("which balance pays", () => {
  it("left to the wallet: Shielded where it pays all of it, else the Dash wallet, else both", () => {
    const f = funds("auto", 3 * DASH, 2 * DASH);
    expect(f.available).toBe(5 * DASH - FEE_ROOM - 14_800);
    expect(f.from(DASH)).toBe("shielded");
    expect(f.from(2 * DASH - FEE_ROOM)).toBe("shielded");
    expect(f.from(2 * DASH)).toBe("core");
    expect(f.from(4 * DASH)).toBe("both");
    expect(f.from(f.available! + 1)).toBeNull();
    expect([f.short(f.available!), f.short(f.available! + 1)]).toEqual([false, true]);
  });

  it("picked: that balance alone", () => {
    const shielded = funds("shielded", 3 * DASH, 2 * DASH);
    expect([shielded.available, shielded.from(DASH), shielded.from(2.5 * DASH), shielded.short(2.5 * DASH)]).toEqual([2 * DASH - FEE_ROOM, "shielded", null, true]);
    const core = funds("core", 3 * DASH, 2 * DASH);
    expect([core.available, core.from(DASH), core.from(4 * DASH), core.short(4 * DASH)]).toEqual([3 * DASH, "core", null, true]);
  });

  it("refuses what Max leaves for the fee, and takes Max", () => {
    const max = 2 * DASH - FEE_ROOM;
    for (const f of [funds("shielded", 3 * DASH, 2 * DASH), funds("auto", 0, 2 * DASH), funds("auto", DASH, 2 * DASH, false)])
      expect([f.available, f.short(max), f.from(max), f.short(max + 1), f.from(max + 1)]).toEqual([max, false, "shielded", true, null]);
  });

  it("leaves a small coin of the Dash wallet's out, as the payment does", () => {
    const f = funds("auto", SMALL_CHANGE, 2 * DASH);
    expect([f.available, f.from(2 * DASH - FEE_ROOM), f.short(2 * DASH)]).toEqual([2 * DASH - FEE_ROOM, "shielded", true]);
  });

  it("names no figure for a picked Shielded that waits for the scan, and refuses", () => {
    const f = payFunds({ choice: "shielded", own: DASH, reach: null, limits: limitsOf(null), offered: true, waiting: DASH });
    expect([f.available, f.short(1), f.from(1)]).toEqual([undefined, true, null]);
  });

  it("says why it refuses: the scan, where Shielded would then pay; what is confirming, where that would; else too much", () => {
    const why = (choice: FundsChoice, own: number, duffs: number, over: object = {}) => {
      const f = payFunds({ choice, own, reach: null, limits: limitsOf(null), offered: true, waiting: DASH, ...over });
      return f.short(duffs) ? fundsRefusal(f, duffs, DASH, String).why : null;
    };
    expect([why("shielded", DASH, 0.5 * DASH), why("auto", 0.1 * DASH, 0.5 * DASH), why("auto", 0.1 * DASH, 0.05 * DASH)]).toEqual(["syncing", "syncing", null]);
    // Only what the picked balances hold helps.
    expect([why("core", 0.1 * DASH, 0.5 * DASH), why("core", 0.1 * DASH, 2 * DASH)]).toEqual(["confirming", "short"]);
    expect([why("shielded", 5 * DASH, 2 * DASH), why("auto", 0.1 * DASH, 3 * DASH), why("auto", 0.8 * DASH, 1.5 * DASH, { joined: false })]).toEqual(["short", "short", "confirming"]);
    expect(why("shielded", 0, 1.5 * DASH, { waiting: 0, limits: limitsOf(DASH), reach: DASH })).toBe("short");
  });

  it("Max is Shielded's alone where that is more than both together, and one balance's while CoinJoin runs", () => {
    const max = (own: number, alone: number, joint: number, joined = true, choice: FundsChoice = "auto") => payFunds({ choice, own, reach: 2 * DASH, limits: { alone, joint }, offered: true, joined }).maxFrom;
    // More coins than one payment spends: nothing beside the Dash wallet.
    expect([max(DASH, 2 * DASH, 0), max(DASH, 2 * DASH, 1.9 * DASH), max(500, 2 * DASH, 1.9 * DASH)]).toEqual(["shielded", "auto", "shielded"]);
    expect([max(DASH, 2 * DASH, 1.9 * DASH, false), max(3 * DASH, 2 * DASH, 1.9 * DASH, false), max(DASH, 2 * DASH, 0, true, "core")]).toEqual(["shielded", "core", "core"]);
  });

  it("while CoinJoin runs, one balance or the other, never both", () => {
    const f = funds("auto", 3 * DASH, 2 * DASH, false);
    expect([f.available, f.from(DASH), f.from(2.5 * DASH), f.from(4 * DASH), f.short(4 * DASH)]).toEqual([3 * DASH, "shielded", "core", null, true]);
  });

  it("refuses and names nothing while a balance it needs is unread", () => {
    const unread = funds("auto", DASH, undefined);
    expect([unread.short(2 * DASH), unread.from(0.5 * DASH)]).toEqual([false, null]);
    expect(funds("core", DASH, undefined).from(0.5 * DASH)).toBe("core");
    expect(funds("shielded", DASH, undefined).available).toBeUndefined();
    expect(funds("auto", undefined, DASH).available).toBeUndefined();
  });

  it("counts Dash an earlier move brought", () => {
    const f = payFunds({ choice: "shielded", own: 0, reach: 0, limits: limitsOf(0), offered: true }, { alone: (duffs) => duffs <= DASH, joined: () => false });
    expect([f.short(DASH), f.from(DASH), f.short(DASH + 1)]).toEqual([false, "shielded", true]);
    const joined = { alone: () => false, joined: (duffs: number) => duffs <= DASH };
    const both = payFunds({ choice: "auto", own: 0, reach: 0, limits: limitsOf(0), offered: true }, joined);
    expect([both.short(DASH), both.from(DASH)]).toEqual([false, "both"]);
    const shielded = payFunds({ choice: "shielded", own: 0, reach: 0, limits: limitsOf(0), offered: true }, joined);
    expect([shielded.short(DASH), shielded.from(DASH)]).toEqual([true, null]);
  });
});

describe("From's tiles", () => {
  const core = { label: "Dash wallet", balance: "3", reason: null };
  const amount = (duffs: number) => String(duffs / DASH);

  it("are the choice left to the wallet, Shielded and the Dash wallet, the first saying what pays", () => {
    const rows = fundsRows(funds("auto", 3 * DASH, 2 * DASH), core, amount, DASH);
    expect(rows.map((r) => [r.source, r.label, r.balance, r.detail])).toEqual([
      ["auto", "Any balance", "4.997852", "Comes from your Shielded balance."],
      ["shielded", "Shielded balance", "2", undefined],
      ["core", "Dash wallet", "3", undefined],
    ]);
    expect(fundsRows(funds("auto", 3 * DASH, 2 * DASH), core, amount, 4 * DASH)[0].detail).toBe("Comes from your Shielded balance and Dash wallet.");
    expect(fundsRows(funds("auto", 3 * DASH, 2 * DASH), core, amount, null)[0].detail).toBeUndefined();
  });

  it("give the first one what it would pay while CoinJoin runs, whatever is picked", () => {
    for (const choice of ["auto", "shielded", "core"] as const) expect(fundsRows(funds(choice, 3 * DASH, 2 * DASH, false), core, amount, DASH)[0].balance).toBe("3");
  });

  it("say what the first one would take, whatever is picked", () => {
    for (const choice of ["auto", "shielded", "core"] as const) expect(fundsRows(funds(choice, 3 * DASH, 2 * DASH), core, amount, DASH)[0].detail).toBe("Comes from your Shielded balance.");
  });

  it("keep the first one's figure whatever is picked, and say why an empty Shielded can't pay", () => {
    const rows = fundsRows(funds("core", 3 * DASH, null), core, amount, DASH);
    expect(rows[0].balance).toBe("3");
    expect(rows[1].reason).not.toBeNull();
  });

  it("say Shielded waits while the wallet is syncing, with no figure for it", () => {
    const rows = fundsRows({ ...funds("auto", 3 * DASH, null), waiting: DASH }, core, amount, DASH);
    expect(rows.map((r) => [r.balance, r.reason])).toEqual([["3", null], [null, "The wallet is still syncing. Try again once it has finished."], ["3", null]]);
  });

  it("are the Dash wallet's alone where Shielded is not offered", () => {
    expect(fundsRows({ ...funds("auto", DASH, null), offered: false }, core, amount, DASH)).toEqual([{ ...core, source: "core" }]);
  });
});

describe("a payment with its fee taken out of an amount", () => {
  const to = (address: string, amount: number, subtractFeeFromAmount = false) => ({ address, amount, subtractFeeFromAmount, label: null, message: null });
  const spec = (first: ReturnType<typeof to>, ...more: ReturnType<typeof to>[]) => ({ recipient: first, more }) as unknown as DraftSpec;
  const sum = (s: DraftSpec) => [s.recipient, ...s.more].reduce((n, r) => n + r.amount, 0);
  /** A balance that pays up to `most` at a fee of 1,000. */
  const pays = (most: number) => async (s: DraftSpec): Promise<FundedEstimate | null> =>
    sum(s) > most ? null : ({ fee: 1_000, totalSent: sum(s), fundedBy: { credits: "1", arrives: 1, cost: 1, grant: null } } as FundedEstimate);
  const never = () => Promise.reject(new Error("not asked"));

  it("pays that recipient the rest and the others in full, and takes no fee from anyone after", async () => {
    const paid = await lessFee(spec(to("a", 20_000), to("b", 50_000, true)), pays(DASH), never);
    expect(paid).toMatchObject({ fee: 1_000, totalSent: 69_000, feeFrom: 1 });
    expect(paid!.reviewed!.more).toEqual([to("b", 49_000)]);
    expect(paid!.reviewed!.recipient).toEqual(to("a", 20_000));
  });

  it("says what it took from that amount, where a later quote asks a lower fee too", async () => {
    let quotes = 0;
    const falls = async (s: DraftSpec) => ({ ...(await pays(DASH)(s))!, fee: quotes++ === 0 ? 1_000 : 700 });
    const paid = await lessFee(spec(to("a", 20_000), to("b", 50_000, true)), falls, never);
    expect(paid).toMatchObject({ fee: 700, lessBy: 1_000 });
    expect(paid!.reviewed!.more).toEqual([to("b", 49_000)]);
  });

  it("pays a contact the rest too", async () => {
    const contact = { recipient: { identity: "i", contact: "c", amount: 50_000, subtractFee: true, note: null }, more: [] } as unknown as DraftSpec;
    expect((await lessFee(contact, pays(DASH), never))!.reviewed!.recipient).toMatchObject({ contact: "c", amount: 49_000, subtractFee: false });
  });

  it("pays out a whole balance, but is none where the balance is too small for what was asked", async () => {
    const all = 10 * FEE_ROOM;
    const balance = pays(all - FEE_ROOM);
    expect((await lessFee(spec(to("a", all, true)), balance, async () => all - FEE_ROOM))!.totalSent).toBe(all - FEE_ROOM);
    // It would pay less than was asked by more than any fee.
    expect(await lessFee(spec(to("a", 2 * all, true)), balance, async () => all - FEE_ROOM)).toBeNull();
    expect(await lessFee(spec(to("a", 900, true)), pays(DASH), never)).toBeNull();
  });
});

describe("the parts of a payment both balances make", () => {
  const shown = (fundedBy: FundedEstimate["fundedBy"]) => ({ totalSent: 2 * DASH, fee: 300_000, fundedBy }) as FundedEstimate;
  it("add up to its total: what leaves Shielded, the move's cost with it, and the rest from the Dash wallet", () => {
    const parts = paidParts(shown({ credits: "1", arrives: DASH, cost: 275_000, grant: null }))!;
    expect(parts).toEqual({ shielded: DASH + 275_000, core: DASH + 25_000 });
    expect(parts.shielded + parts.core).toBe(2 * DASH + 300_000);
  });

  it("are none where one balance pays alone, or only Dash already on its way does", () => {
    expect(paidParts(shown(undefined))).toBeNull();
    expect(paidParts(shown({ credits: "1", arrives: DASH, cost: 1, grant: null, alone: true }))).toBeNull();
    expect(paidParts(shown({ credits: null, arrives: 0, cost: 0, grant: null }))).toBeNull();
  });
});
