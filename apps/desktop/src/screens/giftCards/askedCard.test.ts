import { describe, expect, it } from "vitest";
import { askedCard, type AskedSeller } from "./askedCard";

const ready: AskedSeller = { on: true, agreed: true, account: "signedIn", ordersRead: true };

describe("a card asked for by its payment", () => {
  it("opens as soon as its order is listed, whatever else is still read", () => {
    expect(askedCard(true, { ...ready, ordersRead: false })).toBe("open");
  });

  it("is kept while the user answers, its account or its orders are read", () => {
    expect(askedCard(false, { ...ready, agreed: false, account: "signedOut", ordersRead: false })).toBe("wait");
    expect(askedCard(false, { ...ready, account: "reading", ordersRead: false })).toBe("wait");
    expect(askedCard(false, { ...ready, ordersRead: false })).toBe("wait");
  });

  it("asks to sign in to a seller signed out of, rather than say there are no cards", () => {
    expect(askedCard(false, { ...ready, account: "signedOut", ordersRead: false })).toBe("signIn");
  });

  it("is said to be missing once the seller's orders lack it, and its seller to be off", () => {
    expect(askedCard(false, ready)).toBe("missing");
    expect(askedCard(false, { ...ready, on: false, agreed: false })).toBe("off");
  });
});
