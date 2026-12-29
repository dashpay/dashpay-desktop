import { describe, expect, it } from "vitest";
import type { TxCategoryName, TxPurpose, TxRow, TxStatusInfo, TxTypeName } from "../api/generated/types";
import { ui } from "../app/ui";
import { contactAside, purposeTitle, txNoteLine, contactHandle, contactLetters, contactLine, contactName, dateRange, dayTitle, detailBoundDate, detailDate, rowWhen, timeOfDay, detailWhat, detailWho, figureType, firstShownRows, groupAmount, groupByDay, groupChip, groupConsecutiveMixing, groupHistoryRows, historyBucketTitle, lockArrived, phoneChip, rowParty, shortAddress, shownAmount, tableTypeTitle, txChip, txIcon, txTitle, TxTitle, typeTitle, type TxIcon } from "./tx";
import { mergeActivity } from "../history/sourceRows";

const status = (over: Partial<TxStatusInfo> = {}): TxStatusInfo => ({
  kind: "confirmed",
  confirmations: 10,
  instantLocked: false,
  chainLocked: true,
  maturesIn: null,
  ...over,
});

describe("titles", () => {
  it("prefers the label and never shows an address", () => {
    expect(txTitle({ txType: "recvWithAddress", category: "received", amount: 1, label: "Coffee refund" })).toBe("Coffee refund");
    expect(txTitle({ txType: "recvWithAddress", category: "received", amount: 1, label: null })).toBe("Received");
  });

  it("says the engine's own Unshield label in the app's language", () => {
    const row = { txType: "platformTransfer", category: "platform", amount: 1, label: "Unshield" } as const;
    expect(txTitle(row)).toBe(TxTitle.unshield);
    expect(detailWho({ ...row, address: null })).toBe(TxTitle.unshield);
    expect(txTitle({ ...row, label: "Rent" })).toBe("Rent");
  });

  it("leaves the user's own label Unshield as it is written, in any language", () => {
    const { language } = ui.get().prefs;
    ui.set({ prefs: { ...ui.get().prefs, language: "en-XA" } });
    try {
      const engines = { txType: "platformTransfer", category: "platform", amount: 1, label: "Unshield", address: "yAddress" } as const;
      expect(txTitle(engines)).toBe(TxTitle.unshield);
      expect(TxTitle.unshield).not.toBe("Unshield");
      for (const own of [
        { ...engines, txType: "recvWithAddress", category: "received" },
        { ...engines, txType: "sendToAddress", category: "sent", amount: -1 },
        { ...engines, purpose: { kind: "fromPlatform" } },
      ] as const) {
        expect(txTitle(own), own.txType).toBe("Unshield");
        expect(detailWho(own), own.txType).toBe("Unshield");
        expect(rowParty(own), own.txType).toBe("Unshield");
      }
    } finally {
      ui.set({ prefs: { ...ui.get().prefs, language } });
    }
  });

  it("names a DashPay counterparty after the label, by its short identity id while it has no name (DP3-02)", () => {
    const bob = { identity: "8GopL", username: "bob", displayName: "Bob Builder", avatarUrl: null };
    const recv = { txType: "recvWithAddress", category: "received", amount: 1, label: null } as const;
    expect(contactName(bob)).toBe("Bob Builder");
    expect(contactName({ ...bob, displayName: null })).toBe("@bob");
    expect(contactName({ ...bob, displayName: "", username: null })).toBe("8GopL");
    expect(contactName({ ...bob, displayName: "  Bob  " })).toBe("Bob");
    expect(contactName({ ...bob, displayName: " \t " })).toBe("@bob");
    expect(contactName(undefined)).toBeNull();
    expect(txTitle({ ...recv, counterparty: bob })).toBe("Bob Builder");
    expect(txTitle({ ...recv, counterparty: { ...bob, displayName: null, username: null } })).toBe("8GopL");
    expect(txTitle({ ...recv, label: "Rent", counterparty: bob })).toBe("Rent");
    expect(txTitle({ ...recv, label: "Rent", counterparty: bob }, true)).toBe("Bob Builder");
    expect(txTitle({ ...recv, label: "Rent", counterparty: undefined }, true)).toBe("Rent");
    expect(txNoteLine({ label: "Rent", counterparty: bob })).toBe("Rent");
    expect(txNoteLine({ label: "  ", counterparty: bob })).toBeNull();
    expect(txNoteLine({ label: "Rent", counterparty: undefined })).toBeNull();
    expect(txTitle({ ...recv, label: "Rent", counterparty: undefined })).toBe("Rent");
    expect(rowParty({ txType: "recvWithAddress", label: null, address: "yAddr", counterparty: { ...bob, displayName: null } })).toBe("@bob");
    expect(rowParty({ txType: "recvWithAddress", label: "Rent", address: "yAddr", counterparty: bob })).toBe("Rent");
    expect(rowParty({ txType: "recvWithAddress", label: null, address: "yAddr", counterparty: { ...bob, displayName: null, username: null } })).toBe("8GopL");
    expect(rowParty({ txType: "recvWithAddress", label: null, address: "yAddr", counterparty: bob })).toBe("Bob Builder (@bob)");
    expect(rowParty({ txType: "recvWithAddress", label: null, address: "yAddr", counterparty: undefined })).toBe("yAddr");
    expect(contactHandle(bob)).toBe("@bob");
    expect(contactHandle({ ...bob, username: null })).toBe("8GopL");
    expect(contactHandle({ ...bob, displayName: null })).toBeNull();
    expect(contactHandle(undefined)).toBeNull();
    expect(contactLine(bob)).toBe("Bob Builder (@bob)");
    expect(contactLine(undefined)).toBeNull();
  });

  it("IOS-029 a named counterparty's avatar letters; none without a name, so the type icon stays (DP3-07 D1)", () => {
    const bob = { identity: "8GopL", username: "bob", displayName: "Bob Builder", avatarUrl: null };
    expect(contactLetters(bob)).toBe("BB");
    expect(contactLetters({ ...bob, displayName: null })).toBe("B");
    expect(contactLetters({ ...bob, displayName: " \t " })).toBe("B");
    expect(contactLetters({ ...bob, displayName: null, username: null })).toBeNull();
    expect(contactLetters({ ...bob, displayName: "", username: null })).toBeNull();
    expect(contactLetters(undefined)).toBeNull();
    // A name without a letter says less than the type icon.
    expect(contactLetters({ ...bob, displayName: "🚀 123" })).toBeNull();
  });

  it("names the contact aloud when a label takes the title (DP3-07 D13)", () => {
    const bob = { identity: "8GopL", username: "bob", displayName: "Bob Builder", avatarUrl: null };
    expect(contactAside({ amount: 5, counterparty: bob }, "Coffee refund")).toBe("from Bob Builder");
    expect(contactAside({ amount: -5, counterparty: bob }, "Lunch")).toBe("to Bob Builder");
    expect(contactAside({ amount: -5, counterparty: { ...bob, displayName: null } }, "Lunch")).toBe("to @bob");
    expect(contactAside({ amount: 5, counterparty: { ...bob, displayName: null, username: null } }, "Lunch")).toBe("from 8GopL");
    // The title already names the contact, or there is no contact.
    expect(contactAside({ amount: 5, counterparty: bob }, "Bob Builder")).toBeNull();
    expect(contactAside({ amount: 5, counterparty: undefined }, "Coffee refund")).toBeNull();
  });

  it("names who and what happened with the activity row's words", () => {
    const bob = { identity: "8GopL", username: "bob", displayName: "Bob Builder", avatarUrl: null };
    const recv = { txType: "recvWithAddress", category: "received", amount: 1, label: null, address: "y" + "a".repeat(33) } as const;
    expect(detailWhat(recv)).toBe("Received");
    expect(detailWho(recv)).toBe(shortAddress(recv.address));
    expect(detailWho({ ...recv, counterparty: bob })).toBe("Bob Builder");
    expect(detailWhat(recv)).toBe("Received");
    expect(detailWho({ ...recv, label: "Alice" })).toBe("Alice");
    expect(detailWhat({ txType: "sendToAddress", category: "sent", amount: -1 })).toBe("Sent");
    expect(detailWhat({ txType: "coinJoinMixing", category: "coinJoin", amount: 0 })).toBe("CoinJoin");
    expect(detailWhat({ txType: "sendToSelf", category: "internalTransfer", amount: -226 })).toBe("Sent to yourself");
    const lock = { txType: "assetLock", category: "platform", amount: -1, purpose: { kind: "usernameRegistration", username: "dwdemo2611" } } as const;
    expect(detailWhat(lock)).toBe("Username @dwdemo2611");
    expect(detailWho({ txType: "recvWithAddress", label: "  ", address: null, counterparty: undefined })).toBeNull();
  });

  it("maps dash-qt types to iOS titles", () => {
    expect(typeTitle("coinJoinMixing", "coinJoin", 0)).toBe("CoinJoin");
    expect(typeTitle("recvWithAddress", "reward", 5)).toBe("Masternode reward");
    expect(typeTitle("generated", "reward", 5)).toBe("Mined");
    expect(typeTitle("other", "other", -1)).toBe("Sent");
    expect(typeTitle("assetLock", "platform", -1)).toBe("Top Up");
    expect(typeTitle("platformTransfer", "platform", 5)).toBe("Received");
    const lock = { txType: "assetLock", category: "platform", amount: -1, label: null } as const;
    expect(txTitle({ ...lock, purpose: { kind: "usernameRegistration", username: "alice" } })).toBe("Username @alice");
    expect(txTitle({ ...lock, purpose: { kind: "usernameRegistration", username: "@alice" } })).toBe("Username @alice");
    expect(txTitle({ ...lock, label: "Rent", purpose: { kind: "usernameRegistration", username: "alice" } })).toBe("Rent");
    expect(txTitle({ ...lock, purpose: { kind: "shield" } })).toBe("Shield");
    expect(detailWhat({ ...lock, purpose: { kind: "shield" } })).toBe("Shield");
    expect(txIcon("assetLock", status(), -1, { kind: "shield" })).toBe("internalTransfer");
    expect(txTitle(lock)).toBe("Top Up");
  });
});

describe("chips and icons", () => {
  it("is quiet when settled", () => {
    expect(txChip(status())).toBeNull();
    expect(txChip(status({ kind: "unconfirmed", chainLocked: false }))).toBe("Pending");
    expect(txChip(status({ kind: "unconfirmed", instantLocked: true, chainLocked: false }))).toBe("InstantSend");
    expect(txChip(status({ kind: "confirming", instantLocked: true, chainLocked: false }))).toBe("InstantSend");
    expect(txChip(status({ kind: "abandoned" }))).toBe("Abandoned");
    expect(txChip(status({ kind: "abandoned", dropped: { cause: "invalidSource", state: { kind: "releasing" } } }))).toBe("Dropped");
  });

  it("marks failures with the error icon", () => {
    expect(txIcon("sendToAddress", status({ kind: "conflicted" }), -5)).toBe("error");
    expect(txIcon("sendToSelf", status(), 0)).toBe("internalTransfer");
    expect(txIcon("recvWithAddress", status(), 5)).toBe("received");
    expect(txIcon("sendToAddress", status(), 0)).toBe("sent");
  });

  it("shows a self-send fee as money that left", () => {
    expect(shownAmount(-429, "sendToSelf")).toEqual({ duffs: -429, signed: true });
    expect(shownAmount(-429, "platformTransfer")).toEqual({ duffs: 429, signed: false });
    expect(shownAmount(-429, "sendToAddress")).toEqual({ duffs: -429, signed: true });
  });

  it("groups adjacent mixing rows for list mode", () => {
    const row = (txid: string, txType: "coinJoinMixing" | "sendToAddress"): any => ({ txid, recordIndex: 0, txType, category: txType === "coinJoinMixing" ? "coinJoin" : "sent", amount: -1000, status: status(), timestamp: 1, blockHeight: 1, fee: 0, address: null, label: null, countsTowardBalance: true, involvesWatchOnly: false });
    const grouped = groupConsecutiveMixing([row("a", "coinJoinMixing"), row("b", "coinJoinMixing"), row("c", "sendToAddress"), row("d", "coinJoinMixing")]);
    expect(grouped).toHaveLength(3);
    expect("kind" in grouped[0] && grouped[0].rows).toHaveLength(2);
    expect(grouped[1]).toMatchObject({ txid: "c" });
    expect(grouped[2]).toMatchObject({ txid: "d" });
    expect("kind" in grouped[2]).toBe(false);
  });

  it("adds a group's amounts exactly, and gives no total past what a number holds exactly", () => {
    const row = (amount: number): any => ({ txid: "a", recordIndex: 0, txType: "recvWithCoinJoin", amount });
    expect(groupAmount([row(-1000), row(250), row(-1)])).toBe(-751);
    const big = 2 ** 52;
    expect(groupAmount([row(big), row(big - 1)])).toBe(Number.MAX_SAFE_INTEGER);
    expect(groupAmount([row(big), row(big)])).toBeNull();
    expect(groupAmount([row(-big), row(-big)])).toBeNull();
    expect(groupAmount([row(2 ** 53), row(-1)])).toBeNull();
  });

  it("Home's recent rows count a mixing run once, so payments stay beside it (issue 1685)", () => {
    const DAY = 86_400;
    const row = (txid: string, txType: "coinJoinMixing" | "recvWithAddress", timestamp: number): any => ({ txid, recordIndex: 0, txType, category: txType === "coinJoinMixing" ? "coinJoin" : "received", amount: 1000, status: status(), timestamp, blockHeight: 1, fee: 0, address: null, label: null, countsTowardBalance: true, involvesWatchOnly: false });
    const mixing = Array.from({ length: 30 }, (_, i) => row(`m${i}`, "coinJoinMixing", 10 * DAY + DAY / 2 - i));
    const payments = ["p0", "p1", "p2", "p3", "p4", "p5"].map((txid, i) => row(txid, "recvWithAddress", (9 - i) * DAY + DAY / 2));
    const shown = firstShownRows([...mixing, ...payments], 5).map((r) => r.txid);
    expect(shown).toEqual([...mixing.map((r) => r.txid), "p0", "p1", "p2", "p3"]);
    expect(firstShownRows([row("a", "coinJoinMixing", 2 * DAY + DAY / 2), row("b", "coinJoinMixing", DAY + DAY / 2)], 1).map((r) => r.txid)).toEqual(["a"]);
    const sameDay = [...mixing.slice(0, 5), row("r", "recvWithAddress", 10 * DAY + DAY / 2 - 100)];
    expect(firstShownRows(sameDay, 5).map((r) => r.txid)).toEqual(["m0", "m1", "m2", "m3", "m4", "r"]);
    const older = { ...row("platform", "recvWithAddress", 7 * DAY), source: "platform" };
    const page = mixing.slice(0, 20);
    expect(firstShownRows(mergeActivity(page, true, [older]), 5).map((r) => r.txid)).toEqual(page.map((r) => r.txid));
    const undated = row("u", "recvWithAddress", 0);
    expect(firstShownRows([undated, ...payments], 5).map((r) => r.txid)).toEqual(["u", "p0", "p1", "p2", "p3"]);
  });

  it("keeps a conflicted or abandoned mixing row out of a group", () => {
    const row = (txid: string, kind: TxStatusInfo["kind"]): any => ({ txid, recordIndex: 0, txType: "coinJoinMixing", category: "coinJoin", amount: -1000, status: status({ kind }), timestamp: 1, blockHeight: 1, fee: 0, address: null, label: null, countsTowardBalance: true, involvesWatchOnly: false });
    const grouped = groupConsecutiveMixing([row("a", "confirmed"), row("b", "confirmed"), row("c", "conflicted"), row("d", "confirmed"), row("e", "abandoned"), row("f", "notAccepted")]);
    expect(grouped).toHaveLength(5);
    expect("kind" in grouped[0] && grouped[0].rows.map((r) => r.txid)).toEqual(["a", "b"]);
    expect(grouped[1]).toMatchObject({ txid: "c" });
    expect(grouped[2]).toMatchObject({ txid: "d" });
    expect(grouped[3]).toMatchObject({ txid: "e" });
    expect(grouped[4]).toMatchObject({ txid: "f" });
  });

  it("a collapsed group shows a member's Pending or InstantSend chip", () => {
    const row = (over: Partial<TxStatusInfo>): any => ({ txid: "a", recordIndex: 0, txType: "coinJoinMixing", status: status(over) });
    expect(groupChip([row({ kind: "confirmed" }), row({ kind: "confirmed" })])).toBeNull();
    expect(groupChip([row({ kind: "confirmed" }), row({ kind: "unconfirmed", instantLocked: true })])).toBe(txChip(status({ kind: "unconfirmed", instantLocked: true })));
    expect(groupChip([row({ kind: "unconfirmed", instantLocked: true }), row({ kind: "unconfirmed" })])).toBe(txChip(status({ kind: "unconfirmed" })));
  });
});

describe("days and addresses", () => {
  const now = new Date(2026, 9, 6, 12, 0);
  it("titles today and yesterday", () => {
    expect(dayTitle(new Date(2026, 9, 6, 1, 40), now, "en-US")).toBe("Today");
    expect(dayTitle(new Date(2026, 9, 5, 23, 59), now, "en-US")).toBe("Yesterday");
    expect(dayTitle(new Date(2026, 9, 4, 8, 0), now, "en-US")).toBe("October 4");
    expect(dayTitle(new Date(2025, 11, 30, 8, 0), now, "en-US")).toBe("December 30, 2025");
  });

  it("groups newest day first with undated items last", () => {
    const items = [new Date(2026, 9, 5, 9), null, new Date(2026, 9, 6, 1), new Date(2026, 9, 5, 8)];
    const groups = groupByDay(items, (d) => d);
    expect(groups.map((g) => g.items.length)).toEqual([1, 2, 1]);
    expect(groups[2].day).toBeNull();
  });

  it("shortens long addresses in the middle", () => {
    expect(shortAddress("yNBLvUCmZq3K8v4eusVmKavEj2XrPoQe1x")).toBe("yNBLvUCmZq3K…vEj2XrPoQe1x");
    expect(shortAddress("short")).toBe("short");
  });
});

describe("table mode", () => {
  it("uses dash-qt's type strings and party column", () => {
    expect(tableTypeTitle("recvWithAddress")).toBe("Received with");
    expect(tableTypeTitle("sendToOther")).toBe("Sent to");
    expect(tableTypeTitle("coinJoinMixing")).toBe("CoinJoin Mixing");
    expect(rowParty({ txType: "recvWithAddress", label: "Rent", address: "yAddr" })).toBe("Rent");
    expect(rowParty({ txType: "recvWithAddress", label: null, address: "yAddr" })).toBe("yAddr");
    expect(rowParty({ txType: "recvWithAddress", label: "", address: null })).toBe("(n/a)");
  });
});

describe("date filter", () => {
  // Tuesday 6 October 2026, noon (FIXTURE_NOW).
  const now = new Date(2026, 9, 6, 12, 0, 0);
  const s = (d: Date) => Math.floor(d.getTime() / 1000);

  it("bounds each choice in local time, weeks from Monday", () => {
    expect(dateRange("all", now)).toEqual({});
    expect(dateRange("today", now)).toEqual({ dateFrom: s(new Date(2026, 9, 6)) });
    expect(dateRange("thisWeek", now)).toEqual({ dateFrom: s(new Date(2026, 9, 5)) });
    expect(dateRange("thisMonth", now)).toEqual({ dateFrom: s(new Date(2026, 9, 1)) });
    expect(dateRange("lastMonth", now)).toEqual({ dateFrom: s(new Date(2026, 8, 1)), dateTo: s(new Date(2026, 9, 1)) });
    expect(dateRange("thisYear", now)).toEqual({ dateFrom: s(new Date(2026, 0, 1)) });
  });

  it("starts a Sunday's week on the Monday before", () => {
    expect(dateRange("thisWeek", new Date(2026, 9, 11, 9))).toEqual({ dateFrom: s(new Date(2026, 9, 5)) });
  });

  it("takes last December in January", () => {
    expect(dateRange("lastMonth", new Date(2027, 0, 15))).toEqual({ dateFrom: s(new Date(2026, 11, 1)), dateTo: s(new Date(2027, 0, 1)) });
  });
});

describe("bounded undated history rows", () => {
  const sec = (y: number, m: number, d: number, h = 12, min = 0) => Math.floor(new Date(y, m, d, h, min).getTime() / 1000);
  const now = new Date(2026, 11, 10, 12, 0); // Dec 10, 2026
  const row = (id: string, timestamp: number | null, bounds?: { notBefore?: number; notAfter?: number }): any => ({
    txid: id,
    recordIndex: 0,
    txType: "sendToAddress",
    category: "sent",
    amount: -1000,
    status: { kind: "confirmed", confirmations: 1, instantLocked: false, chainLocked: false, maturesIn: null },
    timestamp,
    blockHeight: null,
    fee: null,
    address: null,
    label: null,
    countsTowardBalance: false,
    involvesWatchOnly: false,
    ...bounds,
  });

  it("puts a row whose day is not known under Date unknown, at the end: no heading dates it", () => {
    const nov24 = sec(2026, 10, 24, 16, 0);
    const nov1 = sec(2026, 10, 1, 11, 1);
    const rows = [
      row("sent", null, { notBefore: nov24 }),
      row("shield2", nov24),
      row("shield1", nov1),
    ];
    const buckets = groupHistoryRows(rows, now);
    expect(buckets.map((b) => [b.kind, historyBucketTitle(b, now, "en-US"), b.items.map((r) => r.txid)])).toEqual([
      ["day", "November 24", ["shield2"]],
      ["day", "November 1", ["shield1"]],
      ["undated", "Date unknown", ["sent"]],
    ]);
  });

  it("keeps a row in a day's card only when its day is known; the rest are under Date unknown, in-flight first, then newest bound first", () => {
    const dec10 = sec(2026, 11, 10, 9, 0);
    const nov24 = sec(2026, 10, 24, 16, 0);
    const nov1a = sec(2026, 10, 1, 11, 1);
    const nov1b = sec(2026, 10, 1, 11, 5);
    const rows = [
      row("afterToday", null, { notBefore: dec10 }),
      row("todayTx", dec10),
      row("nov24Tx", nov24),
      row("midRange", null, { notBefore: nov1b, notAfter: nov24 }),
      row("nov1Tx", nov1b),
      row("sameDay", null, { notBefore: nov1a, notAfter: nov1b }),
      row("beforeNov1", null, { notAfter: nov1a }),
      row("unbounded", null),
    ];
    const buckets = groupHistoryRows(rows, now);
    expect(buckets.map((b) => [b.kind, historyBucketTitle(b, now, "en-US"), b.items.map((r) => r.txid)])).toEqual([
      ["day", "Today", ["afterToday", "todayTx"]],
      ["day", "November 24", ["nov24Tx"]],
      ["day", "November 1", ["nov1Tx", "sameDay"]],
      ["undated", "Date unknown", ["unbounded", "midRange", "beforeNov1"]],
    ]);
  });

  it("a window across two days dates no card: it is under Date unknown, its window in its details", () => {
    const bounds = { notBefore: sec(2026, 11, 28), notAfter: sec(2027, 0, 3) };
    const b = groupHistoryRows([row("x", null, bounds)], new Date(2027, 0, 10))[0];
    expect(historyBucketTitle(b, new Date(2027, 0, 10), "en-US")).toBe("Date unknown");
    expect(detailBoundDate(bounds, "en-US")).toContain("2027");
  });

  it("formats honest detail captions for bounded undated rows", () => {
    const nov1a = sec(2026, 10, 1, 11, 1);
    const nov1b = sec(2026, 10, 1, 11, 5);
    const nov24 = sec(2026, 10, 24, 16, 0);
    expect(detailBoundDate({ notBefore: nov24 }, "en-US")).toBe(`After ${detailDate(new Date(nov24 * 1000), "en-US")}`);
    expect(detailBoundDate({ notAfter: nov1a }, "en-US")).toBe(`Before ${detailDate(new Date(nov1a * 1000), "en-US")}`);
    expect(detailBoundDate({ notBefore: nov1a, notAfter: nov24 }, "en-US")).toBe(`${detailDate(new Date(nov1a * 1000), "en-US")} – ${detailDate(new Date(nov24 * 1000), "en-US")}`);
    expect(detailBoundDate({ notBefore: nov1a, notAfter: nov1b }, "en-US")).toContain("Nov 1, 2026");
    expect(detailBoundDate({}, "en-US")).toBeNull();
  });

  it("firstShownRows keeps bounded rows in chronological order alongside dated rows", () => {
    const nov24 = sec(2026, 10, 24, 16, 0);
    const nov1 = sec(2026, 10, 1, 11, 1);
    const rows = [row("sent", null, { notBefore: nov24 }), row("s2", nov24), row("s1", nov1)];
    expect(firstShownRows(rows, 2, now).map((r) => r.txid)).toEqual(["sent", "s2"]);
  });
});

describe("a notification row's one value", () => {
  const now = new Date(2026, 9, 6, 15, 0);
  it("is the time today, or under a day's heading whatever the day", () => {
    const today = new Date(2026, 9, 6, 9, 5);
    expect(rowWhen(today, now, "en-US")).toBe(timeOfDay(today, "en-US"));
    const old = new Date(2024, 2, 20, 9, 5);
    expect(rowWhen(old, now, "en-US", true)).toBe(timeOfDay(old, "en-US"));
  });

  it("is the day alone on another day, with the year only when it isn't this one", () => {
    expect(rowWhen(new Date(2026, 9, 5, 23, 59), now, "en-US")).toBe("Oct 5");
    expect(rowWhen(new Date(2026, 2, 20, 8, 0), now, "en-US")).toBe("Mar 20");
    expect(rowWhen(new Date(2025, 2, 20, 8, 0), now, "en-US")).toBe("Mar 20, 2025");
  });
});

describe("purposeTitle of the engine's own moves", () => {
  it("names each in a few words", () => {
    expect(purposeTitle({ kind: "shield" })).toBe("Shield");
    expect(purposeTitle({ kind: "platformTopUp" })).toBe("Top Up");
    expect(purposeTitle({ kind: "identityRegistration" })).toBe("Identity created");
    expect(purposeTitle({ kind: "identityTopUp", identityIndex: 0 })).toBe("Top Up");
    expect(purposeTitle({ kind: "identityTopUp", identityIndex: null })).toBe("Top Up");
    expect(purposeTitle({ kind: "invitation" })).toBe("Invitation");
    expect(purposeTitle({ kind: "fromPlatform" })).toBe("Withdraw");
    expect(purposeTitle({ kind: "fromShielded" })).toBe("Unshield");
  });

  it("names every move Shield, Unshield, Top Up or Withdraw, never Internal transfer; an unlock with no record is Received", () => {
    const types: TxTypeName[] = ["other", "generated", "sendToAddress", "sendToOther", "recvWithAddress", "recvFromOther", "sendToSelf", "recvWithCoinJoin", "coinJoinMixing", "coinJoinCollateralPayment", "coinJoinMakeCollaterals", "coinJoinCreateDenominations", "coinJoinSend", "platformTransfer", "dustReceive", "dataTransaction", "masternodeRegistration", "masternodeUpdate", "assetLock"];
    const categories: TxCategoryName[] = ["sent", "received", "reward", "masternode", "internalTransfer", "coinJoin", "platform", "other"];
    const purposes: (TxPurpose | undefined)[] = [undefined, { kind: "shield" }, { kind: "platformTopUp" }, { kind: "identityTopUp", identityIndex: 1 }, { kind: "fromPlatform" }, { kind: "fromShielded" }];
    for (const txType of types)
      for (const category of categories)
        for (const amount of [-5, 5])
          for (const purpose of purposes) {
            const row = { txType, category, amount, label: null, purpose };
            expect(txTitle(row)).not.toMatch(/internal transfer/i);
            expect(detailWhat(row)).not.toMatch(/internal transfer/i);
          }
    const unlock = { txType: "platformTransfer", category: "platform", amount: 99_999_981, label: null } as const;
    expect(txTitle(unlock)).toBe("Received");
    expect(detailWhat({ ...unlock, purpose: { kind: "fromPlatform" } })).toBe("Withdraw");
    expect(detailWhat({ ...unlock, purpose: { kind: "fromShielded" } })).toBe("Unshield");
    expect(txIcon("platformTransfer", status(), 99_999_981)).toBe("internalTransfer");
    expect(txTitle({ txType: "assetLock", category: "platform", amount: -5, label: null })).toBe("Top Up");
    expect(txTitle({ txType: "sendToSelf", category: "internalTransfer", amount: -5, label: null })).toBe("Sent to yourself");
  });
});

describe("one icon and sign per move, the same in the list and the details sheet (A-25)", () => {
  type Case = [title: string, row: Pick<TxRow, "txid" | "txType" | "category" | "amount" | "label" | "purpose" | "ownMove"> & { platformFund?: unknown }, icon: TxIcon, signed: boolean];
  const core = (txType: TxTypeName, amount: number, purpose?: TxPurpose, ownMove?: boolean) => ({ txid: "ab".repeat(32), txType, category: "platform" as const, amount, label: null, purpose, ownMove });
  const cases: Case[] = [
    ["Shield", core("assetLock", -500, { kind: "shield" }, true), "internalTransfer", false],
    ["Unshield", core("platformTransfer", 500, { kind: "fromShielded" }, true), "internalTransfer", false],
    ["Withdraw", core("platformTransfer", 500, { kind: "fromPlatform" }, true), "internalTransfer", false],
    ["Top Up", core("assetLock", -500, { kind: "platformTopUp" }, true), "internalTransfer", false],
    ["Top Up", core("assetLock", -500, { kind: "identityTopUp", identityIndex: 0 }, true), "internalTransfer", false],
    // Add to Platform: a lock with no purpose that pays one of the wallet's Platform fund records.
    ["Top Up", { ...core("assetLock", -500), platformFund: {} }, "internalTransfer", false],
    // A top-up bound to no identity of the wallet may fund someone else's, as the engine says
    // (`ownMove: false`); a lock nothing names may be anything: both keep their sign, as on main.
    ["Top Up", core("assetLock", -500, { kind: "identityTopUp", identityIndex: null }, false), "sent", true],
    ["Top Up", core("assetLock", -500), "sent", true],
    // A lock that pays for something is a payment: it keeps its sign and the Send icon.
    ["Username @alice", core("assetLock", -500, { kind: "usernameRegistration", username: "alice" }), "sent", true],
    ["Invitation", core("assetLock", -500, { kind: "invitation" }), "sent", true],
    ["Received", core("platformTransfer", 500), "received", true],
    ["Sent to yourself", { ...core("sendToSelf", -226), category: "internalTransfer" }, "internalTransfer", true],
    ["a Platform row's move", { ...core("platformTransfer", 500), txid: "platform:fromShielded:a1" }, "internalTransfer", false],
  ];
  it.each(cases)("%s", (title, row, icon, signed) => {
    const type = figureType(row);
    if (!row.txid.includes(":")) expect(txTitle(row)).toBe(title);
    expect(txIcon(type, status(), row.amount, row.purpose)).toBe(icon);
    expect(shownAmount(row.amount, type).signed).toBe(signed);
  });
  it("shows an own lock as what arrived: its Shielded add or Platform credit where known, else what it locked; the fee is apart", () => {
    const fee = 226;
    const left = 500_000_226;
    expect(lockArrived({ amount: -left, fee })).toBe(500_000_000);
    expect(lockArrived({ amount: -left, fee }) + fee).toBe(left);
    expect(lockArrived({ amount: -left, fee, arrived: 499_990_000 })).toBe(499_990_000);
    expect(lockArrived({ amount: -left, fee: null })).toBe(left);
  });
  it("draws a Received unlock with a plus", () => {
    expect(shownAmount(99_999_981, figureType(core("platformTransfer", 99_999_981)))).toEqual({ duffs: 99_999_981, signed: true });
  });
});

describe("a phone's chip (A-55)", () => {
  it("drops InstantSend, which is final, and keeps every other word", () => {
    expect(phoneChip(txChip(status({ kind: "unconfirmed", confirmations: 0, instantLocked: true })))).toBeNull();
    expect(phoneChip(txChip(status({ kind: "unconfirmed", confirmations: 0 })))).toBe("Pending");
    expect(phoneChip(txChip(status({ kind: "conflicted" })))).toBe("Conflicted");
  });
});
