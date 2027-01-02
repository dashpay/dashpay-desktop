// A spend from Shielded of more notes than one transition carries, in the fixture as the engine refuses
// it: six notes are quoted, seven are refused at the quote with the most one move carries, before the
// grant is used.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PlatformPaymentTarget } from "../api/generated/types";
import { SHIELDED_CODES } from "../api/pending";
import { IpcBackend } from "../api/tauri";
import { installFixture, type FixtureHandle } from "./index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID as W } from "./scenarios";
import { MAX_SPEND_NOTES, protocolBaseFee, UNSHIELD_ADDRESS_FEE_CREDITS, WITHDRAWAL_DOCUMENT_FEE_CREDITS } from "./shielded";

const VALUE = 10_000_000_000n;
const needing = (notes: bigint) => String((notes - 1n) * VALUE + VALUE / 2n);

let fixture: FixtureHandle;
let backend: IpcBackend;
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  const stored = new Map<string, string>();
  vi.stubGlobal("sessionStorage", { getItem: (k: string) => stored.get(k) ?? null, setItem: (k: string, v: string) => stored.set(k, v), removeItem: (k: string) => stored.delete(k) });
  fixture = installFixture({ scenario: "funded" });
  backend = new IpcBackend("fixture");
  const s = fixture.world.pending.shielded!;
  s.notes = Array.from({ length: 8 }, () => String(VALUE));
  s.balance = String(8n * VALUE);
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

const passphrase = { kind: "passphrase" as const, passphrase: FIXTURE_PASSPHRASE };
const opGrant = (maxCredits: string, to?: PlatformPaymentTarget) => backend.authorize({ kind: "platformOp", maxDuffs: 0, maxCredits, ...(to && { to }) }, W, passphrase);
/** The payment a send's grant is for; the others stay in the wallet. */
const paid = (name: string, credits: string): PlatformPaymentTarget | undefined => (name === "send" ? { kind: "shielded", to: "tdash1zq0k8y", credits } : undefined);

const KINDS = [
  { name: "send", flat: 0n, quote: (c: string) => backend.shieldedSendQuote(W, "tdash1zq0k8y", c), spend: (c: string, g: string) => backend.shieldedSend(W, "tdash1zq0k8y", c, null, g, false) },
  { name: "to Core", flat: WITHDRAWAL_DOCUMENT_FEE_CREDITS, quote: (c: string) => backend.unshieldQuote(W, c, null), spend: (c: string, g: string) => backend.unshieldToCore(W, c, null, g, false) },
  { name: "to Platform", flat: UNSHIELD_ADDRESS_FEE_CREDITS, quote: (c: string) => backend.unshieldToPlatformQuote(W, c, null), spend: (c: string, g: string) => backend.unshieldToPlatform(W, c, null, g, false) },
];

describe("fixture Shielded spends bounded by one transition", () => {
  it.each(KINDS)("$name: six notes are quoted, seven are refused naming the most one move carries", async ({ flat, quote }) => {
    expect(MAX_SPEND_NOTES).toBe(6);
    const six = await quote(needing(6n));
    expect(BigInt(six.feeCredits)).toBe(protocolBaseFee(6) + flat);
    const most = String(6n * VALUE - protocolBaseFee(6) - flat);
    await expect(quote(needing(7n))).rejects.toMatchObject({ code: SHIELDED_CODES.tooManyNotes, data: { kind: "spendNotes", notes: 7, max: 6, most } });
    expect((await quote(most)).totalCredits).toBe(String(6n * VALUE));
  });

  it.each(KINDS)("$name: a spend of seven notes is refused before its grant is used", async ({ name, spend }) => {
    const over = await opGrant(String(10n * VALUE), paid(name, needing(7n)));
    await expect(spend(needing(7n), over.id)).rejects.toMatchObject({ code: SHIELDED_CODES.tooManyNotes });
    expect(fixture.world.pending.shielded!.balance).toBe(String(8n * VALUE));
    expect(fixture.world.grants.find((g) => g.grant.id === over.id)?.used).toBe(false);
    const grant = await opGrant(String(10n * VALUE), paid(name, needing(6n)));
    await expect(spend(needing(6n), grant.id)).resolves.toMatchObject({ state: "done" });
  });
});
