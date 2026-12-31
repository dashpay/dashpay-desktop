import { createElement, Fragment } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { t } from "../../i18n";
import { answersFor, earlierWords, warningTexts, withAbandoned } from "./EarlierPayment";

const DASH = { from: "dash" as const, unsure: false };
const SHIELD = { txid: "s", duffs: 1, state: "finish" as const, ...DASH, abandoned: false };
const one = (txid: string, over: Partial<{ duffs: number | null; to: string | null; arrived: boolean }> = {}) => ({ txid, duffs: 5, to: "yAddress", arrived: false, unread: false, ...DASH, ...over });

it("lists an abandoned payment once, with the address it pays", () => {
  const listed = { txid: "a", duffs: 5, state: "warn" as const, ...DASH };
  expect(withAbandoned([SHIELD, { ...listed, abandoned: true }], [one("a"), one("b", { to: null, arrived: true })], true)).toEqual([
    SHIELD,
    { ...listed, to: "yAddress" },
    { txid: "b", duffs: 5, state: "arrived", ...DASH, to: null },
  ]);
});

it("lists one that both know of once, as it asks or warns", () => {
  const warned = { ...SHIELD, state: "warn" as const };
  for (const answered of [true, false]) {
    expect(withAbandoned([SHIELD], [one("s")], answered)).toEqual([SHIELD]);
    expect(withAbandoned([warned], [one("s"), one("b")], answered).map((p) => p.txid)).toEqual(["s", "b"]);
  }
});

it("says of an abandoned payment what the last read of them does", () => {
  const listed = { txid: "a", duffs: 5, state: "warn" as const, ...DASH, abandoned: true };
  const warned = { ...SHIELD, txid: "w", state: "warn" as const };
  expect(withAbandoned([SHIELD, warned, listed], [], true)).toEqual([SHIELD, warned]);
  expect(withAbandoned([listed], [one("a", { arrived: true })], true).map((p) => p.state)).toEqual(["arrived"]);
  expect(withAbandoned([SHIELD, listed], [], false)).toEqual([SHIELD, listed]);
});

describe("whether the last read of the abandoned payments answers for the person the form pays", () => {
  const answered = { isSuccess: true, isFetching: false, isPlaceholderData: false };
  const who = { identity: "m", dash: "yMallory" };
  const payee = { identity: "m", shielded: "z", dash: "yMallory" };

  it("does for the same person at the same addresses", () => {
    expect(answersFor(answered, payee, "z", who)).toBe(true);
    expect(answersFor(answered, payee, null, who)).toBe(true);
    expect(answersFor(answered, { identity: "b", shielded: null, dash: null }, null, { identity: "b", dash: null })).toBe(true);
  });

  it("doesn't for an entered Shielded address, alone or with several recipients", () => {
    expect(answersFor(answered, null, "z", undefined)).toBe(false);
  });

  it("doesn't once an address of theirs is another", () => {
    expect(answersFor(answered, payee, "z2", who)).toBe(false);
    expect(answersFor(answered, payee, "z", { ...who, dash: "yOther" })).toBe(false);
    expect(answersFor(answered, { ...payee, shielded: null }, "z", who)).toBe(false);
  });

  it("doesn't for somebody else, nor while it is what an earlier look said, nor once it failed", () => {
    expect(answersFor(answered, payee, null, { identity: "b", dash: null })).toBe(false);
    expect(answersFor({ ...answered, isPlaceholderData: true }, payee, "z", who)).toBe(false);
    expect(answersFor({ ...answered, isFetching: true }, payee, "z", who)).toBe(false);
    expect(answersFor({ ...answered, isSuccess: false }, payee, "z", who)).toBe(false);
  });
});

it("keeps one that the last read of them doesn't answer for", () => {
  const listed = { txid: "a", duffs: 5, state: "warn" as const, ...DASH, from: "shielded" as const, abandoned: true };
  expect(withAbandoned([listed], [one("b")], false).map((p) => p.txid)).toEqual(["a", "b"]);
  expect(withAbandoned([listed], [one("a", { arrived: true })], false).map((p) => p.state)).toEqual(["arrived"]);
});

it("leaves out one whose coin the Dash wallet's payment spends, and keeps the others", () => {
  const listed = { txid: "a", duffs: 5, state: "warn" as const, ...DASH, abandoned: true };
  expect(withAbandoned([listed], [one("a"), one("b")], true, [one("b")]).map((p) => p.txid)).toEqual(["b"]);
  expect(withAbandoned([listed], [one("a"), one("b")], true).map((p) => p.txid)).toEqual(["a", "b"]);
});

it("keeps one from the Shielded balance that the Dash wallet's estimate doesn't know of yet", () => {
  const sent = { txid: "s", duffs: 5, state: "warn" as const, from: "shielded" as const, unsure: false, abandoned: true };
  expect(withAbandoned([sent], [one("s", { from: "shielded" } as never), one("b")], true, []).map((p) => p.txid)).toEqual(["s"]);
});

describe("what the warning says of the payments that may still go through", () => {
  const dash = { txid: "d", duffs: 5, state: "warn" as const, ...DASH };
  const shielded = { ...dash, txid: "s", from: "shielded" as const };
  const nobodys = { ...shielded, txid: "n", unsure: true };
  const mallory = { identity: "m", username: "mallory" };
  const says = (warns: Parameters<typeof warningTexts>[1]["warns"], over: Partial<Parameters<typeof warningTexts>[1]> = {}) =>
    warningTexts(t as never, { warns, who: mallory, several: false, amount: (d) => `${d} DASH`, hidden: false, ...over }).map(({ text }) => renderToStaticMarkup(createElement(Fragment, null, text)).replace(/<[^>]*>/g, "").replace(/&#x27;/g, "'"));
  const BOTH = " If you pay again, they could get both.";
  const GETS = " If you pay again, the recipient could get both.";
  const WHO = " may still go through, and the app can't tell who it was to.";

  it("names the person, the amount and the Shielded balance, as far as they are known", () => {
    expect(says([shielded])).toEqual(["Your earlier payment of 5 DASH from your Shielded balance to @mallory may still go through." + BOTH]);
    expect(says([{ ...shielded, duffs: null }])).toEqual(["An earlier payment from your Shielded balance to @mallory may still go through." + BOTH]);
    expect(says([shielded], { who: undefined })).toEqual(["Your earlier payment of 5 DASH from your Shielded balance to this address may still go through." + GETS]);
    expect(says([{ ...shielded, duffs: null }], { who: undefined })).toEqual(["An earlier payment from your Shielded balance to this address may still go through." + GETS]);
  });

  it("doesn't say that one was to them where the records don't", () => {
    expect(says([nobodys])).toEqual([`An earlier payment of 5 DASH from your Shielded balance${WHO} If it was to @mallory, they could get both.`]);
    expect(says([{ ...nobodys, duffs: null }])).toEqual([`An earlier payment from your Shielded balance${WHO} If it was to @mallory, they could get both.`]);
    expect(says([nobodys], { who: undefined })).toEqual([`An earlier payment of 5 DASH from your Shielded balance${WHO} If it was to this address, the recipient could get both.`]);
    expect(says([{ ...nobodys, duffs: null }], { who: undefined })).toEqual([`An earlier payment from your Shielded balance${WHO} If it was to this address, the recipient could get both.`]);
  });

  it("says so of one from the Dash wallet too, each by itself", () => {
    const lost = { ...dash, txid: "l", duffs: null, unsure: true };
    const theirs = `An earlier payment from your Dash wallet${WHO} If it was to @mallory, they could get both.`;
    expect(says([lost])).toEqual([theirs]);
    expect(says([lost], { who: undefined })).toEqual([`An earlier payment from your Dash wallet${WHO} If it was to this address, the recipient could get both.`]);
    // One that paid their address, and others that aren't known, is said once.
    expect(says([dash, { ...lost, txid: dash.txid }])).toEqual(["Your earlier payment of 5 DASH to @mallory may still go through." + BOTH]);
    expect(says([lost, dash, nobodys])).toEqual(["Your earlier payment of 5 DASH to @mallory may still go through." + BOTH, theirs, expect.stringContaining("Shielded balance")]);
  });

  it("names the Shielded balance of no payment from the Dash wallet, alone or beside others", () => {
    const one = "Your earlier payment of 5 DASH to @mallory may still go through." + BOTH;
    const two = "Your 2 earlier payments to @mallory may still go through. If you pay again, they could get all of them.";
    expect(says([dash])).toEqual([one]);
    for (const both of [[dash, shielded], [shielded, dash], [shielded, { ...shielded, txid: "s2" }]]) expect(says(both)).toEqual([two]);
    expect(says([nobodys, dash])).toEqual([one, expect.stringContaining(WHO)]);
    expect(says([nobodys, dash, shielded])).toEqual([two, expect.stringContaining(WHO)]);
    expect(says([{ ...dash, duffs: null }])).toEqual(["An earlier payment to @mallory may still go through." + BOTH]);
  });

  it("says that it can't check, not that there is one, where the records can't be read", () => {
    const unread = { ...nobodys, duffs: null, unread: true };
    const ONE = " If one does, the recipient could get both.";
    const CANT = "The app can't check right now whether an earlier payment from your Shielded balance to";
    expect(says([unread], { who: undefined })).toEqual([`${CANT} this address may still go through.${ONE}`]);
    expect(says([dash, unread], { who: undefined, several: true })).toEqual([expect.stringContaining("Your earlier payment of 5 DASH"), `${CANT} one of these addresses may still go through. If one does, that recipient could get both.`]);
  });

  it("shows each address what was paid to it", () => {
    const at = (p: typeof shielded, to: string) => ({ ...p, to });
    expect(says([at(shielded, "yFirst"), at({ ...dash } as never, "yOther")], { who: undefined, several: true })).toEqual([
      "Your earlier payment of 5 DASH from your Shielded balance to yFirst may still go through." + BOTH,
      "Your earlier payment of 5 DASH to yOther may still go through." + BOTH,
    ]);
  });

  it("doesn't say this address where the new payment has several", () => {
    const ONE = " If it was to one of these addresses, the recipient could get both.";
    expect(says([nobodys], { who: undefined, several: true })).toEqual([`An earlier payment of 5 DASH from your Shielded balance${WHO}${ONE}`]);
    expect(says([nobodys], { who: undefined, several: true, hidden: true })).toEqual([`An earlier payment from your Shielded balance${WHO}${ONE}`]);
  });

  it("names no amount while the balances are hidden, and each that is to nobody known", () => {
    const many = [dash, shielded, nobodys, { ...nobodys, txid: "n2", duffs: 7 }];
    for (const who of [mallory, undefined])
      for (const warns of [[dash], [shielded], [nobodys], many]) {
        const texts = says(warns, { who, hidden: true });
        expect(texts.join()).not.toMatch(/DASH|•|\*|of  |of from/);
      }
    for (const hidden of [false, true]) expect(says(many, { hidden })).toHaveLength(3);
  });
});

it("the question names no amount while the balances are hidden", () => {
  const asks = (state: "unconfirmed" | "finish" | "syncing" | "unchecked", username: string | null, mask?: string) =>
    earlierWords({ looking: false, quiet: false, asks: { txid: "d", duffs: 5, state, ...DASH } } as never, username ? { identity: "m", username } : undefined, (d) => `${d} DASH`, mask)!;
  expect(asks("unconfirmed", "mallory")).toContain("Did @mallory get your earlier payment of 5 DASH?");
  expect(asks("unconfirmed", "mallory", "#.##")).toContain("Did @mallory get your earlier payment?");
  expect(asks("unconfirmed", null, "#.##")).toContain("Did your earlier payment to this address arrive?");
  expect(asks("finish", "mallory", "#.##")).toBe("Your earlier payment of #.## to @mallory may still go through. Finish it before you pay them again.");
  for (const state of ["unconfirmed", "finish", "syncing", "unchecked"] as const) for (const who of ["mallory", null]) expect(asks(state, who, "#.##")).not.toContain("5 DASH");
});
