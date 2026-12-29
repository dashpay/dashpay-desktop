// A Shielded spend's review (Pay's send from Shielded, Transfer's moves out of it): its Total, taken from the
// Shielded balance, reads that balance as shown when it takes all of it, never a duff above.

import { createElement } from "react";
import { expect, it } from "vitest";
import type { Backend } from "../api/backend";
import type { NetworkInfo, ShieldedSpendQuote, ShieldedStatus } from "../api/generated/types";
import { keys } from "../api/queries";
import { exact } from "../format/amount";
import { ShieldedFlow, type ShieldedApi } from "../shielded/flow";
import { ShieldedBody } from "./ShieldedSheet";
import { inSheet, renderWith } from "./testMarkup";

const WALLET = "w";
const network = { kind: "testnet", dirName: "testnet", unitName: "tDASH" } as NetworkInfo;
const backend = new Proxy({}, { get: () => () => new Promise<never>(() => undefined) }) as Backend;
const duffs = (d: number) => `${exact(d, false)} tDASH`;

/** The confirm step of a send of 7,000,000,000 credits whose Total is 7,000,000,500, with the Shielded balance
 * `balance` (credits; `null`: not read). */
function total(balance: string | null): string {
  const flow = new ShieldedFlow(backend as unknown as ShieldedApi, WALLET);
  flow.open = true;
  flow.kind = "send";
  const request = { kind: "send" as const, credits: "7000000000", to: "tdash1to", memo: null };
  flow.next(request);
  const q: ShieldedSpendQuote = { credits: "7000000000", feeCredits: "500", totalCredits: "7000000500", expectedDuffs: null, grant: { maxDuffs: 0, maxCredits: "7000000500" }, transitions: 1 };
  const status = balance === null ? null : ({ active: true, ready: true, balance, pending: "0", unrecordedSpends: [], pendingShields: [] } as unknown as ShieldedStatus);
  const html = renderWith(backend, inSheet(createElement(ShieldedBody, { flow, walletId: WALLET, network, status })), (c) =>
    c.setQueryData(keys.shieldedQuote(WALLET, JSON.stringify(request)), { kind: "spend", quote: q }, { updatedAt: Date.now() + 60_000 }),
  );
  return html.match(/data-testid="shielded-quote-total">([^<]*)<\/bdi>/)?.[1] ?? "";
}

it("a Shielded spend that takes the whole balance reads the balance shown as its Total, not a duff above it", () => {
  // 7,000,000 duffs and 500 credits: the balance shows 7,000,000 duffs, and so does a Total that takes all of it.
  expect(total("7000000500")).toBe(duffs(7_000_000));
  expect(total("7000000999")).toBe(duffs(7_000_000));
  // From a larger balance, or with none read, it rounds up to the duff (never below what the grant binds).
  expect(total("9000000000")).toBe(duffs(7_000_001));
  expect(total(null)).toBe(duffs(7_000_001));
});
