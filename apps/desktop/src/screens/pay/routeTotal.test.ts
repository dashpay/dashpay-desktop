// Pay's two-step payment from Shielded or Platform (Send Max to a Dash address): the confirm sheet's Total,
// taken from the source's balance, reads that balance as shown when it takes all of it, never a duff above.

import { createElement } from "react";
import { expect, it } from "vitest";
import type { Backend } from "../../api/backend";
import type { NetworkInfo, PlatformAddressBalance, SendRouteQuote, ShieldedStatus } from "../../api/generated/types";
import { keys } from "../../api/queries";
import { exact } from "../../format/amount";
import { renderWith } from "../testMarkup";
import { RouteConfirmSheet } from "./SendRoute";
import { paymentTotal } from "./sendRouteFlow";

const WALLET = "w";
const network = { kind: "testnet", dirName: "testnet", unitName: "tDASH" } as NetworkInfo;
const backend = new Proxy({}, { get: () => () => new Promise<never>(() => undefined) }) as Backend;
const duffs = (d: number) => `${exact(d, false)} tDASH`;

const quote = (source: "shielded" | "platform"): SendRouteQuote =>
  ({ source, recipient: "yRecipient", amountDuffs: 6_999_000, step1Credits: "7000000500", step1FeeCredits: "500", step1ExpectedDuffs: 7_000_000, step2FeeDuffs: 1_000, leftOverDuffs: 0 }) as SendRouteQuote;

/** The sheet's Total for a step 1 of 7,000,000,500 credits from `source`, its balance `balance` (credits; `null`: not read). */
function total(source: "shielded" | "platform", balance: string | null): string {
  const html = renderWith(backend, createElement(RouteConfirmSheet, { quote: quote(source), walletId: WALLET, network, onClose: () => undefined }), (c) => {
    if (balance === null) return;
    if (source === "shielded") c.setQueryData(keys.shieldedStatus(WALLET), { active: true, ready: true, balance, pending: "0", unrecordedSpends: [], pendingShields: [] } as unknown as ShieldedStatus);
    else c.setQueryData(keys.platformAddresses(WALLET), { credits: balance, movableCredits: balance } as unknown as PlatformAddressBalance);
  });
  return html.match(/data-testid="pay-route-total">.*?<bdi dir="ltr">([^<]*)<\/bdi>/)?.[1] ?? "";
}

it("a two-step payment that takes a whole Shielded or Platform balance reads the balance shown as its Total", () => {
  for (const source of ["shielded", "platform"] as const) {
    // 7,000,000 duffs and 500 (or 999) credits: the balance shows 7,000,000 duffs, and so does a Total that takes it all.
    expect(total(source, "7000000500"), source).toBe(duffs(7_000_000));
    expect(total(source, "7000000999"), source).toBe(duffs(7_000_000));
    // From a larger balance, or with none read, step 1 rounds up to the duff (never below what its grant binds).
    expect(total(source, "9000000000"), source).toBe(duffs(7_000_001));
    expect(total(source, null), source).toBe(duffs(7_000_001));
  }
});

it("a Dash payment's total is its own, whatever the balance", () => {
  const core = { source: "core", paymentPlan: "p", recipient: "yRecipient", amountDuffs: 5, totalDuffs: 7, grant: {} } as never;
  expect(paymentTotal(core, 1n)).toBe(7);
});
