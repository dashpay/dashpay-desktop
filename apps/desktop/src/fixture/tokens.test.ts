// The fixture's Platform tokens (tokens.ts) through the generated commands: the list's order and
// sources, proved and unproved balances, a token's transfers, and add and remove with the
// engine's refusals.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as cmd from "../api/generated/commands";
import { IDENTITY } from "./dashpay";
import { installFixture } from "./index";
import { FIXTURE_WALLET_ID as W, type ScenarioName } from "./scenarios";
import { TOKEN, TOKEN_READ_BUDGET_MS } from "./tokens";

const grant = async (maxCredits = "300000000") => (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits }, W, { kind: "passphrase", passphrase: "demo" })).id;
const ME = IDENTITY.alice;
const codeOf = (p: Promise<unknown>) => p.then(() => "ok", (e: { code: string }) => e.code);
const install = (scenario: ScenarioName, network?: "mainnet") => {
  vi.stubGlobal("window", globalThis);
  vi.stubGlobal("sessionStorage", { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
  return installFixture({ scenario, network });
};

afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("fixture tokens", () => {
  it("lists nothing in a registered wallet without a shortlist", async () => {
    install("dashpay-registered");
    expect(await cmd.tokenBalances(W, ME)).toEqual([]);
  });

  it("lists the shortlist then the user's tokens, with absent balances as 0", async () => {
    install("dashpay-tokens");
    const rows = await cmd.tokenBalances(W, ME);
    expect(rows.map((r) => [r.token?.name, r.source, r.balance])).toEqual([
      ["Gem", "default", "1250000000000"],
      ["Ticket", "default", "0"],
      ["Loyalty point", "added", "4250"],
    ]);
    expect(await codeOf(cmd.tokenBalances(W, IDENTITY.bob))).toBe("identity.not_found");
  });

  it("keeps a token Platform has no record of as an unreadable row, and fails a read Platform does not answer", async () => {
    install("dashpay-tokens-unreadable");
    expect((await cmd.tokenBalances(W, ME)).find((r) => r.tokenId === TOKEN.gone)).toEqual({ tokenId: TOKEN.gone, source: "added", token: null, unreadable: "notFound", balance: null, shieldedBalance: null, shieldedReserved: "0" });
    expect(await codeOf(cmd.tokenHistory(W, ME, TOKEN.gone))).toBe("invalid_argument");
    await cmd.tokenRemove(W, TOKEN.gone);
    expect((await cmd.tokenBalances(W, ME)).map((r) => r.tokenId)).not.toContain(TOKEN.gone);
    install("dashpay-tokens-error");
    expect(await codeOf(cmd.tokenBalances(W, ME))).toBe("platform.unavailable");
  });

  it("keeps a token whose proof does not verify as an unverified row, and refuses to add it", async () => {
    install("dashpay-tokens-unverified");
    expect((await cmd.tokenBalances(W, ME)).find((r) => r.tokenId === TOKEN.forged)).toEqual({ tokenId: TOKEN.forged, source: "added", token: null, unreadable: "unverified", balance: null, shieldedBalance: null, shieldedReserved: "0" });
    await cmd.tokenRemove(W, TOKEN.forged);
    expect(await codeOf(cmd.tokenAdd(W, TOKEN.forged, "a1"))).toBe("platform.proof_invalid");
  });

  it("returns a token's transfers newest first, or kept: false without a history", async () => {
    install("dashpay-tokens");
    const gem = await cmd.tokenHistory(W, ME, TOKEN.gem);
    expect(gem.kept).toBe(true);
    expect(gem.transfers.map((t) => t.direction)).toEqual(["sent", "received", "received"]);
    const ticket = await cmd.tokenHistory(W, ME, TOKEN.ticket);
    expect(ticket).toMatchObject({ kept: false, transfers: [] });
    expect(await codeOf(cmd.tokenHistory(W, ME, TOKEN.unnamed))).toBe("invalid_argument");
  });

  it("adds a token Platform knows, refuses one it does not, and removes only the user's", async () => {
    install("dashpay-tokens");
    expect(await codeOf(cmd.tokenAdd(W, "Unknown1111111111111111111111111111111111111", "a1"))).toBe("invalid_argument");
    expect((await cmd.tokenAdd(W, TOKEN.unnamed, "a2")).source).toBe("added");
    expect((await cmd.tokenBalances(W, ME)).map((r) => r.tokenId)).toContain(TOKEN.unnamed);
    expect(await codeOf(cmd.tokenRemove(W, TOKEN.gem))).toBe("invalid_argument");
    await cmd.tokenRemove(W, TOKEN.unnamed);
    expect((await cmd.tokenBalances(W, ME)).map((r) => r.tokenId)).not.toContain(TOKEN.unnamed);
  });

  it("sends identity and shielded tokens, updates the balance, and records history", async () => {
    install("dashpay-tokens");
    const first = await cmd.tokenTransfer(W, ME, TOKEN.gem, "25000000000", IDENTITY.bob, "identity", "Dinner", await grant());
    expect(first).toMatchObject({ tokenId: TOKEN.gem, amount: "25000000000", source: "identity", recipient: IDENTITY.bob, state: "done" });
    expect((await cmd.tokenBalances(W, ME)).find((r) => r.tokenId === TOKEN.gem)?.balance).toBe("1225000000000");
    expect((await cmd.tokenHistory(W, ME, TOKEN.gem)).transfers[0]).toMatchObject({ direction: "sent", counterparty: IDENTITY.bob, amount: "25000000000", publicNote: "Dinner" });
    const to = "tdash1z" + "q".repeat(76);
    const q = await cmd.shieldedTokenQuote(W, TOKEN.gem, "10000000000", to);
    const send = (id: string) => cmd.tokenTransfer(W, null, TOKEN.gem, "10000000000", to, "shielded", null, id);
    expect(await codeOf(send(await grant("1")))).toBe("platform.grant_exceeded");
    const id = await grant(q.grant.maxCredits);
    expect(await send(id)).toMatchObject({ state: "pending", source: "shielded" });
    expect(await codeOf(send(id))).toBe("shielded.spend_pending");
    expect((await cmd.tokenBalances(W, null))[0]).toMatchObject({ balance: null, shieldedBalance: "66525000000", shieldedReserved: "10000000000" });
    expect((await cmd.tokenBalances(W, ME))[0].balance).toBe("1225000000000");
    expect((await cmd.tokenHistory(W, ME, TOKEN.gem)).transfers).toHaveLength(4);
    expect(await codeOf(cmd.shieldedTokenQuote(W, TOKEN.gem, "66525000001", to))).toBe("invalid_argument");
    expect(await codeOf(cmd.shieldedTokenQuote(W, TOKEN.gem, "1", IDENTITY.bob))).toBe("shielded.invalid_address");
  });

  it("holds the notes of a Shielded transfer of unknown result, and refuses the next one meanwhile", async () => {
    install("dashpay-tokens-send-unknown");
    const to = "tdash1z" + "q".repeat(76);
    const q = await cmd.shieldedTokenQuote(W, TOKEN.gem, "10000000000", to);
    const send = async () => cmd.tokenTransfer(W, null, TOKEN.gem, "10000000000", to, "shielded", null, await grant(q.grant.maxCredits));
    expect(await codeOf(send())).toBe("platform.broadcast_unknown");
    expect((await cmd.tokenBalances(W, null))[0]).toMatchObject({ shieldedBalance: "66525000000", shieldedReserved: "10000000000" });
    expect(await codeOf(send())).toBe("shielded.spend_pending");
    expect(await codeOf(cmd.shieldedTokenQuote(W, TOKEN.gem, "1", to))).toBe("shielded.spend_pending");
  });

  it("takes the Shielded address prefix of the window's network", async () => {
    install("dashpay-tokens", "mainnet");
    const tail = "z" + "q".repeat(76);
    expect(await codeOf(cmd.shieldedTokenQuote(W, TOKEN.gem, "1", "tdash1" + tail))).toBe("shielded.invalid_address");
    expect(await codeOf(cmd.shieldedTokenQuote(W, TOKEN.gem, "1", "dash1" + tail))).toBe("ok");
  });

  it("sends tokens only under a grant a passphrase was given for", async () => {
    install("dashpay-tokens").world.paymentAuth = false;
    const quick = async () => (await cmd.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits: "300000000" }, W, { kind: "unencrypted" })).id;
    const to = "tdash1z" + "q".repeat(76);
    expect(await codeOf(cmd.tokenTransfer(W, ME, TOKEN.gem, "1", IDENTITY.bob, "identity", null, await quick()))).toBe("platform.needs_grant");
    expect(await codeOf(cmd.tokenTransfer(W, null, TOKEN.gem, "1", to, "shielded", null, await quick()))).toBe("platform.needs_grant");
    expect((await cmd.tokenBalances(W, ME)).find((r) => r.tokenId === TOKEN.gem)?.balance).toBe("1250000000000");
    expect(await cmd.tokenTransfer(W, ME, TOKEN.gem, "1", IDENTITY.bob, "identity", null, await grant())).toMatchObject({ state: "done" });
  });

  it("refuses unreadable, invalid, and overdrawn token sends", async () => {
    install("dashpay-tokens");
    expect(await codeOf(cmd.tokenTransfer(W, ME, TOKEN.gem, "0", IDENTITY.bob, "identity", null, "grant"))).toBe("invalid_argument");
    expect(await codeOf(cmd.tokenTransfer(W, ME, TOKEN.gem, "99999999999999", IDENTITY.bob, "identity", null, "grant"))).toBe("platform.insufficient_credits");
    expect(await codeOf(cmd.tokenTransfer(W, ME, TOKEN.gone, "1", IDENTITY.bob, "identity", null, "grant"))).toBe("invalid_argument");
  });

  it("ends an add Platform never answers at the engine's bound, adding nothing", async () => {
    vi.useFakeTimers();
    install("dashpay-tokens-no-answer");
    const code = codeOf(cmd.tokenAdd(W, TOKEN.unnamed, "a1"));
    await vi.advanceTimersByTimeAsync(TOKEN_READ_BUDGET_MS);
    expect(await code).toBe("platform.timeout");
    expect((await cmd.tokenBalances(W, ME)).map((r) => r.tokenId)).not.toContain(TOKEN.unnamed);
  });

  it("drops a slow add cancelled while it checks, and adds one left to finish", async () => {
    vi.useFakeTimers();
    install("dashpay-tokens-slow");
    const left = codeOf(cmd.tokenAdd(W, TOKEN.unnamed, "left"));
    await vi.advanceTimersByTimeAsync(1_000);
    await cmd.tokenAddCancel(W, TOKEN.unnamed, "left");
    expect(await left).toBe("platform.cancelled");
    await vi.advanceTimersByTimeAsync(10_000);
    expect((await cmd.tokenBalances(W, ME)).map((r) => r.tokenId)).not.toContain(TOKEN.unnamed);

    const kept = cmd.tokenAdd(W, TOKEN.unnamed, "kept");
    await vi.advanceTimersByTimeAsync(10_000);
    expect((await kept).source).toBe("added");
  });

  it("cancels only the add a cancel names: another add of the same token goes on", async () => {
    vi.useFakeTimers();
    install("dashpay-tokens-slow");
    const left = codeOf(cmd.tokenAdd(W, TOKEN.unnamed, "left"));
    const other = cmd.tokenAdd(W, TOKEN.unnamed, "other");
    await vi.advanceTimersByTimeAsync(1_000);
    await cmd.tokenAddCancel(W, TOKEN.unnamed, "left");
    expect(await left).toBe("platform.cancelled");
    await vi.advanceTimersByTimeAsync(10_000);
    expect((await other).source).toBe("added");
    expect((await cmd.tokenBalances(W, ME)).map((r) => r.tokenId)).toContain(TOKEN.unnamed);
  });
});
