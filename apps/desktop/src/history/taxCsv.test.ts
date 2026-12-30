import { afterEach, describe, expect, it } from "vitest";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { device, installDeviceBridge, webDeviceInfo } from "../app/device";
import { loadLanguage } from "../i18n";
import type { HistoryRequest, TxNote, TxRow, TxStatusKindName, TxTypeName } from "../api/generated/types";
import { defaultTaxClass, taxClassOf, taxClassTitle } from "./taxCategory";
import { allHistory, dashText, exportTax, fiatValue, taxBitCsv, taxFileName, taxReportCsv, utcText } from "./taxCsv";

const TX = (n: number) => n.toString(16).padStart(64, "0");

function row(txType: TxTypeName, amount: number, extra: Partial<TxRow> = {}, status: TxStatusKindName = "confirmed"): TxRow {
  return {
    txid: TX(1),
    recordIndex: 0,
    txType,
    category: "sent",
    status: { kind: status, confirmations: 6, instantLocked: false, chainLocked: true, maturesIn: null },
    timestamp: 1_800_000_000,
    blockHeight: 100,
    amount,
    fee: null,
    address: null,
    label: null,
    countsTowardBalance: true,
    involvesWatchOnly: false,
    ...extra,
  } as TxRow;
}

const note = (txid: string, n: Partial<TxNote>): [string, TxNote] => [txid, { txid, note: null, category: null, updatedAt: 0, ...n }];
const lines = (csv: string) => csv.split("\r\n").filter(Boolean);

describe("tax categories", () => {
  it("defaults each kind of record to the category a tax tool expects", () => {
    expect(defaultTaxClass(row("recvWithAddress", 5))).toBe("income");
    expect(defaultTaxClass(row("generated", 5))).toBe("income");
    expect(defaultTaxClass(row("recvWithCoinJoin", 5))).toBe("income");
    expect(defaultTaxClass(row("sendToAddress", -5))).toBe("expense");
    expect(defaultTaxClass(row("coinJoinSend", -5))).toBe("expense");
    expect(defaultTaxClass(row("dataTransaction", -5))).toBe("expense");
  });

  it("keeps money that never left the wallet out of the four: mixing, self-sends, masternode transactions", () => {
    for (const t of ["sendToSelf", "coinJoinMixing", "coinJoinCollateralPayment", "coinJoinMakeCollaterals", "coinJoinCreateDenominations", "masternodeRegistration", "masternodeUpdate"] as const) {
      expect(defaultTaxClass(row(t, -1)), t).toBe("internal");
    }
  });

  it("makes shielding and identity funding a transfer out, and Platform transfers follow their sign", () => {
    expect(defaultTaxClass(row("assetLock", -100))).toBe("transferOut");
    expect(defaultTaxClass(row("platformTransfer", 100))).toBe("transferIn");
    expect(defaultTaxClass(row("platformTransfer", -100))).toBe("transferOut");
    expect(defaultTaxClass(row("other", 1))).toBe("income");
    expect(defaultTaxClass(row("other", -1))).toBe("expense");
  });

  it("lets the user's choice win over the default", () => {
    const r = row("recvWithAddress", 5);
    expect(taxClassOf(r, new Map([note(r.txid, { category: "transferIn" })]))).toBe("transferIn");
    expect(taxClassOf(r, new Map([note(r.txid, { note: "only a note" })]))).toBe("income");
    expect(taxClassOf(r, undefined)).toBe("income");
  });
});

describe("tax export values", () => {
  it("writes DASH with eight decimals and a sign", () => {
    expect(dashText(123_456_789)).toBe("1.23456789");
    expect(dashText(-1)).toBe("-0.00000001");
    expect(dashText(0)).toBe("0.00000000");
    expect(dashText(2_100_000_000_000_000)).toBe("21000000.00000000");
  });

  it("works out the fiat value exactly and rounds half up to the cent", () => {
    expect(fiatValue(100_000_000, "31.25")).toBe("31.25");
    expect(fiatValue(-50_000_000, "31.25")).toBe("15.63");
    expect(fiatValue(1, "0.1")).toBe("0.00");
    expect(fiatValue(33_333_333, "0.03")).toBe("0.01");
    expect(fiatValue(12_345_678_901, "1234.56789012")).toBe("152415.79");
    expect(fiatValue(100_000_000, "1e3")).toBeNull();
    expect(fiatValue(100_000_000, "-1")).toBeNull();
  });

  it("writes UTC times with a Z", () => {
    expect(utcText(1_800_000_000)).toBe("2027-01-15T08:00:00Z");
    expect(utcText(null)).toBe("");
  });

  it("names the files with the local date", () => {
    expect(taxFileName("taxReport", new Date(2026, 10, 1))).toBe("DashPay Desktop tax report 2026-11-01.csv");
    expect(taxFileName("taxBit", new Date(2026, 0, 9))).toBe("DashPay Desktop TaxBit 2026-01-09.csv");
  });

  it("names the app as a phone does on a phone", () => {
    const desktop = device.info;
    installDeviceBridge({ info: webDeviceInfo("Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148", "") });
    try {
      expect(taxFileName("taxReport", new Date(2026, 10, 1))).toBe("DashPay tax report 2026-11-01.csv");
    } finally {
      installDeviceBridge({ info: desktop });
    }
  });
});

describe("the tax files in another language", () => {
  afterEach(() => ui.set({ prefs: DEFAULT_PREFS }));

  it("keep their categories in English while the app's labels are translated", async () => {
    const rows = [
      row("sendToSelf", -1_000, { txid: TX(1), fee: 1_000 }),
      row("recvWithAddress", 5, { txid: TX(2) }),
      row("sendToAddress", -5, { txid: TX(3) }),
      row("platformTransfer", 5, { txid: TX(4) }),
      row("platformTransfer", -5, { txid: TX(5) }),
    ];
    for (const language of ["de", "ar"] as const) {
      ui.set({ prefs: { ...DEFAULT_PREFS, language } });
      await loadLanguage();
      expect(taxClassTitle("internal")).not.toBe("Internal");
      expect(lines(taxReportCsv(rows, undefined)).slice(1).map((l) => l.split(",")[1])).toEqual(['"Internal"', '"Income"', '"Expense"', '"Transfer In"', '"Transfer Out"']);
      expect(lines(taxBitCsv(rows, undefined)).slice(1).map((l) => l.split(",")[1])).toEqual(['"Expense"', '"Income"', '"Expense"', '"Transfer In"', '"Transfer Out"']);
    }
  });
});

describe("the tax report", () => {
  it("lists each record with its category, fee, value then, label and note, and leaves out what never happened", () => {
    const send = row("sendToAddress", -150_000_000, { txid: TX(1), fee: 50_000_000, label: "Rent", fiatThen: { currency: "EUR", price: "40.00", rateAt: 0, source: "coinGecko" } as unknown as TxRow["fiatThen"] });
    const recv = row("recvWithAddress", 100_000_000, { txid: TX(2) });
    const gone = row("sendToAddress", -1, { txid: TX(3) }, "conflicted");
    const dropped = row("sendToAddress", -1, { txid: TX(4) }, "abandoned");
    const csv = taxReportCsv([send, recv, gone, dropped], new Map([note(TX(1), { note: "March" }), note(TX(2), { category: "transferIn" })]));
    expect(lines(csv)).toEqual([
      '"Date (UTC)","Category","Amount (DASH)","Fee (DASH)","Value then","Currency","Price per DASH","Label","Note","Transaction ID"',
      `"2027-01-15T08:00:00Z","Expense","-1.50000000","0.50000000","60.00","EUR","40.00","Rent","March","${TX(1)}"`,
      `"2027-01-15T08:00:00Z","Transfer In","1.00000000","","","","","","","${TX(2)}"`,
    ]);
    expect(csv.endsWith("\r\n")).toBe(true);
  });

  it("never lets a label or note run as a spreadsheet formula, and doubles quotes", () => {
    const r = row("recvWithAddress", 1, { label: '=HYPERLINK("http://x")' });
    for (const lead of ["=", "+", "-", "@", "\t", "\r"]) {
      const csv = taxReportCsv([r], new Map([note(r.txid, { note: `${lead}cmd` })]));
      expect(lines(csv)[1]).toContain(`"'${lead}cmd"`);
    }
    expect(lines(taxReportCsv([r], undefined))[1]).toContain('"\'=HYPERLINK(""http://x"")"');
  });
});

describe("the TaxBit file", () => {
  it("uses TaxBit's columns and types, splits a send into its amount and fee, and keeps only the fee of an internal move", () => {
    const send = row("sendToAddress", -150_000_000, { txid: TX(1), fee: 1_000 });
    const recv = row("recvWithAddress", 100_000_000, { txid: TX(2) });
    const mixing = row("coinJoinMixing", -2_000, { txid: TX(3), fee: 2_000 });
    const selfSend = row("sendToSelf", -500, { txid: TX(4) });
    const lock = row("assetLock", -30_000_000, { txid: TX(5), fee: 300 });
    const zero = row("coinJoinCreateDenominations", 0, { txid: TX(6) });
    const csv = lines(taxBitCsv([send, recv, mixing, selfSend, lock, zero], undefined));
    expect(csv[0]).toBe(
      '"Date and Time","Transaction Type","Sent Quantity","Sent Currency","Sending Source","Received Quantity","Received Currency","Receiving Destination","Fee","Fee Currency","Exchange Transaction ID","Blockchain Transaction Hash"',
    );
    const t = "2027-01-15T08:00:00Z";
    expect(csv.slice(1)).toEqual([
      `"${t}","Expense","1.49999000","DASH","Dash Wallet","","","","0.00001000","DASH","","${TX(1)}"`,
      `"${t}","Income","","","","1.00000000","DASH","Dash Wallet","","","","${TX(2)}"`,
      `"${t}","Expense","0.00002000","DASH","Dash Wallet","","","","","","","${TX(3)}"`,
      `"${t}","Expense","0.00000500","DASH","Dash Wallet","","","","","","","${TX(4)}"`,
      `"${t}","Transfer Out","0.29999700","DASH","Dash Wallet","","","","0.00000300","DASH","","${TX(5)}"`,
    ]);
  });

  it("counts a send's fee once, on its first send record, when it paid several recipients", () => {
    // dw-engine: every record carries the whole fee; only the first send record's amount includes it.
    const toA = row("sendToAddress", -(100_000_000 + 1_000), { txid: TX(8), recordIndex: 0, fee: 1_000 });
    const toB = row("sendToAddress", -50_000_000, { txid: TX(8), recordIndex: 1, fee: 1_000 });
    const t = "2027-01-15T08:00:00Z";
    expect(lines(taxBitCsv([toB, toA], undefined)).slice(1)).toEqual([
      `"${t}","Expense","0.50000000","DASH","Dash Wallet","","","","","","","${TX(8)}"`,
      `"${t}","Expense","1.00000000","DASH","Dash Wallet","","","","0.00001000","DASH","","${TX(8)}"`,
    ]);
    const report = lines(taxReportCsv([toA, toB], undefined)).slice(1).map((l) => l.split(",")[3]);
    expect(report).toEqual(['"0.00001000"', '""']);
  });

  it("follows the user's category", () => {
    const r = row("recvWithAddress", 100, { txid: TX(7) });
    expect(lines(taxBitCsv([r], new Map([note(TX(7), { category: "transferIn" })])))[1]).toContain('"Transfer In"');
  });
});

describe("exporting", () => {
  it("reads every page, keeps what the filter keeps, and saves the chosen format", async () => {
    const pages: HistoryRequest[] = [];
    const rows = [row("recvWithAddress", 1, { txid: TX(1) }), row("sendToAddress", -1, { txid: TX(2) })];
    const b = {
      historyPage: async (_w: string, req: HistoryRequest) => {
        pages.push(req);
        return req.cursor === null ? { rows: [rows[0]], nextCursor: "c1", total: 2 } : { rows: [rows[1]], nextCursor: null, total: 2 };
      },
      txNotes: async () => [note(TX(2), { category: "transferOut" })[1]],
      saveFileAs: async (_p: string, name: string, data: string) => `${name}:${atob(data)}`,
    } as unknown as Parameters<typeof exportTax>[0];
    const filter = { sort: "oldestFirst", categories: [], text: null } as unknown as Omit<HistoryRequest, "cursor" | "limit">;
    const saved = await exportTax(b, "w", filter, "taxReport", new Date(2026, 10, 1), (r, n) => taxClassOf(r, n) === "transferOut");
    expect(pages.map((p) => [p.cursor, p.limit])).toEqual([
      [null, 500],
      ["c1", 500],
    ]);
    expect(saved).toMatch(/^DashPay Desktop tax report 2026-11-01\.csv:/);
    expect(saved).toContain(TX(2));
    expect(saved).not.toContain(TX(1));
  });

  it("stops paging when the cursor repeats", async () => {
    let calls = 0;
    const b = { historyPage: async () => (calls++, { rows: [], nextCursor: "same", total: 0 }) } as unknown as Parameters<typeof allHistory>[0];
    await allHistory(b, "w", {} as Omit<HistoryRequest, "cursor" | "limit">);
    expect(calls).toBe(2);
  });

  it("does not read history or notes for an unmatchable search", async () => {
    let historyCalls = 0;
    let noteCalls = 0;
    const b = {
      historyPage: async () => (historyCalls++, { rows: [], nextCursor: null, total: 0 }),
      txNotes: async () => (noteCalls++, []),
      saveFileAs: async () => "/tmp/history.csv",
    } as unknown as Parameters<typeof exportTax>[0];
    const saved = await exportTax(b, "w", { sort: "newestFirst", categories: [], text: "x".repeat(257) }, "taxReport", new Date());
    expect(saved).toBeNull();
    expect(historyCalls).toBe(0);
    expect(noteCalls).toBe(0);
  });
});

describe("own moves (TxRow.ownMove)", () => {
  it("are internal whatever their type or sign", () => {
    expect(defaultTaxClass({ txType: "assetLock", amount: -100, ownMove: true })).toBe("internal");
    expect(defaultTaxClass({ txType: "platformTransfer", amount: 100, ownMove: true })).toBe("internal");
    expect(defaultTaxClass({ txType: "assetLock", amount: -100, ownMove: false })).toBe("transferOut");
  });
});
