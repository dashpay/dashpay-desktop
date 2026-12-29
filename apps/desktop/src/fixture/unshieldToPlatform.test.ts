// Shielded → Platform in the fixture (C-routes D-C1, C1c), through IpcBackend as Transfer calls it:
// the engine's order of refusals, the own-address rule, the outcomes, and mainnet off.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SHIELDED_CODES } from "../api/pending";
import { IpcBackend } from "../api/tauri";
import { installFixture, type FixtureHandle } from "./index";
import { PLATFORM_PAYEE } from "./pending";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W } from "./scenarios";
import { noteSelectionFee, protocolBaseFee, UNSHIELD_ADDRESS_FEE_CREDITS } from "./shielded";

let fixture: FixtureHandle;
let backend: IpcBackend;
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  const stored = new Map<string, string>();
  vi.stubGlobal("sessionStorage", { getItem: (k: string) => stored.get(k) ?? null, setItem: (k: string, v: string) => stored.set(k, v), removeItem: (k: string) => stored.delete(k) });
  fixture = installFixture({ scenario: "funded" });
  backend = new IpcBackend("fixture");
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const passphrase = { kind: "passphrase" as const, passphrase: FIXTURE_PASSPHRASE };
const opGrant = (maxCredits: string) => backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits }, W, passphrase);
const shielded = () => fixture.world.pending.shielded!;
const platform = () => fixture.world.pending.platform!;
const onReceive = () => platform().addresses.find((a) => a.address === platform().receive.address)?.credits ?? "0";

describe("fixture Shielded → Platform", () => {
  it("quotes an unshield to the receive address: the spend's fee, nothing in duffs, a credits grant", async () => {
    const q = await backend.unshieldToPlatformQuote(W, "10000000000", null);
    expect(q).toMatchObject({ credits: "10000000000", expectedDuffs: null, grant: { maxDuffs: 0, maxCredits: q.totalCredits } });
    expect(BigInt(q.totalCredits)).toBe(10000000000n + BigInt(q.feeCredits));
    // Engine v13 reference vectors: 2-action base = 162,851,200; unshield-to-Platform adds 6,082,800 = 168,934,000;
    // withdrawal-to-Core adds 112,340,000 = 275,191,200 (#638).
    const send = await backend.shieldedSendQuote(W, "tdash1zq0k8y", "10000000000");
    const toCore = await backend.unshieldQuote(W, "10000000000", null);
    expect(UNSHIELD_ADDRESS_FEE_CREDITS).toBe(6_082_800n);
    expect(BigInt(send.feeCredits)).toBe(162_851_200n);
    expect(BigInt(q.feeCredits)).toBe(168_934_000n);
    expect(BigInt(q.feeCredits)).toBe(BigInt(send.feeCredits) + UNSHIELD_ADDRESS_FEE_CREDITS);
    expect(BigInt(toCore.feeCredits)).toBe(275_191_200n);
    // Max and grant for a two-action move at v13 equal the reference vector.
    const balance = BigInt(shielded().balance);
    const maxAmount = balance - 168_934_000n;
    const maxQuote = await backend.unshieldToPlatformQuote(W, String(maxAmount), null);
    expect(maxQuote).toMatchObject({ credits: String(maxAmount), feeCredits: "168934000", totalCredits: String(balance), grant: { maxDuffs: 0, maxCredits: String(balance) } });
    await expect(backend.unshieldToPlatformQuote(W, String(maxAmount + 1n), null)).rejects.toMatchObject({ code: SHIELDED_CODES.insufficientFunds });
    // The wallet's own Platform addresses are taken; anyone else's is refused before the grant.
    await expect(backend.unshieldToPlatformQuote(W, "10000000000", platform().addresses[0].address)).resolves.toMatchObject({ credits: "10000000000" });
    await expect(backend.unshieldToPlatformQuote(W, "10000000000", PLATFORM_PAYEE)).rejects.toMatchObject({ code: SHIELDED_CODES.invalidAddress });
    await expect(backend.unshieldToPlatformQuote(W, "0", null)).rejects.toMatchObject({ code: SHIELDED_CODES.belowMinimum });
    await expect(backend.unshieldToPlatformQuote(W, "999000000000", null)).rejects.toMatchObject({ code: SHIELDED_CODES.insufficientFunds });
  });

  it("done: Shielded is debited the total, the receive address credited the amount, and the outcome names it", async () => {
    const before = BigInt(shielded().balance);
    const was = BigInt(onReceive());
    const q = await backend.unshieldToPlatformQuote(W, "10000000000", null);
    const grant = await opGrant(q.totalCredits);
    const out = await backend.unshieldToPlatform(W, "10000000000", null, grant.id, false);
    expect(out).toMatchObject({ credits: "10000000000", state: "done", to: platform().receive.address, unresolved: null });
    expect(BigInt(shielded().balance)).toBe(before - BigInt(q.totalCredits));
    expect(BigInt(onReceive())).toBe(was + 10000000000n);
    expect(shielded().activity[0]).toMatchObject({ kind: "unshield", direction: "out", status: "confirmed", counterparty: platform().receive.address });
    expect(platform().activity[0]).toMatchObject({ kind: "fromShielded", credits: "10000000000", address: platform().receive.address });
  });

  it("pending: nothing reaches Platform, the spend's total stays reserved and the row stays pending", async () => {
    shielded().next = "unknown";
    const before = BigInt(shielded().balance);
    const was = onReceive();
    const q = await backend.unshieldToPlatformQuote(W, "10000000000", null);
    const out = await backend.unshieldToPlatform(W, "10000000000", null, (await opGrant(q.totalCredits)).id, false);
    expect(out.state).toBe("pending");
    expect(out.unresolved).not.toBeNull();
    expect([BigInt(shielded().balance), onReceive()]).toEqual([before - BigInt(q.totalCredits), was]);
    expect(shielded().activity[0]).toMatchObject({ kind: "unshield", status: "pending" });
    // As the engine: its Platform row is written before the send, and stays pending.
    expect(platform().activity[0]).toMatchObject({ id: out.record, kind: "fromShielded", state: "pending" });
    // The reserved credits are not spendable again: the old Max is now short.
    const max = String(before - BigInt(q.feeCredits));
    await expect(backend.unshieldToPlatformQuote(W, max, null)).rejects.toMatchObject({ code: SHIELDED_CODES.insufficientFunds });
  });

  it("pending with notes: the notes the spend took are held back whole, change and all", async () => {
    shielded().notes = ["60000000000", "40000000000", "25000000000"];
    shielded().next = "unknown";
    const q = await backend.unshieldToPlatformQuote(W, "50000000000", null);
    expect(BigInt(q.feeCredits)).toBe(noteSelectionFee([60000000000n, 40000000000n, 25000000000n], 50000000000n, UNSHIELD_ADDRESS_FEE_CREDITS, protocolBaseFee));
    await backend.unshieldToPlatform(W, "50000000000", null, (await opGrant(q.totalCredits)).id, false);
    expect([shielded().notes, shielded().balance]).toEqual([["40000000000", "25000000000"], "65000000000"]);
  });

  it("held pool-floor refusal stays pending with notes held and carries poolTooSmall", async () => {
    shielded().poolTooSmallHeld = true;
    const before = BigInt(shielded().balance);
    const was = onReceive();
    const q = await backend.unshieldToPlatformQuote(W, "10000000000", null);
    const out = await backend.unshieldToPlatform(W, "10000000000", null, (await opGrant(q.totalCredits)).id, false);
    expect(out.state).toBe("pending");
    expect(out.unresolved).not.toBeNull();
    expect(out.pendingReason).toEqual({ kind: "poolTooSmall", notes: 120, required: 250 });
    expect([BigInt(shielded().balance), onReceive()]).toEqual([before - BigInt(q.totalCredits), was]);
    expect(shielded().held).toHaveLength(1);
    shielded().poolTooSmallHeld = false;
  });

  it("checks the grant before Platform's pool floor, and the floor refusal uses the grant up", async () => {
    shielded().poolTooSmall = true;
    const before = [shielded().balance, onReceive()];
    const q = await backend.unshieldToPlatformQuote(W, "10000000000", null);
    await expect(backend.unshieldToPlatform(W, "10000000000", null, "no-grant", false)).rejects.toMatchObject({ code: "platform.grant_invalid" });
    const grant = await opGrant(q.totalCredits);
    await expect(backend.unshieldToPlatform(W, "10000000000", null, grant.id, false)).rejects.toMatchObject({ code: SHIELDED_CODES.poolTooSmall });
    shielded().poolTooSmall = false;
    await expect(backend.unshieldToPlatform(W, "10000000000", null, grant.id, false)).rejects.toMatchObject({ code: "platform.grant_invalid" });
    expect([shielded().balance, onReceive()]).toEqual(before);
  });

  it("refuses a grant smaller than the total, a foreign address and an unconfirmed lost-record spend, and moves nothing", async () => {
    const before = [shielded().balance, onReceive()];
    const q = await backend.unshieldToPlatformQuote(W, "10000000000", null);
    const small = await opGrant(String(BigInt(q.totalCredits) - 1n));
    await expect(backend.unshieldToPlatform(W, "10000000000", null, small.id, false)).rejects.toMatchObject({ code: "platform.grant_exceeded" });
    await expect(backend.unshieldToPlatform(W, "10000000000", PLATFORM_PAYEE, (await opGrant(q.totalCredits)).id, false)).rejects.toMatchObject({ code: SHIELDED_CODES.invalidAddress });
    shielded().unrecorded = [{ activityId: "sh-x", attempts: 1 } as never];
    await expect(backend.unshieldToPlatform(W, "10000000000", null, (await opGrant(q.totalCredits)).id, false)).rejects.toMatchObject({ code: SHIELDED_CODES.unrecordedSpend });
    expect([shielded().balance, onReceive()]).toEqual(before);
  });

  it("runs on mainnet as on test networks: the own-address rule and the grant answer, then the move lands", async () => {
    fixture.world.launch.network = { kind: "mainnet", dirName: "mainnet", unitName: "DASH" };
    const before = BigInt(shielded().balance);
    const was = BigInt(onReceive());
    await expect(backend.unshieldToPlatformQuote(W, "10000000000", PLATFORM_PAYEE)).rejects.toMatchObject({ code: SHIELDED_CODES.invalidAddress });
    await expect(backend.unshieldToPlatform(W, "10000000000", null, "no-grant", false)).rejects.toMatchObject({ code: "platform.grant_invalid" });
    const q = await backend.unshieldToPlatformQuote(W, "10000000000", null);
    const out = await backend.unshieldToPlatform(W, "10000000000", null, (await opGrant(q.totalCredits)).id, false);
    expect(out.state).toBe("done");
    expect([BigInt(shielded().balance), BigInt(onReceive())]).toEqual([before - BigInt(q.totalCredits), was + 10000000000n]);
  });
});
