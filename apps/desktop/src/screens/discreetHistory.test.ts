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
import { withoutNames } from "../format/tx";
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
