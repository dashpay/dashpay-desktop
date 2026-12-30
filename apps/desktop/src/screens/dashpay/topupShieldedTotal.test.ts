import { createElement } from "react";
import { expect, it } from "vitest";
import type { Backend } from "../../api/backend";
import type { ShieldedSpendQuote, ShieldedStatus } from "../../api/generated/types";
import { keys } from "../../api/queries";
import { TopUpFlow } from "../../dashpay/topup";
import { renderWith } from "../testMarkup";
import { ShieldedConfirmStep } from "./TopUpSheet";

const walletId = "fixture";
const never = () => new Promise<never>(() => undefined);
const backend = new Proxy({}, { get: () => never }) as Backend;

/** Top Up from Shielded's own confirmation, its Total read from the Shielded balance `balance` (credits). */
async function total(balance: string | null): Promise<string> {
  const flow = new TopUpFlow(backend as never, walletId);
  flow.duffs = 5_000_000;
  const credits = "5060424880";
  const q: ShieldedSpendQuote = { credits, feeCredits: String(7_000_000_500n - BigInt(credits)), totalCredits: "7000000500", expectedDuffs: null, grant: { maxDuffs: 0, maxCredits: "7000000500" } } as ShieldedSpendQuote;
  const html = renderWith(backend, createElement(ShieldedConfirmStep, { flow, walletId, name: "alice", amount: (d: number) => `${d} duffs`, balanceAmount: () => "#" }), (c) => {
    // The quote is read fresh (staleTime 0): seeded as just read, so the render takes it.
    c.setQueryData(["dashpay", "unshieldToPlatformQuote", walletId, flow.duffs], q, { updatedAt: Date.now() + 60_000 });
    if (balance !== null) c.setQueryData(keys.shieldedStatus(walletId), { active: true, ready: true, balance } as unknown as ShieldedStatus);
  });
  const rows = html.match(/<dl[^>]*data-testid="topup-quote"[^>]*>(.*?)<\/dl>/)?.[1] ?? "";
  return [...rows.matchAll(/<bdi[^>]*>(.*?)<\/bdi>/g)].map((m) => m[1]).at(-1) ?? "";
}

it("Top Up from Shielded's Total reads the whole Shielded balance as shown, not a duff above it", async () => {
  // A Total of 7,000,000,500 credits taken from a balance of exactly that: the balance shown, 7,000,000 duffs.
  expect(await total("7000000500")).toBe("7000000 duffs");
  // From a larger balance, or with no balance read, it rounds up to the duff.
  expect(await total("9000000000")).toBe("7000001 duffs");
  expect(await total(null)).toBe("7000001 duffs");
});

it("Top Up from Shielded's refused quote says the balance as hidden as its caller does", () => {
  const flow = new TopUpFlow(backend as never, walletId);
  flow.duffs = 5_000_000;
  const refused = (balanceAmount: (d: number) => string) =>
    renderWith(backend, createElement(ShieldedConfirmStep, { flow, walletId, name: "alice", amount: (d: number) => `${d} duffs`, balanceAmount }), (c) => {
      c.setDefaultOptions({ queries: { retry: false, retryOnMount: false } });
      const error = { code: "shielded.insufficient_funds", message: "", data: { kind: "credits", needed: "9000000000", available: "4000000000" } } as unknown as Error;
      c.getQueryCache().build(c, { queryKey: ["dashpay", "unshieldToPlatformQuote", walletId, flow.duffs] }).setState({ status: "error", error, fetchStatus: "idle", errorUpdatedAt: 1, errorUpdateCount: 1, fetchFailureCount: 1 });
    });
  expect(refused((d) => `${d} duffs`)).toContain("4000000 duffs");
  expect(refused(() => "#")).toContain('data-testid="topup-quote-error"');
  expect(refused(() => "#")).not.toContain("duffs");
});
