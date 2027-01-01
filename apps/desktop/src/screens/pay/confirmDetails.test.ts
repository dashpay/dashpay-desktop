import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { Backend } from "../../api/backend";
import type { NetworkInfo, Recipient, TxEstimate } from "../../api/generated/types";
import { BackendContext, keys } from "../../api/queries";
import { ConfirmSheet, type ConfirmContact } from "./ConfirmSheet";
import { confirmedOf, DEFAULT_ADVANCED, feeMode, type Advanced } from "./model";
import type { DraftApi, DraftSpec } from "./useDraft";

// Details open: what a window's review holds back is between these marks, the rest shows with Details closed.
vi.mock("../../components/DetailsSheet", () => ({
  DetailsSheet: ({ children }: { children: ReactNode }) => ["<<", children, ">>"],
}));

const NETWORK: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
const A = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const B = "yMsgnH1xKGa85n4bq2imrZbG2KgrmGttAV";
const to = (address: string, amount: number, subtractFeeFromAmount = false): Recipient => ({ address, amount, subtractFeeFromAmount, label: null, message: null });

type Setup = {
  coins?: Partial<Advanced>;
  estimate?: Partial<TxEstimate>;
  recipient?: Recipient;
  more?: Recipient[];
  /** `null`: the wallet list can't be read. */
  watchOnly?: boolean | null;
  unsigned?: boolean;
  trezor?: boolean;
  draft?: Partial<DraftApi>;
  contact?: ConfirmContact;
};

function review({ coins: chosen, estimate: e, recipient = to(A, 50_000_000), more = [], watchOnly = false, unsigned, trezor, draft, contact }: Setup = {}) {
  const coins: Advanced = { ...DEFAULT_ADVANCED, ...chosen };
  const estimate: TxEstimate = { fee: 226, sizeBytes: 226, inputCount: 1, change: 1_000_000, totalSent: recipient.amount, leftOver: 0, earlier: [], waitsForIncoming: false, spendsFullyMixed: false, ...e };
  const paid = contact ? { contact: contact.payee.contact, amount: recipient.amount, subtractFeeFromAmount: false, note: null } : recipient;
  const spec: DraftSpec = {
    recipient: paid as DraftSpec["recipient"],
    payee: null,
    more,
    source: { kind: "any" },
    fee: feeMode(coins)!,
    change: coins.changeAddress === null ? { kind: "auto" } : { kind: "address", address: coins.changeAddress },
  };
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  client.setQueryData(keys.wallets, watchOnly === null ? [] : [{ walletId: "w1", label: "Main", watchOnly }]);
  client.setQueryData(keys.lockStatus, { locked: false, retryAfterSecs: 0 });
  client.setQueryData(keys.paymentAuth, false);
  const api = { estimate: vi.fn(), prepare: vi.fn(), broadcast: vi.fn(), abandon: vi.fn(), createUnsigned: vi.fn(), close: vi.fn(), ...draft } as unknown as DraftApi;
  const html = renderToStaticMarkup(
    createElement(
      QueryClientProvider,
      { client },
      createElement(
        BackendContext.Provider,
        { value: {} as Backend },
        createElement(ConfirmSheet, {
          confirmed: confirmedOf(spec.recipient, estimate, spec.change, more),
          spec, coins, walletId: "w1", network: NETWORK, draft: api, unsigned, trezor, contact,
          returnFocus: () => null, onCancel: vi.fn(), onOutcome: vi.fn(), onSend: () => null,
        }),
      ),
    ),
  );
  const [before, rest] = html.split("&lt;&lt;");
  const [details, after] = rest === undefined ? [null, ""] : rest.split("&gt;&gt;");
  const ids = (part: string) => [...part.matchAll(/data-testid="([^"]+)"/g)].map((m) => m[1]);
  return { shown: ids(before + after), details: details === null ? null : ids(details), text: (before + after).replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'") };
}

const FEE = "pay-confirm-fee-mode";
const USING = "pay-confirm-using";
const UNSIGNED = "pay-confirm-unsigned";
const EXPERT = [FEE, USING, UNSIGNED];

describe("a window's payment review", () => {
  it("shows the payment, and keeps the fee's target, the coins and Create unsigned in Details", () => {
    const { shown, details, text } = review();
    expect(shown).toEqual(expect.arrayContaining(["pay-confirm-amount", "pay-confirm-address", "pay-confirm-fee", "pay-confirm-total", "pay-confirm-cancel", "pay-confirm-send"]));
    expect(shown.filter((id) => EXPERT.includes(id))).toEqual([]);
    expect(details).toEqual(expect.arrayContaining(EXPERT));
    expect(text).not.toMatch(/blocks|minutes|Any available funds|Do you want to send/);
  });

  it.each<[string, Setup, string, string]>([
    ["a custom fee rate", { coins: { fee: { kind: "custom", duffsPerKb: 10_000 } } }, FEE, "Fee rate"],
    ["another confirmation target", { coins: { fee: { kind: "recommended", targetBlocks: 24 } } }, FEE, "24 blocks"],
    ["selected coins", { coins: { coins: "selected", selected: ["a:0", "b:1"] } }, USING, "2 selected coins"],
    ["fully mixed funds", { coins: { coins: "mixed" } }, USING, "Fully mixed funds only"],
    ["a balance that pays", { draft: { paidFrom: () => "Shielded balance" } }, USING, "Shielded balance"],
  ])("shows %s, chosen by hand, once", (_what, setup, id, words) => {
    const { shown, details, text } = review(setup);
    expect(shown).toContain(id);
    expect(details).not.toContain(id);
    expect(text).toContain(words);
  });

  it.each<[string, Setup, string | RegExp]>([
    ["the mixed coins", { coins: { coins: "mixed" }, estimate: { inputCount: 3 } }, "This payment spends 3 mixed coins."],
    ["ten mixed coins at once", { coins: { coins: "mixed" }, estimate: { inputCount: 10 } }, "weakens your privacy"],
    ["what is left over to the fee", { coins: { coins: "mixed" }, estimate: { leftOver: 5_000 } }, /left over goes to the network fee\./],
    ["a large left-over", { coins: { coins: "mixed" }, estimate: { leftOver: 2_000_000 } }, "Raise the amount to lose less."],
    ["mixed coins in a normal payment", { estimate: { spendsFullyMixed: true } }, "This payment also spends fully mixed coins."],
    ["a payment that waits", { estimate: { waitsForIncoming: true } }, /confirm/],
    ["a high fee", { recipient: to(A, 1_000) }, "Fees are 22% of this amount."],
    ["the fee taken from the amount", { recipient: to(A, 50_000_000, true), estimate: { totalSent: 49_999_774 } }, "The fee is subtracted from the amount"],
    ["a custom change address", { coins: { changeAddress: B } }, "the custom change address may not belong to this wallet"],
  ])("says %s with Details closed", (_what, setup, words) => {
    const { shown, details, text } = review(setup);
    expect(text).toMatch(words);
    expect(details).toContain(UNSIGNED);
    expect(shown).not.toContain(UNSIGNED);
  });

  it.each<[string, Setup, string]>([
    ["under the balance where that shows", { draft: { paidFrom: () => "Shielded balance" } }, "pay-confirm-using-waits"],
    ["in a note where it doesn't, as for a gift card", { draft: { giftOrderId: "g1" } }, "pay-confirm-waits-moved"],
  ])("says once that a payment waits for Dash an earlier one moved: %s", (_what, setup, id) => {
    const said = (waits?: true) => {
      const fundedBy = { credits: null, arrives: 0, cost: 0, grant: null, waits };
      const { shown, details } = review({ ...setup, estimate: { fundedBy } as Partial<TxEstimate> });
      return [...shown, ...details!].filter((of) => /waits/.test(of));
    };
    expect(said(true)).toEqual([id]);
    expect(said()).toEqual([]);
  });

  it("names the custom change address and every recipient whole", () => {
    expect(review({ coins: { changeAddress: B } }).text).toContain(B);
    const many = review({ more: [to(B, 10_000_000)], estimate: { totalSent: 60_000_000 } });
    expect(many.shown).toEqual(expect.arrayContaining(["pay-confirm-recipient-0", "pay-confirm-recipient-1"]));
    expect(many.text).toContain(A);
    expect(many.text).toContain(B);
  });

  it.each<[string, Setup]>([
    ["a watch-only wallet", { watchOnly: true }],
    ["Advanced's unsigned transaction", { unsigned: true }],
    ["a wallet that can't be read", { watchOnly: null }],
  ])("keeps Create unsigned beside Cancel for %s", (_what, setup) => {
    const { shown, details } = review(setup);
    expect(shown).toContain(UNSIGNED);
    expect(shown).not.toContain("pay-confirm-send");
    expect(details).toEqual(expect.arrayContaining([FEE, USING]));
    expect(details).not.toContain(UNSIGNED);
  });

  it.each<[string, Setup]>([
    ["a swap", { draft: { dexSwap: true } }],
    ["a gift card", { draft: { giftOrderId: "g1" } }],
    ["a payment request", { draft: { paymentRequest: { merchant: { kind: "unverified" }, requestHost: "shop.example", memo: null, expiresAt: null } } }],
    ["a Trezor", { watchOnly: true, trezor: true }],
    ["a contact", { contact: { identity: "i1", payee: { contact: "c1", name: "Bob", sub: null, letters: "B" }, other: null, acceptsToo: false, onAccepted: vi.fn() } as unknown as ConfirmContact }],
  ])("offers no Create unsigned for %s, in Details neither", (_what, setup) => {
    const { shown, details } = review(setup);
    expect(shown).toContain("pay-confirm-send");
    expect(details).toContain(FEE);
    expect([...shown, ...details!]).not.toContain(UNSIGNED);
  });

  it("asks only the question that accepts a contact request", () => {
    const contact = { identity: "i1", payee: { contact: "c1", name: "Grace", sub: null, letters: "G" }, other: null, acceptsToo: true, onAccepted: vi.fn() } as unknown as ConfirmContact;
    expect(review({ contact }).text.replace(/\s+/g, " ")).toMatch(/Accept Grace ?'s contact request and send this payment\?/);
    expect(review({ contact: { ...contact, acceptsToo: false } }).text).not.toContain("send this payment?");
  });
});
