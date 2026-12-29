// Regression tests for #720: discreet mode masks amounts and fees across Activity rows,
// Activity table, SourceDetailSheet, and TxDetailSheet.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import type { Backend } from "../api/backend";
import type { NetworkInfo, ShieldedActivity, TxDetails, TxRow } from "../api/generated/types";
import { BackendContext, keys } from "../api/queries";
import { ui } from "../app/ui";
import { rowMark, withoutNames } from "../format/tx";
import { decorateActivityRow } from "../history/sourceRows";
import { TxGroups, TxTable, type RowContext } from "../components/history";
import { display } from "../format/display";
import { SourceDetailSheet } from "./SourceDetailSheet";
import { TxDetailSheet, TxTechnical } from "./TxDetailSheet";

const TESTNET: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
const stubBackend = { locale: "en-US", now: () => new Date("2026-04-10T12:00:00Z") } as unknown as Backend;

const SAMPLE_ROW: TxRow = {
  txid: "a".repeat(64),
  recordIndex: 0,
  txType: "recvWithAddress",
  category: "received",
  status: { kind: "confirmed", confirmations: 6, instantLocked: true, chainLocked: true, maturesIn: null },
  timestamp: 1_775_822_400,
  blockHeight: 100,
  amount: 125_000_000,
  fee: null,
  address: "yWHKdVJW7zCuzVLUvaa1xrUFVsbbvFdbQm",
  label: "Coffee refund",
  countsTowardBalance: true,
  involvesWatchOnly: false,
};

const SAMPLE_DETAILS: TxDetails = {
  txid: SAMPLE_ROW.txid,
  status: SAMPLE_ROW.status,
  timestamp: SAMPLE_ROW.timestamp,
  blockHeight: 100,
  blockHash: null,
  rows: [SAMPLE_ROW],
  fee: 226,
  sizeBytes: 225,
  rawHex: "",
  label: "Coffee refund",
  message: null,
  inputs: [{ previousTxid: "b".repeat(64), previousVout: 0, address: "ySender", amount: 125_000_226, isMine: false }],
  outputs: [{ vout: 0, address: SAMPLE_ROW.address, amount: 125_000_000, isMine: true, isChange: false, dataHex: null }],
};

const SHIELDED_RECORD: ShieldedActivity = {
  id: "sh1",
  kind: "received",
  direction: "in",
  status: "confirmed",
  credits: "50000000000", // 0.5 DASH
  feeCredits: "10000000", // 0.0001 DASH
  createdAt: 1_775_822_400,
  blockHeight: 1_200_100,
  memo: "Lunch",
  counterparty: null,
};

function makeCtx(discreet: boolean): RowContext {
  return {
    now: new Date("2026-04-10T12:00:00Z"),
    locale: "en-US",
    display: display({ unit: "dash", decimalDigits: 2 }, TESTNET, false),
    discreet,
    fiat: { shown: false, stale: false, text: () => null, view: undefined, staleTitle: undefined },
  };
}

function wrap(node: ReturnType<typeof createElement>, client = new QueryClient({ defaultOptions: { queries: { retry: false } } })) {
  return renderToStaticMarkup(
    createElement(BackendContext.Provider, { value: stubBackend }, createElement(QueryClientProvider, { client }, node)),
  );
}

describe("Home's rows while balances are hidden (DP3-07 D8)", () => {
  const TO = "tdash1kpqownaddressxyz0123456789";
  const bob = { identity: "4EfA93rvVJ4i5eF", username: "bob", displayName: "Bob Builder" } as unknown as TxRow["counterparty"];
  const rows: [string, Partial<TxRow>, string][] = [
    ["a contact who paid", { counterparty: bob, label: null }, "Received"],
    ["a contact who was paid", { counterparty: bob, txType: "sendToAddress", category: "sent", amount: -5_000_000 }, "Sent"],
    ["a label", {}, "Received"],
    ["a send labelled as an unshield is", { txType: "sendToAddress", category: "sent", amount: -5_000_000, label: "Unshield" }, "Sent"],
    ["a username's registration", { txType: "assetLock", category: "platform", amount: -5_000_000, label: null, purpose: { kind: "usernameRegistration", username: "alice" } }, "Identity created"],
    ["a move to Shielded", { txType: "assetLock", category: "platform", amount: -5_000_000, label: null, purpose: { kind: "shield" } }, "Shield"],
    ["a username paid from Platform", { txid: `platform:toIdentity:register-42-${TO}`, address: null, label: null, txType: "sendToOther", category: "platform", amount: -5_000_000 }, "Top Up"],
    ["what Platform saw arrive", { txid: `platform:incoming:seen-1200000-${TO}`, address: TO, label: null }, "Received"],
  ];
  it.each(rows)("%s: says what it is, and nothing of whom, where or how much", (_, over, title) => {
    const row = { ...SAMPLE_ROW, address: TO, ...over };
    const html = wrap(createElement(TxGroups, { rows: [withoutNames(row)], ctx: makeCtx(true), onOpen: () => {}, testIdPrefix: "overview", decorate: (r) => decorateActivityRow(r, new Map()) }));
    expect(html).toContain(title);
    for (const secret of [TO, TO.slice(0, 8), TO.slice(-6), "Bob", "bob", ">BB<", "alice", "Coffee", "1.25", "0.05"]) expect(html, secret).not.toContain(secret);
  });
  it("a row's mark stays its own, and never holds an address", () => {
    expect(rowMark("a".repeat(64))).toBe("a".repeat(64));
    const seen = (address: string) => rowMark(`platform:incoming:seen-1200000-${address}`);
    expect(seen(TO)).toMatch(/^platform:incoming:seen-1200000-\d+$/);
    expect(seen(TO)).not.toBe(seen(`${TO}a`));
  });
});

describe("discreet mode in Activity and details sheets (#720)", () => {
  afterEach(() => {
    ui.set({ discreet: false });
  });

  it("masks Activity list and table amounts when discreet is enabled", () => {
    const clearList = wrap(createElement(TxGroups, { rows: [SAMPLE_ROW], ctx: makeCtx(false), onOpen: () => {}, testIdPrefix: "tx" }));
    expect(clearList).toContain("+1.25");

    const maskedList = wrap(createElement(TxGroups, { rows: [SAMPLE_ROW], ctx: makeCtx(true), onOpen: () => {}, testIdPrefix: "tx" }));
    expect(maskedList).not.toContain("1.25");
    expect(maskedList).toContain("#.##");

    const nameless = wrap(createElement(TxGroups, { rows: [withoutNames(SAMPLE_ROW)], ctx: makeCtx(true), onOpen: () => {}, testIdPrefix: "overview" }));
    expect(nameless).toContain("Received");
    expect(nameless).not.toContain("Coffee refund");
    expect(nameless).not.toContain(SAMPLE_ROW.address!);

    const clearTable = wrap(createElement(TxTable, { rows: [SAMPLE_ROW], ctx: makeCtx(false), onOpen: () => {}, sort: "newestFirst", onSort: () => {} }));
    expect(clearTable).toContain("+1.25");

    const maskedTable = wrap(createElement(TxTable, { rows: [SAMPLE_ROW], ctx: makeCtx(true), onOpen: () => {}, sort: "newestFirst", onSort: () => {} }));
    expect(maskedTable).not.toContain("1.25");
    expect(maskedTable).toContain("#.##");
  });

  it("masks SourceDetailSheet amount and fee when discreet is enabled", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    client.setQueryData(keys.shieldedHistory("w1"), [SHIELDED_RECORD]);
    client.setQueryData(keys.platformActivity("w1"), []);

    ui.set({ discreet: false });
    const clear = wrap(createElement(SourceDetailSheet, { walletId: "w1", txid: "shielded:received:sh1", network: TESTNET }), client);
    expect(clear).toContain("+0.50");
    expect(clear).toContain("0.0001");

    ui.set({ discreet: true });
    const masked = wrap(createElement(SourceDetailSheet, { walletId: "w1", txid: "shielded:received:sh1", network: TESTNET }), client);
    expect(masked).not.toContain("0.50");
    expect(masked).not.toContain("0.0001");
    expect(masked).toContain("#.##");
  });

  it("masks TxDetailSheet headline amount and TxTechnical fee/inputs/outputs when discreet is enabled", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    client.setQueryData(keys.txDetail("w1", SAMPLE_DETAILS.txid), SAMPLE_DETAILS);

    ui.set({ discreet: false });
    const clearDetail = wrap(createElement(TxDetailSheet, { walletId: "w1", txid: SAMPLE_DETAILS.txid, network: TESTNET }), client);
    expect(clearDetail).toContain("1.25");
    const clearTech = wrap(createElement(TxTechnical, { d: SAMPLE_DETAILS, network: TESTNET, walletId: "w1" }), client);
    expect(clearTech).toContain("0.00000226");
    expect(clearTech).toContain("1.25000226");

    ui.set({ discreet: true });
    const maskedDetail = wrap(createElement(TxDetailSheet, { walletId: "w1", txid: SAMPLE_DETAILS.txid, network: TESTNET }), client);
    expect(maskedDetail).not.toContain("1.25");
    expect(maskedDetail).toContain("#.##");
    const maskedTech = wrap(createElement(TxTechnical, { d: SAMPLE_DETAILS, network: TESTNET, walletId: "w1" }), client);
    expect(maskedTech).not.toContain("0.00000226");
    expect(maskedTech).not.toContain("1.25000226");
    expect(maskedTech).toContain("#.##");
  });
});
