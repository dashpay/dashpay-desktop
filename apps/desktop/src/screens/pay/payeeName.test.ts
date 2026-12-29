// The payee's username in a payment's review (DP3-06 D26): written only while Platform says it is
// theirs, else their short id in the same room; what a payment being authorized keeps saying.

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { shortId, type Named } from "../../contacts/model";
import { KeepsRoom, reviewedPayee, saidPayee } from "./payeeName";

const BOB = "8GopLQQPjKr2gXjNEt9G8k2PzRZrdbBqQBNTCXV2DYiN";
const bob: Named = { contact: BOB, alias: null, displayName: "Bob", username: "bob" };
const plain: Named = { ...bob, displayName: null };

describe("who a review pays", () => {
  it("writes the username only while it is theirs, and holds the room of both ways", () => {
    const shown = (who: Named, asked: string | null, theirs: boolean) => {
      const r = reviewedPayee(who, asked, theirs);
      return [r.payee.name, r.payee.sub, r.other && [r.other.name, r.other.sub], r.named];
    };
    expect(shown(bob, "bob", true)).toEqual(["Bob", "@bob", ["Bob", shortId(BOB)], true]);
    expect(shown(bob, "bob", false)).toEqual(["Bob", shortId(BOB), ["Bob", "@bob"], false]);
    expect(shown(plain, "bob", true)).toEqual(["@bob", null, [shortId(BOB), null], true]);
    expect(shown(plain, "bob", false)).toEqual([shortId(BOB), null, ["@bob", null], false]);
    // The user's own words for them stay.
    expect(shown({ ...bob, alias: "Mum" }, "bob", false).slice(0, 2)).toEqual(["Mum", shortId(BOB)]);
  });

  it("drops the name the contact lost while it is open, and waits with one that comes", () => {
    const lost = reviewedPayee({ ...bob, username: null }, "bob", true);
    expect([lost.payee.sub, lost.other?.sub, lost.named]).toEqual([shortId(BOB), "@bob", false]);
    expect(reviewedPayee({ ...bob, username: "bob2" }, "bob", true).payee.sub).toBe(shortId(BOB));
    const none = reviewedPayee(bob, null, true);
    expect([none.payee.sub, none.other]).toEqual([shortId(BOB), null]);
  });

  it("keeps the same identity whatever it is called", () => {
    for (const asked of ["bob", null]) for (const theirs of [true, false]) expect(reviewedPayee(bob, asked, theirs).payee.contact).toBe(BOB);
  });

  it("takes the room of the other words without drawing or saying them", () => {
    const drawn = (other: string | null) => renderToStaticMarkup(createElement(KeepsRoom, { other, children: "Bob" }));
    expect(drawn("@bob")).toBe('<span class="keeps-room" data-room="@bob"><span>Bob</span></span>');
    expect(drawn(null)).toBe('<span class="keeps-room"><span>Bob</span></span>');
  });

  it("keeps saying what was pressed when the name is only confirmed, and says any other change", () => {
    const byId = reviewedPayee(bob, "bob", false);
    const byName = reviewedPayee(bob, "bob", true);
    expect(saidPayee(byId.payee, byName, true)).toBe(byId.payee);
    expect(saidPayee(byId.payee, byName, false)).toEqual(byName.payee);
    // The name went after the press said it.
    expect(saidPayee(byName.payee, reviewedPayee({ ...bob, username: null }, "bob", false), true)).toEqual(byId.payee);
    expect(saidPayee(byName.payee, byId, true)).toEqual(byId.payee);
    // Another display name is another review.
    const renamed = reviewedPayee({ ...bob, displayName: "Robert" }, "bob", true);
    expect(saidPayee(byId.payee, renamed, true)).toEqual(renamed.payee);
    // A name that was confirmed stays one object while nothing changes.
    const said = byName.payee;
    expect(saidPayee(said, reviewedPayee(bob, "bob", true), true)).toBe(said);
  });
});
