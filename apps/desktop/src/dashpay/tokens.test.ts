// The token view model (tokens.ts): amounts placed by the token's decimals as text, never floats;
// which token ids the add sheet takes before asking Platform; and what each state says.

import { describe, expect, it } from "vitest";
import type { TokenBalance, TokenInfo } from "../api/generated/types";
import { tokenUnits, addErrorText, addProblem, balanceText, formatTokenAmount, isTokenId, MAX_ADDED_TOKENS, rowName, sendErrorText, sendMayHaveGone, sendProblem, tokenName } from "./tokens";

const ID = "GEMtokenFixture1111111111111111111111111111";
const info = (over: Partial<TokenInfo> = {}): TokenInfo => ({
  tokenId: ID,
  contractId: "C" + ID.slice(1),
  position: 0,
  name: "Gem",
  pluralName: "Gems",
  decimals: 8,
  keepsTransferHistory: true,
  hasShieldedPool: false,
  transferable: true,
  source: "default",
  ...over,
});
const row = (balance: string | null, over: Partial<TokenInfo> = {}): TokenBalance => {
  const token = info(over);
  return { tokenId: token.tokenId, source: token.source, token, unreadable: null, shieldedBalance: null, shieldedReserved: "0", balance };
};
const unreadable = (source: TokenInfo["source"] = "added"): TokenBalance => ({ tokenId: ID, source, token: null, unreadable: "notFound", shieldedBalance: null, shieldedReserved: "0", balance: null });

describe("formatTokenAmount", () => {
  it("places the point by the decimals and drops trailing fractional zeros", () => {
    expect(formatTokenAmount("1250000000000", 8, "en-US")).toBe("12,500");
    expect(formatTokenAmount("4250", 2, "en-US")).toBe("42.5");
    expect(formatTokenAmount("5", 8, "en-US")).toBe("0.00000005");
    expect(formatTokenAmount("0", 8, "en-US")).toBe("0");
    expect(formatTokenAmount("1000", 0, "en-US")).toBe("1,000");
  });

  it("keeps every digit of a u64 and of 18 decimals, which a float would round", () => {
    expect(formatTokenAmount("18446744073709551615", 0, "en-US")).toBe("18,446,744,073,709,551,615");
    expect(formatTokenAmount("18446744073709551615", 18, "en-US")).toBe("18.446744073709551615");
    expect(formatTokenAmount("9007199254740993", 2, "en-US")).toBe("90,071,992,547,409.93");
  });

  it("uses the locale's separators and strips leading zeros", () => {
    expect(formatTokenAmount("00123456789", 3, "de-DE")).toBe("123.456,789");
  });

  it("returns text that is not a whole number unchanged", () => {
    expect(formatTokenAmount("1.5", 2, "en-US")).toBe("1.5");
    expect(formatTokenAmount("-3", 0, "en-US")).toBe("-3");
  });
});

describe("token ids and names", () => {
  it("takes base58 of an identifier's length, trimmed", () => {
    expect(isTokenId(` ${ID} `)).toBe(true);
    expect(isTokenId("0OIl" + ID.slice(4))).toBe(false);
    expect(isTokenId("short")).toBe(false);
  });

  it("names a token without a name generically", () => {
    expect(tokenName(info())).toBe("Gem");
    expect(tokenName(info({ name: "  " }))).toBe("Unnamed token");
  });
});

describe("balanceText", () => {
  it("masks in Discreet Mode and says when Platform gave no proved answer", () => {
    expect(balanceText(row("4250", { decimals: 2 }), false, "•••")).toMatch(/^42[.,]5$/);
    expect(balanceText(row("4250"), true, "•••")).toBe("•••");
    expect(balanceText(row(null), false, "•••")).toBe("Not checked");
  });

  it("names an unreadable token and says it can't be read, in Discreet Mode too", () => {
    expect(rowName(unreadable())).toBe("Unknown token");
    expect(balanceText(unreadable(), false, "•••")).toBe("Can't read");
    expect(balanceText(unreadable(), true, "•••")).toBe("Can't read");
  });
});

describe("the add sheet", () => {
  const OTHER = "LoYALtyTokenFixture1111111111111111111111111";
  it("refuses what is not a token id, a listed token and one past the cap, before asking", () => {
    expect(addProblem("", [])).toBeNull();
    expect(addProblem("not a token", [])).toBe("This isn't a token ID.");
    expect(addProblem(ID, [row("0")])).toBe("This token is already on the list.");
    const full = Array.from({ length: MAX_ADDED_TOKENS }, (_, i) => row("0", { tokenId: `T${i}`, source: "added" }));
    expect(addProblem(OTHER, full)).toBe(`You can add up to ${MAX_ADDED_TOKENS} tokens.`);
    expect(addProblem(OTHER, [row("0")])).toBeNull();
  });

  it("says Platform has no such token for the engine's invalid_argument, else to try again", () => {
    expect(addErrorText({ code: "invalid_argument", message: "Platform has no token with this id", data: null })).toBe("Dash Platform has no token with this ID.");
    expect(addErrorText({ code: "invalid_argument", message: "at most 50 tokens may be added", data: null })).toBe(`You can add up to ${MAX_ADDED_TOKENS} tokens.`);
    expect(addErrorText({ code: "platform.unavailable", message: "x", data: null })).toMatch(/Try again/);
  });

  it("says in one short line that a check with no answer took too long", () => {
    expect(addErrorText({ code: "platform.timeout", message: "platform timeout", data: null })).toBe("That took too long. Try again.");
  });
});

describe("tokenUnits", () => {
  it("keeps the smallest unit and the largest u64 exact", () => {
    expect(tokenUnits("0.00000001", 8)).toBe("1");
    expect(tokenUnits("0012.34", 4)).toBe("123400");
    expect(tokenUnits("18446744073709551615", 0)).toBe("18446744073709551615");
  });
  it("never rounds or accepts ambiguous amounts", () => {
    for (const input of ["1,000", "0", "-1", "1e3", "0.001", "18446744073709551616"]) expect(tokenUnits(input, 2)).toBeNull();
  });
});

describe("sending", () => {
  const shielded = row(null, { hasShieldedPool: true });
  const ready = { source: "shielded" as const, recipient: "tdash1" + "q".repeat(70), amount: "1", note: "", token: shielded.token!, row: { ...shielded, shieldedBalance: "300000000", shieldedReserved: "100000000" }, identity: null };
  it("checks the source, recipient, amount, spendable balance and note in turn", () => {
    expect(sendProblem(ready)).toBeNull();
    expect(sendProblem({ ...ready, source: "identity" })).toBe("unavailableSource");
    expect(sendProblem({ ...ready, recipient: "XnotShielded" })).toBe("invalidRecipient");
    expect(sendProblem({ ...ready, amount: "1,000" })).toBe("invalidAmount");
    expect(sendProblem({ ...ready, amount: "1,5" })).toBeNull();
    // shieldedBalance already leaves out the 1 token a pending spend holds.
    expect(sendProblem({ ...ready, amount: "3" })).toBeNull();
    expect(sendProblem({ ...ready, amount: "3.00000001" })).toBe("insufficient");
    expect(sendProblem({ ...ready, note: "x".repeat(2049) })).toBe("longNote");
    const identity = { ...ready, source: "identity" as const, recipient: "8GopLQQPjKr2gXjNEt9G8k2PzRZrdbBqQBNTCXV2DYiN", identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF", token: { ...ready.token, decimals: 0 }, row: { ...ready.row, balance: "18446744073709551615" } };
    expect(sendProblem({ ...identity, amount: "281474976710655" })).toBeNull();
    expect(sendProblem({ ...identity, amount: "281474976710656" })).toBe("tooLarge");
    expect(sendProblem({ ...identity, amount: "1", recipient: identity.identity })).toBe("ownIdentity");
  });
  it("never shows engine text for a failed send", () => {
    const err = (code: string) => ({ code, message: "needed 10000000 credits", data: null });
    expect(sendErrorText(err("platform.insufficient_credits"), "send")).toMatch(/identity balance is too low/);
    expect(sendErrorText(err("platform.grant_exceeded"), "send")).toMatch(/fee changed/);
    expect(sendErrorText(err("platform.timeout"), "quote")).toBe("That took too long. Try again.");
    for (const e of [err("platform.unavailable"), err("invalid_argument"), new Error("boom")]) {
      expect(sendErrorText(e, "send")).not.toMatch(/credit|boom/i);
      expect(sendErrorText(e, "quote")).not.toMatch(/credit|boom/i);
    }
  });
  it("ends only a send of unknown result as pending, and says an earlier payment holds the next", () => {
    const err = (code: string) => ({ code, message: "x", data: null });
    expect(sendMayHaveGone(err("platform.broadcast_unknown"))).toBe(true);
    expect(sendMayHaveGone(err("platform.will_be_sent"))).toBe(true);
    for (const code of ["platform.unavailable", "platform.grant_exceeded", "platform.timeout", "shielded.spend_pending", "shielded.unrecorded_spend", "invalid_argument"]) expect(sendMayHaveGone(err(code)), code).toBe(false);
    expect(sendMayHaveGone(new Error("boom"))).toBe(false);
    for (const step of ["quote", "send"] as const) expect(sendErrorText(err("shielded.spend_pending"), step)).toBe("An earlier Shielded payment may still go through. Wait for it to settle before sending again.");
  });
});
