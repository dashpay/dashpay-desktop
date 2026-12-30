import { defaultTaxClass, taxClassOf } from "./taxCategory";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

vi.mock("../onboarding/model", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../onboarding/model")>();
  return { ...actual, useModel: <M,>(model: M) => model };
});
import type { Backend } from "../api/backend";
import type { GiftCardPayment, NetworkInfo, TxPurpose, TxRow, PlatformActivity, ShieldedActivity, ShieldedStatus } from "../api/generated/types";
import { BackendContext, keys } from "../api/queries";
import { namesAnyPayout, namesFrom } from "./payoutNames";
import { SourceDetailSheet } from "../screens/SourceDetailSheet";
import { TxGroups, TxTable, type RowContext } from "../components/history";
import { display } from "../format/display";
import { DEFAULT_PREFS } from "../app/ui";
import { activityList, activityRowTitle, arrivalGap, decorateActivityRow, detailArrived, detailRow, filterExtra, findSourceRecord, heldActivities, isMayLandRow, isReplacedRow, isSettledUnknownRow, mergeActivity, pendingFundTxids, pendingShieldDispatches, platformFundId, platformRow, rowFigure, rowSource, settledUnknownText, shieldArrived, shieldedRow, SourceRowText, sourceRowTitle, payoutNames, withPayoutNames, withShieldedLegs, type ActivityRow } from "./sourceRows";
import { creditsToDuffs } from "../api/pending";
import { shieldLockSet } from "./shieldLocks";
import { ownShieldedRows } from "./activityTypes";
import { moveLegRows, withoutMovePayouts, withShieldedMoves } from "./shieldedMoves";
import { moveView } from "../shielded/testNotes";
import { t } from "../i18n";
import { detailWhat, figureType, lockArrived, shownAmount, txIcon, TxTitle, txTitle } from "../format/tx";

const act = (id: string, over: Partial<PlatformActivity> = {}): PlatformActivity => ({
  id,
  kind: "incoming",
  state: "done",
  credits: "30000000000",
  address: "tdash1abc",
  to: null,
  expectedDuffs: null,
  feeCredits: null,
  at: 1000,
  mayLand: false,
  estimated: false,
  ...over,
});

const shield = (id: string, over: Partial<ShieldedActivity> = {}): ShieldedActivity => ({
  id,
  kind: "received",
  direction: "in",
  credits: "50000000000",
  feeCredits: null,
  counterparty: null,
  memo: "Lunch",
  blockHeight: 12,
  status: "confirmed",
  createdAt: 1000,
  ...over,
});

const core = (txid: string, timestamp: number, amount = 5): TxRow => ({
  txid,
  recordIndex: 0,
  txType: "recvWithAddress",
  category: "received",
  status: { kind: "confirmed", confirmations: 6, instantLocked: false, chainLocked: true, maturesIn: null },
  timestamp,
  blockHeight: 1,
  amount,
  fee: null,
  address: null,
  label: null,
  countsTowardBalance: true,
  involvesWatchOnly: false,
});

const ids = (rows: TxRow[]) => rows.map((r) => r.txid);

describe("pending transfer labels", () => {
  it.each([
    ["broadcast", "Sent"],
    ["queued", "Sending…"],
    ["preparing", "Sending…"],
  ] as const)("labels a %s move %s and keeps its pending marker", (pendingDispatch, label) => {
    const platform = { ...act("p", { kind: "moveToCore", state: "pending" }), pendingDispatch };
    const shielded = { ...shield("s", { kind: "withdrawal", status: "pending", direction: "selfTransfer" }), pendingDispatch };
    for (const row of [platformRow(platform), shieldedRow(shielded)]) {
      expect(activityRowTitle(row)).toBe(label);
      expect(row.status.kind).toBe("unconfirmed");
    }
  });

  it("uses the failed row after a pending withdrawal is released", () => {
    const failed = { ...shield("s", { kind: "withdrawal", status: "failed", direction: "selfTransfer", refusal: "released" }), pendingDispatch: "broadcast" as const };
    const row = shieldedRow(failed);
    expect(activityRowTitle(row)).toBe(TxTitle.unshield);
    expect(row.status.kind).toBe("notAccepted");
  });

  it("tags a Shielded or Platform row with its pool only when its title doesn't already name it, and never an own move", () => {
    const none = new Map();
    expect(decorateActivityRow(shieldedRow(shield("r")), none)).toMatchObject({ title: "Received in Shielded" });
    expect(decorateActivityRow(shieldedRow(shield("r")), none)).not.toHaveProperty("tag");
    expect(decorateActivityRow(platformRow(act("i")), none)).not.toHaveProperty("tag");
    expect(decorateActivityRow(platformRow(act("m", { kind: "moveToCore" })), none)).toMatchObject({ title: "Withdraw" });
    expect(decorateActivityRow(platformRow(act("m", { kind: "moveToCore" })), none)).not.toHaveProperty("tag");
  });

  it("names a payment that bought a gift card by its merchant, under the label the user gave it", () => {
    const paid = core("abc123", -100);
    const card = { txid: "abc123", seller: "bitrefill" as const, orderId: "o1", merchantName: "Albertsons", minor: 2500, currency: "USD", cards: 1, logo: "data:image/png;base64,AA==" };
    const decorate = (row: TxRow, of: GiftCardPayment = card) => decorateActivityRow(row, new Map(), undefined, undefined, new Map([[of.txid, of]]));
    expect(decorate(paid)).toMatchObject({ title: "Albertsons", tag: "Gift card" });
    expect(decorate(paid).leading).toBeDefined();
    expect(decorate({ ...paid, label: "Groceries" })).not.toHaveProperty("title");
    // The checkout's own label is the seller it paid, not a name the user gave.
    for (const [seller, name] of [["piggy", "PiggyCards"], ["ctx", "CTX"], ["bitrefill", "Bitrefill"], ["cardsrelay", "CardsRelay"]] as const)
      expect(decorate({ ...paid, label: name }, { ...card, seller })).toMatchObject({ title: "Albertsons" });
    expect(decorate(paid, { ...card, logo: null })).not.toHaveProperty("leading");
    // A failed payment keeps its problem icon.
    expect(decorate({ ...paid, status: { ...paid.status, kind: "notAccepted" } })).not.toHaveProperty("leading");
    expect(decorate(core("other", -100))).not.toHaveProperty("title");
  });

  it("decorates Core assetLock rows from pendingShields and ignores stale locks when the status read erred", () => {
    const lockTxid = "ab".repeat(32);
    const queuedTxid = "cd".repeat(32);
    const assetLock = (txid: string, statusKind: TxRow["status"]["kind"] = "unconfirmed"): TxRow => ({
      ...core(txid, 100),
      txType: "assetLock",
      status: { kind: statusKind, confirmations: 0, instantLocked: false, chainLocked: false, maturesIn: null },
    });
    const status = {
      pendingShields: [
        { txid: lockTxid, duffs: 1_000_000, proved: true, pendingDispatch: "broadcast" as const, consumptionUnknown: false },
        { txid: queuedTxid, duffs: 2_000_000, proved: false, pendingDispatch: "queued" as const, consumptionUnknown: false },
      ],
    } as unknown as ShieldedStatus;

    const okMap = pendingShieldDispatches(status, false);
    expect(decorateActivityRow(assetLock(lockTxid), okMap)).toEqual({ title: "Shield", note: "Pending" });
    // A lock on its way to someone else's Shielded address is that payment, never the wallet's own Shield.
    const payment = { ...status, pendingShields: [{ ...status.pendingShields[0], recipient: "tdash1zpayee" }] } as ShieldedStatus;
    const [paying] = withShieldedLegs([assetLock(lockTxid)], undefined, payment.pendingShields);
    expect(paying.purpose).toEqual({ kind: "shieldPayment", activityId: null });
    expect(txTitle(paying)).toBe("Sent to Shielded");
    expect(decorateActivityRow(paying, pendingShieldDispatches(payment, false))).toEqual({ title: "Sent to Shielded", note: "Pending" });
    expect(withShieldedLegs([assetLock(lockTxid)], undefined, status.pendingShields)[0].purpose).toEqual({ kind: "shield" });
    expect(decorateActivityRow(assetLock(queuedTxid), okMap)).toEqual({ title: "Shield", note: "Pending" });
    expect(decorateActivityRow(assetLock("fundlock"), okMap, undefined, pendingFundTxids([{ txid: "fundlock", duffs: 1, proved: false, consumptionUnknown: false, state: "confirming" }], false))).toEqual({ title: "Top Up", note: "Pending" });
    expect(decorateActivityRow(assetLock("fundlock"), okMap, undefined, pendingFundTxids([{ txid: "fundlock", duffs: 1, proved: false, consumptionUnknown: false, state: "confirming" }], true))).toEqual({});
    // A problem status never reads as Sent.
    expect(decorateActivityRow(assetLock(lockTxid, "notAccepted"), okMap)).toEqual({});
    // An errored status read drops stale cached pendingShields so it cannot keep showing Sent.
    const errMap = pendingShieldDispatches(status, true);
    expect(errMap.size).toBe(0);
    expect(decorateActivityRow(assetLock(lockTxid), errMap)).toEqual({});
    // A settled shield asset lock and a Core Unshield payout carry no pool chip: their names say it.
    expect(decorateActivityRow({ ...assetLock(lockTxid, "confirmed"), purpose: { kind: "shield" } }, errMap)).toEqual({});
    expect(decorateActivityRow({ ...assetLock("unshield1", "confirmed"), txType: "platformTransfer", amount: 99_999_810, purpose: { kind: "fromShielded" } }, errMap)).toEqual({});
    // A Core receive matching a completed Buy swap carries the Swap title, asset icon, and Swap tag.
    const buyOrder = {
      id: "ord-swap",
      direction: "buy" as const,
      provider: "near" as const,
      assetId: "USDC.ARB",
      symbol: "USDC",
      chain: "ARB",
      fromAmount: "25",
      expectedToAmount: "0.8145",
      actualToAmount: "0.8145",
      toAddress: "Xaddr",
      refundAddress: "0xrefund",
      depositAddress: "0xdep",
      depositMemo: null,
      dashTxid: "abc123",
      outboundTxHash: null,
      explorerUrl: null,
      refundReason: null,
      status: "completed" as const,
      createdAt: 1000,
      expiresAt: 2800,
      updatedAt: 1010,
    };
    const receiveRow = { ...assetLock("ABC123", "confirmed"), txType: "recvWithAddress" as const, category: "received" as const, amount: 81_450_000 };
    const swapMap = new Map([["abc123", buyOrder]]);
    const decorated = decorateActivityRow(receiveRow, errMap, swapMap);
    expect(decorated.title).toBe("Swapped 25 USDC → DASH");
    expect(decorated.tag).toBe("Swap");
    expect(decorated.leading).toBeDefined();
    // Respects a custom user label while keeping the Swap icon and tag.
    const labeled = decorateActivityRow({ ...receiveRow, label: "My swap" }, errMap, swapMap);
    expect(labeled.title).toBeUndefined();
    expect(labeled.tag).toBe("Swap");
  });

  it("titles SourceDetailSheet as Sent or Sending… while pending, and past-tense once done", () => {
    const network: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
    const renderDetail = (record: PlatformActivity) => {
      const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
      client.setQueryData(keys.platformActivity("w1"), [record]);
      return renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client },
          createElement(BackendContext.Provider, { value: { locale: "en-US" } as Backend }, createElement(SourceDetailSheet, { walletId: "w1", txid: `platform:moveToCore:${record.id}`, network })),
        ),
      );
    };

    const broadcastHtml = renderDetail({ ...act("m1", { kind: "moveToCore", state: "pending" }), pendingDispatch: "broadcast" });
    expect(broadcastHtml).toContain('data-testid="source-detail-title">Sent</h3>');
    expect(broadcastHtml).toContain('data-testid="source-detail-status">Pending</span>');

    const queuedHtml = renderDetail({ ...act("m2", { kind: "moveToCore", state: "pending" }), pendingDispatch: "queued" });
    expect(queuedHtml).toContain('data-testid="source-detail-title">Sending…</h3>');

    const doneHtml = renderDetail(act("m3", { kind: "moveToCore", state: "done" }));
    expect(doneHtml).toContain(`data-testid="source-detail-title">${SourceRowText.moveToCore}</h3>`);
    // One icon per move (A-25): the sheet draws its row's, the transfer disc for a Withdraw, never an arrow by sign.
    const rowIcon = (record: PlatformActivity) => { const row = platformRow(record); return txIcon(figureType(row), row.status, row.amount, row.purpose); };
    expect(rowIcon(act("m3", { kind: "moveToCore", state: "done" }))).toBe("internalTransfer");
    expect(doneHtml).toContain('data-testid="source-detail-summary" data-icon="internalTransfer"');
    const incoming = act("i1", { kind: "incoming", state: "done" });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    client.setQueryData(keys.platformActivity("w1"), [incoming]);
    const incomingHtml = renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: { locale: "en-US" } as Backend }, createElement(SourceDetailSheet, { walletId: "w1", txid: "platform:incoming:i1", network }))));
    expect(incomingHtml).toContain(`data-testid="source-detail-summary" data-icon="${rowIcon(incoming)}"`);
  });

  it("shows the do-not-resend note in SourceDetailSheet for generic pending Shielded spends only", () => {
    const network: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
    const renderShielded = (record: ShieldedActivity) => {
      const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
      client.setQueryData(keys.shieldedHistory("w1"), [record]);
      return renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client },
          createElement(BackendContext.Provider, { value: { locale: "en-US" } as Backend }, createElement(SourceDetailSheet, { walletId: "w1", txid: shieldedRow(record).txid, network })),
        ),
      );
    };

    const pendingSent = renderShielded({ ...shield("s1", { kind: "sent", direction: "out", status: "pending" }), pendingDispatch: "queued" });
    expect(pendingSent).toContain('data-testid="source-detail-pending-note">Don&#x27;t send it again: Activity shows it until it&#x27;s confirmed.</p>');

    const pendingWithdrawal = renderShielded({ ...shield("s2", { kind: "withdrawal", direction: "out", status: "pending" }), pendingDispatch: "queued" });
    expect(pendingWithdrawal).toContain('data-testid="source-detail-pending-note"');

    const heldRefusal = renderShielded(shield("s3", { kind: "sent", direction: "out", status: "pending", refusal: "held" }));
    expect(heldRefusal).not.toContain('data-testid="source-detail-pending-note"');
    expect(heldRefusal).toContain('data-testid="source-detail-refusal"');

    const confirmed = renderShielded(shield("s4", { kind: "sent", direction: "out", status: "confirmed" }));
    expect(confirmed).not.toContain('data-testid="source-detail-pending-note"');

    const pendingAdd = renderShielded({ ...shield("s5", { kind: "shieldFromCore", direction: "selfTransfer", status: "pending" }), pendingDispatch: "queued" });
    expect(pendingAdd).not.toContain('data-testid="source-detail-pending-note"');
  });

  it("names the username a payment to a Shielded address was sent to, never the address, in the row, the sheet and its pending Core row", () => {
    const network: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
    const address = "tdash1z" + "q".repeat(76);
    const username = "a".repeat(60) + "-23";
    const contact = { identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF", username, displayName: null, avatarUrl: null };
    const paid = shield("p1", { kind: "sent", direction: "out", counterparty: address, memo: null, paidFromCore: true, contact });
    const row = shieldedRow(paid);
    expect(row.address).toBeNull();
    expect(row.counterparty).toEqual(contact);
    expect(txTitle(row, true)).toBe(`@${username}`);
    const render = (record: ShieldedActivity) => {
      const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
      client.setQueryData(keys.shieldedHistory("w1"), [record]);
      return renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client },
          createElement(BackendContext.Provider, { value: { locale: "en-US" } as Backend }, createElement(SourceDetailSheet, { walletId: "w1", txid: shieldedRow(record).txid, network })),
        ),
      );
    };
    // From the Dash wallet or from Shielded.
    for (const named of [paid, { ...paid, paidFromCore: undefined }]) {
      expect(shieldedRow(named)).toMatchObject({ address: null, counterparty: contact });
      const sheet = render(named);
      expect(sheet).toContain(`@${username}`);
      expect(sheet).not.toContain(address.slice(0, 12));
    }
    // A payment to an address alone, or one kept before the username was, shows the address as before.
    const plain = { ...paid, contact: undefined };
    expect(shieldedRow(plain).address).toBe(address);
    expect(render(plain)).toContain(address.slice(0, 12));
    const lock: TxRow = { ...core("ab".repeat(32), 100), txType: "assetLock" };
    const [pending] = withShieldedLegs([lock], undefined, [{ txid: lock.txid, recipient: address, recipientUser: contact }]);
    expect(pending.counterparty).toEqual(contact);
    expect(withShieldedLegs([lock], undefined, [{ txid: lock.txid, recipient: address }])[0].counterparty ?? null).toBeNull();
  });

  it("draws no facts card for a Shielded receipt with no memo, sender, fee or block (#1723)", () => {
    const network: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
    const render = (record: ShieldedActivity) => {
      const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
      client.setQueryData(keys.shieldedHistory("w1"), [record]);
      return renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client },
          createElement(BackendContext.Provider, { value: { locale: "en-US" } as Backend }, createElement(SourceDetailSheet, { walletId: "w1", txid: shieldedRow(record).txid, network })),
        ),
      );
    };
    const bare = render(shield("r1", { memo: null, blockHeight: null }));
    expect(bare).toContain('data-testid="source-detail-title"');
    expect(bare).not.toContain('data-testid="source-detail-facts"');
    const withBlock = render(shield("r2", { memo: null, blockHeight: 12 }));
    expect(withBlock).toContain('data-testid="source-detail-facts"');
    expect(withBlock).toContain('data-testid="source-detail-block"');
  });
});

describe("platform activity rows", () => {
  it("marks a receipt of less than one duff, whose amount in duffs is 0 only because duffs cannot hold it", () => {
    expect(platformRow(act("d-1", { credits: "420" }))).toMatchObject({ amount: 0, belowDuff: true });
    expect(platformRow(act("d-2", { credits: "1000" }))).not.toHaveProperty("belowDuff");
    expect(platformRow(act("d-3", { credits: "0" }))).not.toHaveProperty("belowDuff");
    expect(platformRow(act("d-4", { credits: "420", state: "replaced" }))).not.toHaveProperty("belowDuff");
    // A move that names what arrives (0) from credits worth duffs reads its 0, not a sub-duff amount.
    expect(platformRow(act("d-7", { kind: "moveToCore", credits: "5000000", expectedDuffs: 0 }))).not.toHaveProperty("belowDuff");
    expect(shieldedRow({ ...shield("d-5"), credits: "999" })).toMatchObject({ amount: 0, belowDuff: true });
    expect(shieldedRow({ ...shield("d-6"), credits: "1000" })).not.toHaveProperty("belowDuff");
  });

  it("gives the list and the table one figure: a row worth less than a duff reads '< ' one duff, valued at one duff", () => {
    const fmt = (duffs: number, signed: boolean) => `${signed && duffs > 0 ? "+" : ""}${(duffs / 1e8).toFixed(8)}`;
    expect(rowFigure(platformRow(act("d-1", { credits: "420" })), fmt)).toEqual({ text: "\u2066< 0.00000001\u2069", duffs: 1, below: true });
    expect(rowFigure(platformRow(act("d-2", { credits: "90000000" })), fmt)).toEqual({ text: "+0.00090000", duffs: 90_000, below: false });
  });

  it("on a phone, a row worth less than a duff never reads as exactly one duff, in any unit or precision", () => {
    const network: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
    const row = platformRow(act("d-1", { credits: "420" }));
    const phoneList = (unit: "dash" | "milliDash" | "microDash" | "duffs", decimalDigits: number) => {
      const shown = display({ unit, decimalDigits }, network, true);
      return rowFigure(row, shown.brief).text;
    };
    expect(phoneList("dash", 2)).toBe("\u2066<0.0001\u2069");
    expect(phoneList("microDash", 2)).toBe("\u2066< 0.01\u2069");
    expect(phoneList("duffs", 2)).toBe("\u2066< 1\u2069");
    expect(phoneList("dash", 8)).toBe("\u2066< 0.00000001\u2069");
    expect(phoneList("milliDash", 5)).toBe("\u2066< 0.00001\u2069");
  });

  it("prints one figure for a row worth less than a duff in the list, the table and its sheet", () => {
    const network: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
    const record = act("sub-1", { credits: "420" });
    const row = platformRow(record);
    const shown = display(DEFAULT_PREFS, network);
    const ctx: RowContext = { display: shown, locale: "en-US", now: new Date("2026-01-02T00:00:00Z"), discreet: false, fiat: { text: () => null, stale: false, shown: false, view: undefined, staleTitle: undefined } };
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    client.setQueryData(keys.platformActivity("w1"), [record]);
    const render = (el: ReturnType<typeof createElement>) =>
      renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: { locale: "en-US" } as Backend }, el))).replace(/<[^>]+>/g, " ").replace(/&lt;/g, "<");
    const list = render(createElement(TxGroups, { rows: [row], ctx, onOpen: () => {}, testIdPrefix: "t" }));
    const table = render(createElement(TxTable, { rows: [row], ctx, onOpen: () => {}, sort: "newestFirst", onSort: () => {} }));
    const sheet = render(createElement(SourceDetailSheet, { walletId: "w1", txid: row.txid, network }));
    expect(list).toContain(rowFigure(row, shown.brief).text);
    expect(table).toContain(rowFigure(row, shown.brief).text);
    expect(sheet).toContain(rowFigure(row, shown.exact).text);
    expect(rowFigure(row, shown.exact).text).toMatch(/^\u2066< /);
    const phoneShown = display(DEFAULT_PREFS, network, true);
    const phoneList = render(createElement(TxGroups, { rows: [row], ctx: { ...ctx, display: phoneShown }, onOpen: () => {}, testIdPrefix: "t" }));
    expect(rowFigure(row, phoneShown.brief).text).toBe(phoneShown.brief(1, false));
    expect(phoneShown.brief(1, false)).toContain("<");
    expect(phoneList).toContain(rowFigure(row, phoneShown.brief).text);
  });

  it("shows a move into Shielded as an internal move, unsigned, and held while it may still go through", () => {
    const done = platformRow(act("ps-1", { kind: "toShielded", credits: "10002000000", to: "tdash1shielded" }));
    expect([rowSource(done), sourceRowTitle(done), done.category, done.txType, done.amount, done.address]).toEqual(["platform", "Shield", "platform", "platformTransfer", 10_002_000, "tdash1shielded"]);
    const held = platformRow(act("ps-2", { kind: "toShielded", state: "failed", mayLand: true }));
    expect(isMayLandRow(held)).toBe(true);
    expect(held.status.kind).toBe("unconfirmed");
  });

  it("shows an add from the Dash wallet as a receipt on Platform", () => {
    const done = platformRow(act("f", { kind: "fromCore", credits: "49944000000" }));
    expect([rowSource(done), sourceRowTitle(done), done.category, done.txType, done.amount, done.address, done.status]).toEqual(["platform", "Top Up", "received", "recvWithAddress", 49_944_000, "tdash1abc", done.status]);
    const pending = platformRow(act("g", { kind: "fromCore", state: "pending", estimated: true }));
    expect(pending.status).not.toBe(done.status);
    expect(isMayLandRow(pending)).toBe(false);
  });

  it("shows a recover of a refused transfer to Shielded as a receipt on Platform, with its own title (#402)", () => {
    const done = platformRow(act("r", { kind: "recovered", credits: "289944000000" }));
    expect([rowSource(done), sourceRowTitle(done), done.category, done.txType, done.amount, done.address]).toEqual(["platform", "Recovered from an unfinished transfer", "received", "recvWithAddress", 289_944_000, "tdash1abc"]);
    const pending = platformRow(act("s", { kind: "recovered", state: "pending", estimated: true }));
    expect(pending.status.kind).toBe("unconfirmed");
  });

  it("shows an unshield to an own Platform address as Unshield, a receipt there", () => {
    const done = platformRow(act("s", { kind: "fromShielded", credits: "25000000000" }));
    expect([sourceRowTitle(done), done.category, done.txType, done.amount, done.address]).toEqual(["Unshield", "received", "recvWithAddress", 25_000_000, "tdash1abc"]);
    const pending = platformRow(act("t", { kind: "fromShielded", state: "pending", mayLand: true }));
    expect(pending.status).not.toBe(done.status);
    expect(isMayLandRow(pending)).toBe(false);
    const failed = platformRow(act("u", { kind: "fromShielded", state: "failed" }));
    expect([sourceRowTitle(failed), failed.status.kind]).toEqual(["Unshield", "notAccepted"]);
  });

  it("maps incoming, outgoing and a move to history rows", () => {
    const incoming = platformRow(act("a"));
    expect(incoming).toMatchObject({ txid: "platform:incoming:a", txType: "recvWithAddress", category: "received", amount: 30_000_000, address: "tdash1abc" });
    expect(sourceRowTitle(incoming)).toBe("Received on Platform");
    const outgoing = platformRow(act("b", { kind: "outgoing", credits: "2000000000" }));
    expect(outgoing).toMatchObject({ txType: "sendToAddress", category: "sent", amount: -2_000_000 });
    expect(sourceRowTitle(outgoing)).toBe("Sent from Platform");
    const move = platformRow(act("c", { kind: "moveToCore", address: null, to: "ycore", expectedDuffs: 39_998_000, credits: "40000000000" }));
    expect(move).toMatchObject({ txType: "platformTransfer", category: "platform", amount: 39_998_000, address: "ycore" });
    expect(sourceRowTitle(move)).toBe("Withdraw");
    expect([rowSource(move), rowSource(core("abc", 1))]).toEqual(["platform", null]);
  });

  it("shows a send to a Platform address as a payment to its recipient", () => {
    const send = platformRow(act("s", { kind: "send", address: null, to: "tdash1kpayee", credits: "1006500000" }));
    expect(send).toMatchObject({ txid: "platform:send:s", txType: "sendToAddress", category: "sent", amount: -1_006_500, address: "tdash1kpayee" });
    expect(sourceRowTitle(send)).toBe("Sent to a Platform address");
    expect(platformRow(act("sp", { kind: "send", state: "pending", to: "tdash1kpayee" })).status.kind).toBe("unconfirmed");
  });

  it("shows a pending move as pending and a failed one as a problem", () => {
    expect(platformRow(act("p", { state: "pending" })).status.kind).toBe("unconfirmed");
    expect(platformRow(act("f", { state: "failed" })).status.kind).toBe("notAccepted");
  });

  it("shows a failed send or move that may still land as unconfirmed with its amount, never as not accepted", () => {
    const send = platformRow(act("s", { kind: "send", state: "failed", mayLand: true, address: null, to: "tdash1kpayee", credits: "1019500000" }));
    expect(send).toMatchObject({ txid: "platform:send:s:mayland", amount: -1_019_500, status: { kind: "unconfirmed" }, address: "tdash1kpayee" });
    expect(isMayLandRow(send)).toBe(true);
    expect(sourceRowTitle(send)).toBe("Sent to a Platform address");
    const move = platformRow(act("m", { kind: "moveToCore", state: "failed", mayLand: true, to: "ycore", expectedDuffs: null, credits: "40000000000" }));
    expect(move).toMatchObject({ status: { kind: "unconfirmed" }, amount: 40_000_000 });
    expect(isMayLandRow(move)).toBe(true);
    // One that never will stays a problem; a pending one is a plain pending row.
    const gone = platformRow(act("g", { kind: "send", state: "failed", mayLand: false, to: "tdash1kpayee" }));
    expect([gone.status.kind, isMayLandRow(gone)]).toEqual(["notAccepted", false]);
    expect(isMayLandRow(platformRow(act("p", { kind: "send", state: "pending", mayLand: true, to: "tdash1kpayee" })))).toBe(false);
  });

  it("shows a replaced send like a replaced move: no amount, no problem", () => {
    const row = platformRow(act("r", { kind: "send", state: "replaced", to: "tdash1kpayee" }));
    expect(row).toMatchObject({ amount: 0, status: { kind: "confirmed" } });
    expect(isReplacedRow(row)).toBe(true);
  });

  it("shows a replaced move as neither a problem nor an amount", () => {
    const row = platformRow(act("r", { kind: "moveToCore", state: "replaced", expectedDuffs: null, to: null, address: null }));
    expect(row).toMatchObject({ amount: 0, status: { kind: "confirmed" } });
    expect([isReplacedRow(row), isReplacedRow(platformRow(act("d", { kind: "moveToCore" })))]).toEqual([true, false]);
    expect(rowSource(row)).toBe("platform");
  });
});

describe("a group that settled with no named winner", () => {
  const unknown = (id: string, over: Partial<PlatformActivity>) => platformRow(act(id, { address: null, winnerKnown: false, ...over }));
  const MOVE = "Only one of this move and another one from the same Platform addresses went through. Check your Platform balance and Dash wallet before moving again.";
  const PAY = "Only one of this payment and another one from the same Platform addresses went through. Check whether the recipient was paid before paying again.";
  const TOP_UP = "This top-up may not have gone through. Check your DashPay balance before topping up again.";

  it("titles every row of each kind as settled with another, with the kind's text", () => {
    const rows = [
      unknown("m", { kind: "moveToCore", state: "done" }),
      unknown("s", { kind: "send", state: "replaced", to: "tdash1kpayee" }),
      unknown("c", { kind: "contactPayment", state: "replaced", to: "tdash1kpayee" }),
      unknown("t", { kind: "toIdentity", state: "done" }),
      unknown("x", { kind: "moveToCore", state: "failed", mayLand: true }),
    ];
    expect(rows.map(sourceRowTitle)).toEqual(Array(5).fill("Settled with another payment or move"));
    expect(rows.map((r) => settledUnknownText(r).text)).toEqual([MOVE, PAY, PAY, TOP_UP, MOVE]);
    expect(rows.map((r) => [isSettledUnknownRow(r), isReplacedRow(r), isMayLandRow(r), r.status.kind])).toEqual(Array(5).fill([true, false, false, "confirmed"]));
  });

  it("puts the group's debit on its newest (done) row only", () => {
    const newest = unknown("m", { kind: "moveToCore", state: "done", credits: "30000000000" });
    const older = unknown("s", { kind: "send", state: "replaced", credits: "25000000000", to: "tdash1kpayee" });
    const exit = unknown("x", { kind: "moveToCore", state: "failed", credits: "20000000000" });
    expect([newest.amount, older.amount, exit.amount]).toEqual([30_000_000, 0, 0]);
    const topUp = unknown("t", { kind: "toIdentity", state: "done", credits: "20000000000" });
    expect(topUp.amount).toBe(-20_000_000);
  });

  it("keeps a group with a named winner as it was", () => {
    const replaced = platformRow(act("r", { kind: "moveToCore", state: "replaced", address: null }));
    expect([isSettledUnknownRow(replaced), isReplacedRow(replaced), sourceRowTitle(replaced)]).toEqual([false, true, "Withdraw"]);
  });

  it("finds a settled row's record", () => {
    const record = act("m", { kind: "moveToCore", winnerKnown: false });
    expect(findSourceRecord(platformRow(record).txid, [record], [])?.record).toBe(record);
  });
});

describe("shielded activity rows", () => {
  it("titles each kind and signs the direction", () => {
    const received = shieldedRow(shield("a"));
    expect(received).toMatchObject({ txid: "shielded:received:a", txType: "recvWithAddress", amount: 50_000_000, label: "Lunch", blockHeight: 12 });
    expect(sourceRowTitle(received)).toBe("Received in Shielded");
    const sent = shieldedRow(shield("b", { kind: "sent", direction: "out", credits: "10000000000", counterparty: "tdash1zxyz" }));
    expect(sent).toMatchObject({ txType: "sendToAddress", amount: -10_000_000, address: "tdash1zxyz" });
    expect(sourceRowTitle(sent)).toBe("Sent from Shielded");
    const sentWithFee = shieldedRow(shield("b2", { kind: "sent", direction: "out", credits: "50000000000", feeCredits: "114140000", counterparty: "tdash1zxyz" }));
    expect(sentWithFee.amount).toBe(-50_114_140);
    const refused = shieldedRow(shield("b3", { kind: "sent", direction: "out", status: "failed", refusal: "released", credits: "50000000000", feeCredits: "114140000" }));
    expect(refused.amount).toBe(-50_000_000);
    const addWithFee = shieldedRow(shield("c2", { kind: "shieldFromCore", direction: "selfTransfer", credits: "85000000000", feeCredits: "10000000" }));
    expect(addWithFee.amount).toBe(85_000_000);
    const add = shieldedRow(shield("c", { kind: "shieldFromCore", direction: "selfTransfer" }));
    expect(add).toMatchObject({ txType: "platformTransfer", category: "platform" });
    expect(sourceRowTitle(add)).toBe("Shield");
    // E1's contract: `unshield` pays a Platform address, `withdrawal` a Core address.
    const unshield = shieldedRow(shield("d", { kind: "unshield", direction: "out", credits: "10000000000", counterparty: "tdash1platformaddress" }));
    expect(unshield).toMatchObject({ txType: "sendToAddress", category: "sent", amount: -10_000_000, address: "tdash1platformaddress" });
    expect(sourceRowTitle(unshield)).toBe("Sent to Platform");
    const unshieldSelf = shieldedRow(shield("d2", { kind: "unshield", direction: "selfTransfer" }));
    expect([unshieldSelf.category, sourceRowTitle(unshieldSelf)]).toEqual(["platform", "Unshield"]);
    // A withdrawal to the wallet's own address (the engine says selfTransfer) is Transfer's move; to any
    // other address it is Pay's send from Shielded, a payment out with its fee.
    const withdrawal = shieldedRow(shield("w", { kind: "withdrawal", direction: "selfTransfer", counterparty: "yCoreAddress" }));
    expect([withdrawal.category, sourceRowTitle(withdrawal)]).toEqual(["platform", "Unshield"]);
    const paid = shieldedRow(shield("w2", { kind: "withdrawal", direction: "out", credits: "10000000000", feeCredits: "20000000", counterparty: "yPayee" }));
    expect(paid).toMatchObject({ txType: "sendToAddress", category: "sent", amount: -10_020_000, address: "yPayee" });
    expect(sourceRowTitle(paid)).toBe("Sent from Shielded");
    expect(shieldedRow({ ...shield("w4", { kind: "withdrawal", direction: "out", status: "pending", counterparty: "yPayee" }), pendingDispatch: "broadcast" }).pendingDispatch).toBe("broadcast");
    const unnamed = shieldedRow(shield("w3", { kind: "withdrawal", direction: "out", counterparty: null }));
    expect([unnamed.category, sourceRowTitle(unnamed)]).toEqual(["platform", "Unshield"]);
    // Whatever its kind, a move between the account's own notes is internal: no sign.
    expect(shieldedRow(shield("s", { kind: "spend", direction: "selfTransfer" })).txType).toBe("platformTransfer");
    expect(sourceRowTitle(shieldedRow(shield("e", { kind: "identityTopUp", direction: "out" })))).toBe("Top Up");
    // What a scan found coming in reads as received, never "paid".
    expect(sourceRowTitle(shieldedRow(shield("in", { kind: "spend", direction: "in" })))).toBe("Received in Shielded");
    expect(sourceRowTitle(shieldedRow(shield("out", { kind: "spend", direction: "out" })))).toBe("Paid from Shielded");
    expect(rowSource(received)).toBe("shielded");
  });

  it("shows a send to the wallet's own shielded address as a send to yourself of its fee (#1963)", () => {
    const toSelf = shieldedRow(shield("ts", { kind: "sent", direction: "selfTransfer", credits: "5000000000", feeCredits: "114140000", counterparty: "tdash1zown", memo: "Rent" }));
    expect(toSelf).toMatchObject({ txType: "sendToSelf", category: "sent", amount: -114_140, address: "tdash1zown", label: "Rent" });
    expect(sourceRowTitle(toSelf)).toBe("Sent to yourself");
    const pending = shieldedRow(shield("tp", { kind: "sent", direction: "selfTransfer", status: "pending", credits: "5000000000", feeCredits: "114140000" }));
    expect([pending.amount, pending.pendingDispatch]).toEqual([-114_140, "queued"]);
    const refused = shieldedRow(shield("tr", { kind: "sent", direction: "selfTransfer", status: "failed", refusal: "released", credits: "5000000000", feeCredits: "114140000" }));
    expect(Object.is(refused.amount, 0)).toBe(true);
    expect(shieldedRow(shield("tn", { kind: "sent", direction: "selfTransfer", feeCredits: null })).amount).toBe(0);
  });

  it("titles a contact payment by its source: Paid from Platform", () => {
    const row = platformRow(act("cp", { kind: "contactPayment", state: "done", to: "yXcontact", contact: { identity: "bob", contact: "me" } as never }));
    expect([sourceRowTitle(row), row.amount < 0]).toEqual(["Paid from Platform", true]);
    expect(sourceRowTitle(shieldedRow(shield("sp", { kind: "spend", direction: "out" })))).toBe("Paid from Shielded");
  });

  it("keeps a contact payment that failed by height but may still land unconfirmed and outgoing, at its recipient", () => {
    const contact = { identity: "bob", contact: "me" } as never;
    const held = platformRow(act("cq", { kind: "contactPayment", state: "failed", mayLand: true, address: "tdash1kfrom", to: "yXcontact", credits: "1019500000", contact }));
    expect(held).toMatchObject({ txid: "platform:contactPayment:cq:mayland", amount: -1_019_500, status: { kind: "unconfirmed" }, address: "yXcontact" });
    expect(isMayLandRow(held)).toBe(true);
    const gone = platformRow(act("cr", { kind: "contactPayment", state: "failed", mayLand: false, to: "yXcontact", contact }));
    expect([gone.status.kind, isMayLandRow(gone)]).toEqual(["notAccepted", false]);
  });

  it("maps the status", () => {
    expect(shieldedRow(shield("p", { status: "pending" })).status.kind).toBe("unconfirmed");
    expect(shieldedRow(shield("u", { status: "unknown" })).status.kind).toBe("unconfirmed");
    expect(shieldedRow(shield("f", { status: "failed" })).status.kind).toBe("notAccepted");
    expect(shieldedRow(shield("n", { createdAt: null })).timestamp).toBeNull();
  });

  it("shows a refused spend whose funds stay held as one that may still go through, never as not accepted", () => {
    const held = shieldedRow(shield("h", { kind: "withdrawal", direction: "out", credits: "10000000000", status: "pending", refusal: "held" }));
    expect(held).toMatchObject({ txid: "shielded:withdrawal:h:mayland", status: { kind: "unconfirmed" } });
    expect(isMayLandRow(held)).toBe(true);
    expect(held.amount).toBe(-creditsToDuffs("10000000000"));
    // A held refusal is never "not accepted", whatever status reaches the renderer.
    expect(shieldedRow(shield("h2", { status: "failed", refusal: "held" })).status.kind).toBe("unconfirmed");
    const released = shieldedRow(shield("r", { kind: "sent", direction: "out", status: "failed", refusal: "released" }));
    expect([released.txid, released.status.kind, isMayLandRow(released)]).toEqual(["shielded:sent:r", "notAccepted", false]);
    // Its details find the record and keep the state.
    const found = findSourceRecord("shielded:withdrawal:h:mayland", [], [shield("h", { kind: "withdrawal", direction: "out", status: "pending", refusal: "held" })]);
    expect(found?.row.txid).toBe("shielded:withdrawal:h:mayland");
  });

  it("shows a held payment as one that may still go through, never as not accepted", () => {
    const held = heldActivities({ heldSpends: [{ activityId: "h", transition: "00", credits: "1" }] } as ShieldedStatus);
    const sent = { kind: "sent", direction: "out", credits: "29980000000" } as const;
    for (const status of ["unknown", "pending", "failed"] as const) {
      const row = shieldedRow(shield("h", { ...sent, status }), held);
      expect(row).toMatchObject({ txid: "shielded:sent:h:mayland", status: { kind: "unconfirmed" }, amount: -29_980_000 });
      expect([isMayLandRow(row), sourceRowTitle(row)]).toEqual([true, "Sent from Shielded"]);
    }
    expect(SourceRowText.mayLand).toBe("May still go through");
    // Confirmed, or not held: as before.
    expect(isMayLandRow(shieldedRow(shield("h", { ...sent, status: "confirmed" }), held))).toBe(false);
    expect(shieldedRow(shield("x", { ...sent, status: "failed" }), held).status.kind).toBe("notAccepted");
    const failedSend = shield("x", { ...sent, status: "failed" });
    for (const unread of [null, undefined]) {
      const status = heldActivities(unread);
      expect(shieldedRow(failedSend, status)).toMatchObject({ txid: "shielded:sent:x:mayland", status: { kind: "unconfirmed" } });
      expect(findSourceRecord("shielded:sent:x:mayland", [], [failedSend], status)?.row.txid).toBe("shielded:sent:x:mayland");
      expect(shieldedRow(shield("r", { status: "failed", direction: "in" }), status).status.kind).toBe("notAccepted");
    }
    // The engine's refusal outranks the status's list, which may be older: a release is final, and a
    // held refusal stays held whatever the list says.
    const released = shieldedRow(shield("h", { ...sent, status: "failed", refusal: "released" }), held);
    expect([released.txid, released.status.kind, isMayLandRow(released)]).toEqual(["shielded:sent:h", "notAccepted", false]);
    const stillHeld = shieldedRow(shield("y", { ...sent, status: "pending", refusal: "held" }), held);
    expect([stillHeld.status.kind, isMayLandRow(stillHeld)]).toEqual(["unconfirmed", true]);
    // Its details find the record and keep the state.
    const found = findSourceRecord("shielded:sent:h:mayland", [], [shield("h", { ...sent, status: "unknown" })], held);
    expect(found?.row.txid).toBe("shielded:sent:h:mayland");
  });

  it("Shielded held refusal copy does not promise already-spent notes return (#917)", () => {
    const withAmount = t("activity.sourceDetail.refusal.held", { amount: "0.10020000 tDASH" });
    const noAmount = t("activity.sourceDetail.refusal.heldNoAmount");
    for (const copy of [withAmount, noAmount]) {
      expect(copy).not.toContain("the funds become spendable again");
      expect(copy).toContain("stay held until it goes through or no longer can");
    }
  });
});

describe("merging into Activity", () => {
  it("merges by date, newest first, the Core row first on a tie", () => {
    const extra = [platformRow(act("p2", { at: 2000 })), platformRow(act("p1", { at: 1000 })), shieldedRow(shield("s", { createdAt: 3500 }))];
    expect(ids(mergeActivity([core("c3", 3000), core("c1", 1000)], false, extra))).toEqual(["shielded:received:s", "c3", "platform:incoming:p2", "c1", "platform:incoming:p1"]);
  });

  it("holds back rows older than the loaded Core rows while more pages exist", () => {
    const extra = [platformRow(act("new", { at: 2500 })), platformRow(act("old", { at: 500 }))];
    expect(ids(mergeActivity([core("c3", 3000), core("c2", 2000)], true, extra))).toEqual(["c3", "platform:incoming:new", "c2"]);
    expect(ids(mergeActivity([core("c3", 3000), core("c2", 2000)], false, extra))).toContain("platform:incoming:old");
  });

  it("applies the date range (end exclusive) and the minimum amount", () => {
    const extra = [platformRow(act("a", { at: 100 })), platformRow(act("b", { at: 200 })), platformRow(act("c", { at: 300, credits: "1000000" }))];
    expect(ids(filterExtra(extra, { dateFrom: 150, dateTo: 300 }))).toEqual(["platform:incoming:b"]);
    expect(ids(filterExtra(extra, { minAmount: 1_000_000 }))).toEqual(["platform:incoming:a", "platform:incoming:b"]);
    expect(filterExtra(extra, {})).toHaveLength(3);
  });

  it("treats a row without a time as the newest, as the engine does", () => {
    const undated = { ...core("mempool", 0), timestamp: null };
    const sh = shieldedRow(shield("n", { createdAt: null }));
    // Stays on top among the Core rows, and a Shielded row without a time passes the page cut.
    expect(ids(mergeActivity([undated, core("c3", 3000), core("c2", 2000)], true, [platformRow(act("p", { at: 2500 })), sh]))).toEqual(["mempool", "shielded:received:n", "c3", "platform:incoming:p", "c2"]);
    // A date range drops what has no time, as it drops Core's.
    expect(filterExtra([sh], { dateFrom: 1 })).toEqual([]);
    expect(filterExtra([sh], {})).toEqual([sh]);
  });

  it("returns the Core rows as they are without extra rows", () => {
    const rows = [core("c1", 1)];
    expect(mergeActivity(rows, false, [])).toBe(rows);
  });

  it("pairs the Platform credit with its exact Core lock, not a similar debit", () => {
    const lock: TxRow = { ...core("lock", 1000, -2_000_000), txType: "assetLock", category: "platform", fee: 254 };
    const other = { ...lock, txid: "other" };
    const fund = platformRow(act("fund-lock", { kind: "fromCore", credits: "1980000000", at: 1200 }));
    expect(mergeActivity([other], false, [fund])).toEqual([fund, other]);
    const rows = mergeActivity([other, lock], false, [fund]);
    expect(ids(rows)).toEqual(["other", "lock"]);
    expect(rows[1]).toMatchObject(lock);
    expect(decorateActivityRow(rows[1], new Map())).toMatchObject({ title: "Top Up" });
    expect(decorateActivityRow(rows[1], new Map())).not.toHaveProperty("tag");
    // An own move: unsigned, the credit that arrived (1,980,000,000 credits = 1,980,000 duffs); with the
    // fee, and what the credit cost the lock, what left the Dash wallet.
    const figure = rowFigure(rows[1], (duffs, signed) => `${signed && duffs > 0 ? "+" : ""}${duffs}`);
    expect(figure).toEqual({ text: "1980000", duffs: 1_980_000, below: false });
    // Platform's estimate of the credit reads as one on the row too.
    const estimated = mergeActivity([lock], false, [platformRow(act("fund-lock", { kind: "fromCore", credits: "1980000000", at: 1200, estimated: true }))]);
    expect(rowFigure(estimated[0], (duffs, signed) => `${signed && duffs > 0 ? "+" : ""}${duffs}`).text).toBe("≈ 1980000");
    expect(figureType(mergeActivity([other], false, [fund])[1] as TxRow)).toBe("assetLock");
    expect(activityList([lock], false, [fund], { dateFrom: 900 }).extraShown).toEqual([]);
    expect(mergeActivity([lock], true, [fund])).toEqual([rows[1]]);
  });

  it("keeps pending Platform dispatch visible on the lock and never masks a Core problem", () => {
    const lock: TxRow = { ...core("lock", 1000, -2_000_000), txType: "assetLock", category: "platform" };
    const pending = platformRow(act("fund-lock", { kind: "fromCore", state: "pending", pendingDispatch: "broadcast" }));
    const rows = mergeActivity([lock], false, [pending]);
    expect(ids(rows)).toEqual(["lock"]);
    expect(decorateActivityRow(rows[0], new Map())).toMatchObject({ title: "Sent", note: "Pending", tag: "Platform" });
    const failed: TxRow = { ...lock, status: { ...lock.status, kind: "conflicted" } };
    const [problem] = mergeActivity([failed], false, [pending]);
    expect(problem.status.kind).toBe("conflicted");
    expect(decorateActivityRow(problem, new Map()).note).toBeUndefined();
  });

  it("keeps unrelated locks, recoveries and incoming payments separate", () => {
    const lock: TxRow = { ...core("lock", 1000, -2_000_000), txType: "assetLock", category: "platform" };
    const fund = platformRow(act("fund-lock", { kind: "fromCore" }));
    for (const purpose of [{ kind: "shield" }, { kind: "usernameRegistration", username: "fixture" }] as const) {
      expect(mergeActivity([{ ...lock, purpose }], false, [fund])).toHaveLength(2);
    }
    expect(mergeActivity([core("lock", 1000)], false, [fund])).toHaveLength(2);
    for (const kind of ["recovered", "incoming"] as const) {
      expect(mergeActivity([lock], false, [platformRow(act("fund-lock", { kind }))])).toHaveLength(2);
    }
  });

  it("never folds a held move: next to a confirmed move that takes another move's payout", () => {
    const payout = (txid: string, t: number, amount: number): TxRow => ({ ...core(txid, t), txType: "platformTransfer", category: "platform", amount, address: "Xabh", label: "Unshield" });
    const move = (id: string, credits: string, createdAt: number, status: ShieldedActivity["status"], refusal?: ShieldedActivity["refusal"]) =>
      shieldedRow(shield(id, { kind: "withdrawal", direction: "out", credits, counterparty: "Xabh", status, createdAt, ...(refusal ? { refusal } : {}) }), new Set());
    // A (0.095, t=0) pays out at t=101; B (0.10, t=100) pays out at t=300; H (0.10, t=250) is held.
    const rows = mergeActivity(
      [payout("pB", 300, 9_999_810), payout("pA", 101, 9_499_810)],
      false,
      [move("H", "10000000000", 250, "failed", "held"), move("B", "10000000000", 100, "confirmed"), move("A", "9500000000", 0, "confirmed")],
    );
    expect(ids(rows)).toContain("shielded:withdrawal:H:mayland");
  });

  describe("a payout named by the withdrawal it pays out (payoutNames)", () => {
    const H = 3_600;
    const unlock = (txid: string, addr: string, amount: number, timestamp: number | null, purpose?: TxPurpose): TxRow => ({ ...core(txid, timestamp ?? 0, amount), timestamp, txType: "platformTransfer", category: "platform", address: addr, label: null, ...(purpose ? { purpose } : {}) });
    const move = (id: string, to: string, at: number) => act(id, { kind: "moveToCore", state: "done", to, address: null, expectedDuffs: 10_000_000, credits: "10000000000", at });
    const withdrawal = (id: string, to: string, at: number, coreTxid?: string) => ({ ...shield(id, { kind: "withdrawal", direction: "selfTransfer", credits: "10000000000", counterparty: to, createdAt: at }), ...(coreTxid ? { coreTxid } : {}) });
    const names = (unlocks: TxRow[], platform: PlatformActivity[], shielded: ShieldedActivity[] = [], complete = true) => Object.fromEntries(payoutNames(unlocks, complete, platform, shielded));

    it("names a payout only when it is the move's recorded payout to the duff", () => {
      expect(names([unlock("own", "Xa", 10_000_000, 1100)], [move("m", "Xa", 1000)])).toEqual({ own: { kind: "fromPlatform" } });
      expect(names([unlock("near", "Xa", 9_999_999, 1100)], [move("m", "Xa", 1000)])).toEqual({});
      expect(names([unlock("over", "Xa", 10_000_001, 1100)], [move("m", "Xa", 1000)])).toEqual({});
      // A move with no recorded payout (a cancel group's), or one not done, names nothing.
      expect(names([unlock("own", "Xa", 10_000_000, 1100)], [{ ...move("m", "Xa", 1000), expectedDuffs: null }])).toEqual({});
      expect(names([unlock("own", "Xa", 10_000_000, 1100)], [{ ...move("m", "Xa", 1000), state: "pending" }])).toEqual({});
    });

    it("never names a stranger's payment while the move's own payout is not listed yet", () => {
      // R4: the move is done, its payout not mined yet; someone pays the same receive address 95% of it from Shielded.
      expect(names([unlock("payer", "Xa", 9_500_000, 1000 + H)], [move("m", "Xa", 1000)])).toEqual({});
      for (const amount of [9_000_000, 9_999_999]) expect(names([unlock("payer", "Xa", amount, 1000 + H)], [move("m", "Xa", 1000)])).toEqual({});
      // R5: the own payout is listed with no time.
      expect(names([unlock("own", "Xa", 10_000_000, null), unlock("payer", "Xa", 9_500_000, 1000 + H)], [move("m", "Xa", 1000)])).toEqual({});
      expect(names([unlock("own", "Xa", 10_000_000, null), unlock("twin", "Xa", 10_000_000, 1000 + H)], [move("m", "Xa", 1000)])).toEqual({});
    });

    it("names neither when another payment to that address could be the payout, whichever is closer in time", () => {
      expect(names([unlock("own", "Xa", 10_000_000, 1100), unlock("twin", "Xa", 10_000_000, 1050)], [move("m", "Xa", 1000)])).toEqual({});
      expect(names([unlock("own", "Xa", 10_000_000, 1100), unlock("named", "Xa", 10_000_000, 1200, { kind: "fromPlatform" })], [move("m", "Xa", 1000)])).toEqual({});
      // A payer's smaller payment is no rival for the exact one.
      expect(names([unlock("own", "Xa", 10_000_000, 1100), unlock("payer", "Xa", 9_500_000, 1050)], [move("m", "Xa", 1000)])).toEqual({ own: { kind: "fromPlatform" } });
    });

    it("names neither when another withdrawal could have paid the one payout: a move, a pending one, or Shielded's", () => {
      expect(names([unlock("own", "Xa", 10_000_000, 1100)], [move("m1", "Xa", 1000), move("m2", "Xa", 1050)])).toEqual({});
      expect(names([unlock("own", "Xa", 10_000_000, 1100)], [move("m1", "Xa", 1000), { ...move("m2", "Xa", 1050), state: "pending" }])).toEqual({});
      expect(names([unlock("own", "Xa", 10_000_000, 1100)], [move("m", "Xa", 1000)], [withdrawal("w", "Xa", 1050)])).toEqual({});
      expect(names([unlock("own", "Xa", 10_000_000, 1100)], [move("m", "Xa", 1000)], [withdrawal("w", "Xa", 0)])).toEqual({});
    });

    it("never names a Shielded withdrawal's payout by a guess", () => {
      expect(names([unlock("own", "Xs", 9_999_810, 1100)], [], [withdrawal("w", "Xs", 1000)])).toEqual({});
      expect(names([unlock("own", "Xs", 10_000_000, 1100)], [], [withdrawal("w", "Xs", 1000)])).toEqual({});
    });

    it("never names a payment a day or more after the move, or long before it", () => {
      expect(names([unlock("later", "Xa", 10_000_000, 1000 + 30 * 24 * H)], [move("m", "Xa", 1000)])).toEqual({});
      expect(names([unlock("next-day", "Xa", 10_000_000, 1000 + 25 * H)], [move("m", "Xa", 1000)])).toEqual({});
      expect(names([unlock("before", "Xa", 10_000_000, 1000 - 3 * H)], [move("m", "Xa", 1000)])).toEqual({});
      expect(names([unlock("delayed", "Xa", 10_000_000, 1000 + 23 * H)], [move("m", "Xa", 1000)])).toEqual({ delayed: { kind: "fromPlatform" } });
    });

    it("never names a payment with no time", () => {
      expect(names([unlock("untimed", "Xa", 10_000_000, null)], [move("m", "Xa", 1000)])).toEqual({});
    });

    it("names nothing when a read failed, even with its last answer kept: a missing record could be the rival", () => {
      const unlocks = { data: { rows: [unlock("own", "Xa", 10_000_000, 1100)], nextCursor: null, totalMatching: null }, isError: false };
      const platform = { data: [move("m", "Xa", 1000)], isError: false };
      const shielded = { data: [] as ShieldedActivity[], isError: false };
      expect(Object.fromEntries(namesFrom(unlocks, platform, shielded))).toEqual({ own: { kind: "fromPlatform" } });
      expect(namesFrom(unlocks, platform, { ...shielded, isError: true }).size).toBe(0);
      expect(namesFrom(unlocks, { ...platform, isError: true }, shielded).size).toBe(0);
      expect(namesFrom({ ...unlocks, isError: true }, platform, shielded).size).toBe(0);
      expect(namesFrom(unlocks, platform, { isError: true }).size).toBe(0);
      expect(namesFrom(unlocks, platform, { isError: false }).size).toBe(0);
      // A build without Shielded answers null: no Shielded withdrawal can be a rival.
      expect(Object.fromEntries(namesFrom(unlocks, platform, { data: null, isError: false }))).toEqual({ own: { kind: "fromPlatform" } });
    });

    it("reads the wallet's unlocks only when a done move with a recorded payout could name one", () => {
      expect(namesAnyPayout([move("m", "Xa", 1000)])).toBe(true);
      expect(namesAnyPayout([{ ...move("m", "Xa", 1000), expectedDuffs: null }, { ...move("p", "Xa", 1000), state: "pending" }])).toBe(false);
      expect(namesAnyPayout([act("s", { kind: "send", state: "done" })])).toBe(false);
      expect(namesAnyPayout([])).toBe(false);
      expect(namesAnyPayout(null)).toBe(false);
      expect(namesAnyPayout(undefined)).toBe(false);
    });

    it("names nothing when the read of the wallet's payouts stopped short: a rival could be on a page not read", () => {
      expect(names([unlock("own", "Xa", 10_000_000, 1100)], [move("m", "Xa", 1000)], [], false)).toEqual({});
    });

    it("leaves a Shielded withdrawal with a recorded Dash txid to that exact link", () => {
      expect(names([unlock("own", "Xs", 9_999_810, 1100)], [], [withdrawal("w", "Xs", 1000, "own")])).toEqual({});
      expect(withShieldedLegs([unlock("own", "Xs", 9_999_810, 1100)], [withdrawal("w", "Xs", 1000, "own")])[0].purpose).toEqual({ kind: "fromShielded" });
    });

    it("names the row the same in every list and in its details sheet", () => {
      const read = payoutNames([unlock("own", "Xa", 10_000_000, 1100)], true, [move("m", "Xa", 1000)], []);
      const [listed] = withPayoutNames([unlock("own", "Xa", 10_000_000, 1100)], read);
      expect(txTitle(listed)).toBe("Withdraw");
      const done = <T,>(data: T) => ({ data, isPending: false });
      const sheet = detailRow(unlock("own", "Xa", 10_000_000, 1100), { shielded: done([] as ShieldedActivity[]), status: done(null), names: done(read) });
      expect(sheet).toEqual({ row: listed, settling: false });
      // An engine-named row keeps its name.
      expect(withPayoutNames([unlock("own", "Xa", 10_000_000, 1100, { kind: "fromShielded" })], read)[0].purpose).toEqual({ kind: "fromShielded" });
      // Hiding the withdrawal row beside its payout names nothing by itself.
      const [row] = mergeActivity([unlock("own", "Xa", 10_000_000, 1100)], false, [platformRow(move("m", "Xa", 1000))]);
      expect(txTitle(row)).toBe("Received");
    });
  });

  it("holds the details sheet's name until the reads that may name it answer, a lock only for Shielded's", () => {
    const payout: TxRow = { ...core("p", 1100), txType: "platformTransfer", category: "platform", amount: 9_999_810, address: "Xmove", label: null };
    const lock: TxRow = { ...core("l", 1100, -1_000), txType: "assetLock", category: "platform" };
    const done = <T,>(data: T) => ({ data, isPending: false });
    const waiting = { data: undefined, isPending: true };
    const settled = { shielded: done([] as ShieldedActivity[]), status: done(null), names: done(new Map() as ReadonlyMap<string, TxPurpose>) };
    expect(detailRow(payout, settled)).toEqual({ row: payout, settling: false });
    for (const pending of ["shielded", "status", "names"] as const) expect(detailRow(payout, { ...settled, [pending]: waiting }).settling).toBe(true);
    expect(detailRow(lock, { ...settled, names: waiting }).settling).toBe(false);
    expect(detailRow(lock, { ...settled, shielded: waiting }).settling).toBe(true);
    // A read that failed has answered: the sheet shows what it knows.
    expect(detailRow(payout, { ...settled, names: { data: undefined, isPending: false } })).toEqual({ row: payout, settling: false });
    // A row the engine names, or one that is no lock or unlock, never waits.
    expect(detailRow({ ...payout, purpose: { kind: "fromShielded" } }, { shielded: waiting, status: waiting, names: waiting }).settling).toBe(false);
    expect(detailRow(core("x", 1), { shielded: waiting, status: waiting, names: waiting }).settling).toBe(false);
  });

  it("never folds a held move: next to a Platform move and its cancel whose outcome is unknown", () => {
    const addr = "Xcancel";
    const payout: TxRow = { ...core("p", 1100), txType: "platformTransfer", category: "platform", amount: 9_999_810, address: addr, label: null };
    const all = [
      act("m", { kind: "moveToCore", state: "failed", winnerKnown: false, to: addr, expectedDuffs: 10_000_000, credits: "10000000000", at: 1000 }),
      act("c", { kind: "send", state: "done", winnerKnown: false, cancels: "m", to: addr, credits: "10000000000", at: 1010 }),
    ];
    const held = shieldedRow(shield("h", { kind: "withdrawal", direction: "out", credits: "10000000000", counterparty: addr, status: "failed", refusal: "held", createdAt: 1020 }), new Set());
    const pending = shieldedRow(shield("q", { kind: "withdrawal", direction: "out", credits: "10000000000", counterparty: addr, status: "pending", createdAt: 1030 }), new Set());
    const extra = [...all.map((a) => platformRow(a, all)), held, pending];
    const shown = ids(mergeActivity([payout], false, extra));
    expect(shown).toContain(held.txid);
    expect(shown).toContain(pending.txid);
  });

  it("lets a move outside a filter or past the page cut still claim its own payout, and keeps every not-confirmed row", () => {
    const payout: TxRow = { ...core("p", 1100), txType: "platformTransfer", category: "platform", amount: 9_999_810, address: "Xsame", label: "Unshield" };
    const move = (id: string, createdAt: number, status: ShieldedActivity["status"], refusal?: ShieldedActivity["refusal"]) =>
      shieldedRow(shield(id, { kind: "withdrawal", direction: "out", credits: "10000000000", counterparty: "Xsame", status, createdAt, ...(refusal ? { refusal } : {}) }), new Set());
    const extra = [move("c", 1000, "confirmed"), move("h", 1010, "failed", "held")];
    expect(ids(activityList([payout], false, extra, { dateFrom: 1005 }).extraShown)).toEqual(["shielded:withdrawal:h:mayland"]);
    expect(ids(mergeActivity([payout, core("other", 1005)], true, extra))).toEqual(["p", "shielded:withdrawal:h:mayland", "other"]);
  });

  it("over random sets, keeps every not-confirmed row as main does, through filters and page cuts", () => {
    let seed = 1877;
    const rand = () => {
      seed = (seed + 0x6d2b79f5) | 0;
      let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
    const pick = <T,>(xs: readonly T[]): T => xs[Math.floor(rand() * xs.length)];
    const addresses = ["Xone", "Xtwo"];
    const duffs = [10_000_000, 9_500_000, 2_000_000];
    let checked = 0;
    for (let round = 0; round < 2000; round++) {
      const extra: TxRow[] = [];
      const platform: PlatformActivity[] = [];
      for (let i = 0, n = 1 + Math.floor(rand() * 5); i < n; i++) {
        const credits = String(BigInt(pick(duffs)) * 1000n);
        const to = pick(addresses);
        const at = Math.floor(rand() * 1000);
        if (rand() < 0.5) {
          const status = pick(["confirmed", "pending", "held", "failed"] as const);
          const a = shield(`s${round}-${i}`, { kind: "withdrawal", direction: "out", credits, counterparty: to, createdAt: at, status: status === "held" ? "failed" : status, ...(status === "held" ? { refusal: "held" as const } : {}) });
          extra.push(shieldedRow(a, new Set()));
        } else {
          const id = `m${round}-${i}`;
          const state = pick(["done", "pending", "failed", "replaced"] as const);
          platform.push(act(id, { kind: "moveToCore", state, to, expectedDuffs: Number(BigInt(credits) / 1000n), credits, at, mayLand: rand() < 0.5, winnerKnown: rand() < 0.2 ? false : undefined }));
          if (rand() < 0.3) platform.push(act(`${id}-c`, { kind: "send", state: pick(["done", "pending"] as const), cancels: id, to, credits, at: at + 5, winnerKnown: rand() < 0.5 ? false : undefined }));
        }
      }
      extra.push(...platform.map((a) => platformRow(a, platform)));
      const payouts: TxRow[] = [];
      for (let i = 0, n = Math.floor(rand() * 5); i < n; i++) {
        const t = rand() < 0.2 ? null : Math.floor(rand() * 1200);
        payouts.push({ ...core(`p${round}-${i}`, t ?? 0), timestamp: t, txType: "platformTransfer", category: "platform", amount: pick(duffs) - pick([0, 190, 900, 300_000]), address: pick(addresses), label: "Unshield" });
      }
      const notConfirmed = extra.filter((r) => r.status.kind !== "confirmed");
      const filter = rand() < 0.5 ? {} : { dateFrom: Math.floor(rand() * 1000), minAmount: rand() < 0.5 ? undefined : 5_000_000 };
      const filtered = new Set(ids(filterExtra(notConfirmed, filter)));
      const kept = new Set(ids(activityList(payouts, false, extra, filter).extraShown));
      for (const id of filtered) expect(kept.has(id)).toBe(true);
      const cut = payouts.length > 0 && rand() < 0.5;
      const oldest = cut ? (payouts.at(-1)?.timestamp ?? null) : null;
      const merged = new Set(ids(mergeActivity(payouts, cut, extra)));
      for (const r of notConfirmed) {
        if (oldest !== null && (r.timestamp ?? Number.POSITIVE_INFINITY) < oldest) continue;
        expect(merged.has(r.txid)).toBe(true);
        checked++;
      }
    }
    expect(checked).toBeGreaterThan(1000);
  });

  it("collapses a confirmed synthetic Shielded withdrawal into the matching Core Unshield payout", () => {
    const coreUnshield: TxRow = { ...core("core-unshield", 2000), txType: "platformTransfer", category: "platform", amount: 99_999_810, address: "XunshieldAddr", label: "Unshield" };
    const synthetic = shieldedRow(shield("w1", { kind: "withdrawal", direction: "out", credits: "100000000000", counterparty: "XunshieldAddr", status: "confirmed", createdAt: 2000 }));
    expect(ids(mergeActivity([coreUnshield], false, [synthetic]))).toEqual(["core-unshield"]);
    // Still shows the synthetic row when Core payout has not arrived yet or withdrawal is not confirmed.
    expect(ids(mergeActivity([], false, [synthetic]))).toEqual(["shielded:withdrawal:w1"]);
    const pending = shieldedRow(shield("w2", { kind: "withdrawal", direction: "out", credits: "100000000000", counterparty: "XunshieldAddr", status: "pending", createdAt: 2001 }));
    expect(ids(mergeActivity([coreUnshield], false, [pending]))).toEqual(["shielded:withdrawal:w2", "core-unshield"]);
  });

  it("collapses confirmed Platform moveToCore and small Unshield withdrawals without letting an older payout hide a newer move", () => {
    const corePayout: TxRow = { ...core("core-move", 3000), txType: "platformTransfer", category: "platform", amount: 50_000_000, address: "XreuseAddr", label: null };
    const platformMove = platformRow(act("m1", { kind: "moveToCore", state: "done", to: "XreuseAddr", expectedDuffs: 50_000_000, credits: "50000000000", at: 2990 }));
    expect(ids(mergeActivity([corePayout], false, [platformMove]))).toEqual(["core-move"]);

    const newerMove = platformRow(act("m2", { kind: "moveToCore", state: "done", to: "XreuseAddr", expectedDuffs: 50_000_000, credits: "50000000000", at: 3200 }));
    expect(ids(mergeActivity([corePayout], false, [newerMove, platformMove]))).toEqual(["platform:moveToCore:m2", "core-move"]);
    const filtered = activityList([corePayout], false, [newerMove, platformMove], { dateFrom: 3000 });
    expect(ids(filtered.extraShown)).toEqual(["platform:moveToCore:m2"]);
    expect(ids(filtered.rows)).toEqual(["platform:moveToCore:m2", "core-move"]);

    // Small Unshield where the carved fee exceeds 10% (1,190 -> 1,000 duffs) still collapses.
    const smallCore: TxRow = { ...core("core-small", 4000), txType: "platformTransfer", category: "platform", amount: 1_000, address: "XsmallAddr", label: "Unshield" };
    const smallSynth = shieldedRow(shield("w-small", { kind: "withdrawal", direction: "out", credits: "1190000", counterparty: "XsmallAddr", status: "confirmed", createdAt: 3995 }));
    expect(ids(mergeActivity([smallCore], false, [smallSynth]))).toEqual(["core-small"]);
  });

  it("lists a confirmed add from Core once, as its asset lock (#1718)", () => {
    const lock = (txid: string, timestamp: number, amount: number): TxRow => ({ ...core(txid, timestamp), txType: "assetLock", category: "platform", amount, purpose: { kind: "shield" } });
    const add = (id: string, credits: string, createdAt: number, status: ShieldedActivity["status"] = "confirmed") =>
      shieldedRow(shield(id, { kind: "shieldFromCore", direction: "selfTransfer", credits, status, createdAt }));
    // 2.00000263 locked; 1.9983586 added after the pool and Core fees.
    const paired = mergeActivity([{ ...lock("lock-2", 5000, -200_000_263), fee: 263 }], false, [add("a2", "199835860000", 5010)]);
    expect(ids(paired)).toEqual(["lock-2"]);
    // Its row shows what reached Shielded, unsigned; unpaired, what it locked (the amount less its fee).
    const fmt = (duffs: number, signed: boolean) => `${signed && duffs > 0 ? "+" : ""}${duffs}`;
    expect(rowFigure(paired[0], fmt)).toEqual({ text: "199835860", duffs: 199_835_860, below: false });
    expect(rowFigure({ ...lock("lock-3", 5000, -200_000_263), fee: 263 }, fmt)).toEqual({ text: "200000000", duffs: 200_000_000, below: false });
    // Two adds, each paired with its own lock by time.
    const twoLocks = [lock("lock-b", 9000, -30_000_263), lock("lock-a", 5000, -30_000_263)];
    expect(ids(mergeActivity(twoLocks, false, [add("b", "29835860000", 9005), add("a", "29835860000", 5005)]))).toEqual(["lock-b", "lock-a"]);
    // Not yet confirmed, an amount the lock can't hold, and a lock for a username stay as they are.
    expect(ids(mergeActivity([lock("lock-p", 5000, -200_000_263)], false, [add("p", "199835860000", 5010, "pending")]))).toEqual(["shielded:shieldFromCore:p", "lock-p"]);
    expect(ids(mergeActivity([lock("lock-s", 5000, -100_000_263)], false, [add("s", "199835860000", 5010)]))).toEqual(["shielded:shieldFromCore:s", "lock-s"]);
    // An add with no time (a restored wallet's first scan) pairs after the timed ones, so it can't take their locks.
    const untimed = shieldedRow(shield("n", { kind: "shieldFromCore", direction: "selfTransfer", credits: "29835860000", status: "confirmed", createdAt: null }));
    expect(ids(mergeActivity([lock("lock-t", 9000, -30_000_263)], false, [untimed, add("t", "29835860000", 9005)]))).toEqual(["shielded:shieldFromCore:n", "lock-t"]);
    const username: TxRow = { ...lock("lock-u", 5000, -200_000_263), purpose: { kind: "usernameRegistration", username: "a" } };
    expect(ids(mergeActivity([username], false, [add("u", "199835860000", 5010)]))).toEqual(["shielded:shieldFromCore:u", "lock-u"]);
  });

  it("pairs each Shield with the add Shielded links to it first, so its row and its details show the same figure (amount and time only for an unlinked add)", () => {
    const lock = (txid: string, timestamp: number, amount: number): TxRow => ({ ...core(txid, timestamp), txType: "assetLock", category: "platform", amount, fee: 263, purpose: { kind: "shield" } });
    const linked = (id: string, credits: string, createdAt: number, coreTxid: string) =>
      shieldedRow(shield(id, { kind: "shieldFromCore", direction: "selfTransfer", credits, status: "confirmed", createdAt, coreTxid }));
    // Two shields within 0.01 of each other in one window; each add was recorded nearer the other's lock.
    const locks = [lock("lock-b", 5100, -200_500_263), lock("lock-a", 5000, -200_000_263)];
    const adds = [linked("a", "199835860000", 5110, "lock-a"), linked("b", "199900000000", 5005, "lock-b")];
    const fmt = (duffs: number, signed: boolean) => `${signed && duffs > 0 ? "+" : ""}${duffs}`;
    const rows = mergeActivity(locks, false, adds);
    expect(ids(rows)).toEqual(["lock-b", "lock-a"]);
    expect(rows.map((row) => rowFigure(row, fmt).duffs)).toEqual([199_900_000, 199_835_860]);
    expect(shieldArrived(locks[0], adds)).toBe(199_900_000);
    expect(shieldArrived(locks[1], adds)).toBe(199_835_860);
    // An add linked to a lock not listed pairs with no other lock.
    expect(ids(mergeActivity([locks[1]], false, [linked("c", "199835860000", 5005, "lock-elsewhere")]))).toEqual(["shielded:shieldFromCore:c", "lock-a"]);
  });
});

describe("findSourceRecord", () => {
  const platform = [act("pa-1"), act("pm-1", { kind: "moveToCore", state: "failed", mayLand: true, address: null, to: "yCore" })];
  const shielded = [shield("sh-1"), shield("sh-2", { kind: "sent", direction: "out", memo: null })];

  it("finds the record a row was made from, with that row", () => {
    const found = findSourceRecord(shieldedRow(shielded[0]).txid, platform, shielded);
    expect(found?.source).toBe("shielded");
    expect(found?.record).toBe(shielded[0]);
    expect(found?.row).toEqual(shieldedRow(shielded[0]));
    expect(findSourceRecord("platform:incoming:pa-1", platform, shielded)?.record).toBe(platform[0]);
  });

  it("keeps a move whose state changed while its details are open", () => {
    expect(findSourceRecord("platform:moveToCore:pm-1:mayland", platform, shielded)?.record).toBe(platform[1]);
    const replaced = [act("pm-1", { kind: "moveToCore", state: "replaced", address: null })];
    expect(findSourceRecord("platform:moveToCore:pm-1:mayland", replaced, shielded)?.record).toBe(replaced[0]);
  });

  it("keeps a refused Shielded spend whose hold ended while its details are open", () => {
    const held = [shield("sh-3", { kind: "sent", direction: "out", status: "pending", refusal: "held" })];
    const txid = shieldedRow(held[0]).txid;
    expect(txid).toBe("shielded:sent:sh-3:mayland");
    expect(findSourceRecord(txid, platform, held)?.record).toBe(held[0]);
    const released = [{ ...held[0], status: "failed" as const, refusal: "released" as const }];
    expect(findSourceRecord(txid, platform, released)?.record).toBe(released[0]);
  });

  it("finds nothing for a Core txid, another source, or a record the read no longer has", () => {
    expect(findSourceRecord("ab".repeat(32), platform, shielded)).toBeNull();
    expect(findSourceRecord("shielded:received:pa-1", platform, shielded)).toBeNull();
    expect(findSourceRecord("shielded:received:sh-9", platform, shielded)).toBeNull();
    expect(findSourceRecord("platform:incoming:pa-1", undefined, shielded)).toBeNull();
  });
});

describe("a rescanned Shielded round trip (issue 283)", () => {
  const lock: TxRow = { ...core("lock1", 900, -20_000_263), txType: "assetLock", category: "sent" };
  const unlock: TxRow = { ...core("unlock1", 1200, 19_609_190), txType: "platformTransfer", category: "received", address: "yUnshield" };
  it("keeps the exact Core debit, not the provisional or outgoing copy of a Shielded payment", () => {
    const payment: TxRow = { ...lock, purpose: { kind: "shieldPayment", activityId: "payment" } };
    const other = shieldedRow(shield("unrelated", { kind: "sent", direction: "out" }));
    for (const kind of ["shieldFromCore", "sent"] as const) {
      const copy = shieldedRow(shield("payment", { kind, direction: kind === "sent" ? "out" : "in" }));
      const merged = mergeActivity([payment], false, [other, copy]);
      expect(merged).toHaveLength(2);
      expect(merged).toContain(other);
      expect(merged).toContain(payment);
      expect(txTitle(payment)).toBe("Sent to Shielded");
    }
  });
  const history = [
    shield("w1", { kind: "withdrawal", direction: "out", credits: "19609190000", feeCredits: "226670000", counterparty: "yUnshield", createdAt: 1200, coreTxid: "unlock1" }),
    shield("s1", { kind: "shieldFromCore", credits: "19835860000", createdAt: 900, coreTxid: "lock1" }),
  ];

  it("reads the Core legs as the device that made them did", () => {
    const [shown, unlocked, other] = withShieldedLegs([lock, unlock, core("pay1", 100)], history);
    expect(shown.purpose).toEqual({ kind: "shield" });
    expect(txTitle(shown)).toBe(TxTitle.shield);
    expect(decorateActivityRow(shown, new Map())).toEqual({});
    expect(unlocked.purpose).toEqual({ kind: "fromShielded" });
    expect(txTitle(unlocked)).toBe("Unshield");
    expect(detailWhat(unlocked)).toBe("Unshield");
    expect(decorateActivityRow(unlocked, new Map())).toEqual({});
    expect(other).toEqual(core("pay1", 100));
  });

  it("keeps what the wallet already says of a row", () => {
    const labeled = { ...unlock, label: "Rent" };
    const named: TxRow = { ...lock, purpose: { kind: "usernameRegistration", username: "alice" } };
    const [shownLabeled, shownNamed] = withShieldedLegs([labeled, named], history);
    expect(shownLabeled).toEqual({ ...labeled, purpose: { kind: "fromShielded" } });
    expect(txTitle(shownLabeled)).toBe("Rent");
    expect(shownNamed).toEqual(named);
  });

  it("reads a lock Shielded status lists as not applied yet as the shield, before the engine marks it (iOS I2)", () => {
    const [shown] = withShieldedLegs([lock], undefined, [{ txid: "lock1" }]);
    expect(txTitle(shown)).toBe(TxTitle.shield);
    expect(defaultTaxClass(shown)).toBe("transferOut");
    // A lock no record names yet says where the money went, in plain words.
    expect(txTitle(withShieldedLegs([lock], undefined, [])[0])).toBe("Top Up");
  });

  it("leaves Core rows as they are without a rescanned leg", () => {
    const rows = [lock, unlock];
    expect(withShieldedLegs(rows, undefined)).toBe(rows);
    expect(withShieldedLegs(rows, history.map(({ coreTxid: _, ...a }) => a))).toBe(rows);
  });
});

describe("a Dash wallet payment to someone else's Shielded address with no kept link (issue 2551)", () => {
  const lock: TxRow = { ...core("lock1", 900, -20_000_263), txType: "assetLock", category: "sent", fee: 263 };
  // Shielded's history ties its row to the lock from the chain alone (the engine's `paid_from_core`).
  const paid = shield("pay1", { kind: "sent", direction: "out", credits: "19835860000", counterparty: "tdash1zxyz", memo: null, createdAt: null, coreTxid: "lock1", paidFromCore: true });
  const send = shield("send1", { kind: "sent", direction: "out", credits: "19835860000", counterparty: "tdash1zxyz", memo: null, createdAt: 1200 });
  const listed = (row: TxRow, records: ShieldedActivity[]) => mergeActivity(withShieldedLegs([row], records), false, records.map((a) => shieldedRow(a)));
  const reads = (records: ShieldedActivity[]) => ({ shielded: { data: records, isPending: false }, status: { data: null, isPending: false }, names: { data: new Map(), isPending: false } });

  // As the engine sends them: a payment it names is not an own move, a lock it names a Shield is.
  const journal: TxRow = { ...lock, purpose: { kind: "shieldPayment", activityId: null }, ownMove: false };
  const restored: TxRow = { ...lock, purpose: { kind: "shield" }, ownMove: true };

  it("lists it once, as the Dash wallet's payment, after a failed link or a stop before its mark", () => {
    const rows = listed(journal, [paid]);
    expect(rows.map((r) => r.txid)).toEqual(["lock1"]);
    expect(rows[0].purpose).toEqual({ kind: "shieldPayment", activityId: "pay1" });
    expect(txTitle(rows[0])).toBe("Sent to Shielded");
  });

  it("lists it once on a restored wallet, whose lock the engine names a Shield by its funding account alone", () => {
    for (const row of [restored, lock]) {
      const rows = listed(row, [paid]);
      expect(rows.map((r) => r.txid)).toEqual(["lock1"]);
      expect(rows[0].purpose).toEqual({ kind: "shieldPayment", activityId: "pay1" });
      expect(txTitle(rows[0])).toBe("Sent to Shielded");
    }
    expect(detailRow(restored, reads([paid])).row?.purpose).toEqual({ kind: "shieldPayment", activityId: "pay1" });
    expect(detailRow(restored, reads([paid])).settling).toBe(false);
  });

  it("is a Transfer out, never Internal, as a payment the engine names is", () => {
    for (const row of [journal, restored]) {
      const [shown] = listed(row, [paid]);
      expect(taxClassOf(shown, undefined)).toBe("transferOut");
      expect(shown.ownMove).toBe(false);
      expect(taxClassOf(detailRow(row, reads([paid])).row!, undefined)).toBe("transferOut");
    }
    // An own Shield Shielded's history ties no payment to stays Internal.
    expect(taxClassOf(withShieldedLegs([restored], [])[0], undefined)).toBe("internal");
  });

  it("names the username a tied payment paid on its one Core row, never the address", () => {
    const contact = { identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF", username: "alice-23", displayName: null, avatarUrl: null };
    const toUser = { ...paid, contact };
    for (const row of [journal, restored]) {
      const rows = listed(row, [toUser]);
      expect(rows.map((r) => r.txid)).toEqual(["lock1"]);
      expect(rows[0]).toMatchObject({ purpose: { kind: "shieldPayment", activityId: "pay1" }, ownMove: false, counterparty: contact, address: null });
      expect(txTitle(rows[0], true)).toBe("@alice-23");
      expect(JSON.stringify(rows[0])).not.toContain("tdash1zxyz");
      expect(detailRow(row, reads([toUser])).row?.counterparty).toEqual(contact);
    }
    // A pending payment's username, when the record names none.
    const [pendingTied] = withShieldedLegs([restored], [paid], [{ txid: "lock1", recipient: "tdash1zxyz", recipientUser: contact }]);
    expect(pendingTied.counterparty).toEqual(contact);
    // A counterparty the engine named stays.
    const named = { identity: "other", username: "bob", displayName: null, avatarUrl: null };
    expect(withShieldedLegs([{ ...restored, counterparty: named }], [toUser])[0].counterparty).toEqual(named);
  });

  it("holds a restored lock's details name until Shielded's history answers", () => {
    const waiting = { ...reads([]), shielded: { data: undefined, isPending: true } };
    expect(detailRow(restored, waiting)).toEqual({ row: restored, settling: true });
    expect(detailRow(journal, waiting).settling).toBe(false);
  });

  it("is not Shielded's own: the Shielded list leaves it out", () => {
    const records = [paid, send];
    expect(ownShieldedRows(records, records.map((a) => shieldedRow(a))).map((r) => r.txid)).toEqual(["shielded:sent:send1"]);
  });

  it("leaves both rows when nothing ties the payment to one lock", () => {
    const ambiguous = { ...paid, coreTxid: undefined, paidFromCore: undefined };
    const rows = listed(journal, [ambiguous]);
    expect(rows.map((r) => r.txid)).toEqual(["shielded:sent:pay1", "lock1"]);
    expect(rows[1].purpose).toEqual({ kind: "shieldPayment", activityId: null });
    expect(withShieldedLegs([restored], [ambiguous])[0]).toBe(restored);
  });

  it("keeps a Shielded send to the same address and amount as Shielded's own row", () => {
    const rows = listed(restored, [paid, send]);
    expect(rows.map((r) => r.txid)).toEqual(["shielded:sent:send1", "lock1"]);
    expect(txTitle(rows[0])).not.toBe("Sent to Shielded");
  });

  it("never renames a lock the engine named for something else or linked already", () => {
    const named: TxRow = { ...lock, purpose: { kind: "usernameRegistration", username: "alice" } };
    const linked: TxRow = { ...lock, purpose: { kind: "shieldPayment", activityId: "kept" } };
    expect(withShieldedLegs([named, linked], [paid])).toEqual([named, linked]);
    expect(detailRow(named, reads([paid])).row).toBe(named);
  });
});

describe("bounded undated Shielded rows", () => {
  it("carries notBefore and notAfter onto the ActivityRow and merges chronologically", () => {
    const after24 = shieldedRow(shield("s-after", { kind: "sent", direction: "out", createdAt: null, notBefore: 3000 }));
    const between = shieldedRow(shield("s-mid", { kind: "sent", direction: "out", createdAt: null, notBefore: 1000, notAfter: 3000 }));
    const before1 = shieldedRow(shield("s-before", { kind: "received", direction: "in", createdAt: null, notAfter: 1000 }));
    expect(after24).toMatchObject({ timestamp: null, notBefore: 3000 });
    expect(between).toMatchObject({ timestamp: null, notBefore: 1000, notAfter: 3000 });
    expect(before1).toMatchObject({ timestamp: null, notAfter: 1000 });

    const merged = mergeActivity([core("c3", 3000), core("c1", 1000)], false, [before1, after24, between]);
    expect(ids(merged)).toEqual(["shielded:sent:s-after", "c3", "shielded:sent:s-mid", "c1", "shielded:received:s-before"]);
  });

  it("holds bounded rows behind an unloaded page boundary when more Core pages exist", () => {
    const olderAfter = shieldedRow(shield("s-old", { kind: "sent", direction: "out", createdAt: null, notBefore: 1000 }));
    const newerAfter = shieldedRow(shield("s-new", { kind: "sent", direction: "out", createdAt: null, notBefore: 3000 }));
    const merged = mergeActivity([core("c4", 4000), core("c3", 3000)], true, [olderAfter, newerAfter]);
    expect(ids(merged)).toEqual(["c4", "shielded:sent:s-new", "c3"]);
  });

  it("admits a multi-day bounded row whose notAfter lands on the loaded Core page even when its midpoint is older", () => {
    const oct1 = Math.floor(new Date(2026, 9, 1, 12, 0).getTime() / 1000);
    const oct20 = Math.floor(new Date(2026, 9, 20, 12, 0).getTime() / 1000);
    const oct31 = Math.floor(new Date(2026, 9, 31, 12, 0).getTime() / 1000);
    const windowed = shieldedRow(shield("s-oct", { kind: "sent", direction: "out", createdAt: null, notBefore: oct1, notAfter: oct31 }));
    const merged = mergeActivity([core("c31", oct31), core("c20", oct20)], true, [windowed]);
    expect(ids(merged)).toEqual(["c31", "shielded:sent:s-oct", "c20"]);
  });

  it("keeps fully bracketed undated rows inside a matching date filter and drops open bounds", () => {
    const openAfter = shieldedRow(shield("a", { kind: "sent", direction: "out", createdAt: null, notBefore: 1500 }));
    const inside = shieldedRow(shield("b", { kind: "sent", direction: "out", createdAt: null, notBefore: 1200, notAfter: 1800 }));
    const straddling = shieldedRow(shield("c", { kind: "sent", direction: "out", createdAt: null, notBefore: 900, notAfter: 1800 }));
    expect(ids(filterExtra([openAfter, inside, straddling], { dateFrom: 1000, dateTo: 2000 }))).toEqual(["shielded:sent:b"]);
    expect(ids(filterExtra([openAfter, inside, straddling], {}))).toEqual(["shielded:sent:a", "shielded:sent:b", "shielded:sent:c"]);
  });

  it("shows the bound caption in SourceDetailSheet for an undated bounded Shielded row", () => {
    const network: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };
    const record = shield("b1", { kind: "sent", direction: "out", createdAt: null, notBefore: 1_795_536_000, counterparty: "tdash1zxyz" });
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    client.setQueryData(keys.platformActivity("w1"), []);
    client.setQueryData(keys.shieldedHistory("w1"), [record]);
    const html = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client },
        createElement(BackendContext.Provider, { value: { locale: "en-US" } as Backend }, createElement(SourceDetailSheet, { walletId: "w1", txid: shieldedRow(record).txid, network })),
      ),
    );
    expect(html).toContain('data-testid="source-detail-when">After ');
  });
});

describe("a scan-rebuilt residual (a move's change, only a time range)", () => {
  it("reads as Shielded change", () => {
    const residual = { id: "r1", kind: "spend", direction: "selfTransfer", credits: "97382900000", feeCredits: null, counterparty: null, memo: null, blockHeight: null, status: "confirmed", createdAt: null, notBefore: 1_760_000_000, notAfter: 1_760_086_400 } as const;
    expect(sourceRowTitle(shieldedRow(residual))).toBe(SourceRowText.shieldedChange);
    // Dated by this device's clock, it is the same change.
    expect(sourceRowTitle(shieldedRow({ ...residual, createdAt: 1_760_000_000, notBefore: undefined, notAfter: undefined }))).toBe(SourceRowText.shieldedChange);
  });
});

describe("a Shielded spend a scan found that moved only change", () => {
  const spend = { id: "s1", kind: "spend", direction: "out", credits: "0", feeCredits: null, counterparty: null, memo: null, blockHeight: null, status: "confirmed", createdAt: null, notBefore: 1_760_000_000, notAfter: 1_760_200_000 } as const;
  it("says its amount is not known, never 0.00", () => {
    const row = shieldedRow(spend);
    expect(row.amountUnknown).toBe(true);
    expect(sourceRowTitle(row)).toBe(SourceRowText.shieldedPaid);
    expect(decorateActivityRow(row, new Map())).toMatchObject({ note: SourceRowText.amountUnknown, hideAmount: true });
  });
  it("with a fee known, or a principal, it shows that amount", () => {
    expect(shieldedRow({ ...spend, feeCredits: "2000000000" }).amountUnknown).toBeUndefined();
    expect(shieldedRow({ ...spend, credits: "5000000" }).amountUnknown).toBeUndefined();
  });
});

describe("Shielded change in a list", () => {
  it("shows no sign, as the other own moves", () => {
    const residual = { id: "r2", kind: "spend", direction: "selfTransfer", credits: "97382900000", feeCredits: null, counterparty: null, memo: null, blockHeight: null, status: "confirmed", createdAt: null, notBefore: 1_760_000_000, notAfter: 1_760_086_400 } as const;
    const row = shieldedRow(residual);
    expect(shownAmount(row.amount, row.txType).signed).toBe(false);
  });
});

describe("a move out of Shielded of several transitions in the whole Activity list", () => {
  const move = (to: "core" | "platform") =>
    moveView({ id: "m1", to, address: to === "core" ? "yOwn" : "tdash1own", credits: "749000000000", feeCredits: "800000", movedCredits: "749000000000", transitions: 2, doneTransitions: 2, state: "done", createdAt: 1000, steps: ["599000000000", "150000000000"], activities: ["a", "b"] });
  const leg = (id: string, credits: string, fee: string, at: number, to: "core" | "platform") =>
    shield(id, { kind: to === "core" ? "withdrawal" : "unshield", direction: "selfTransfer", credits, feeCredits: fee, counterparty: to === "core" ? null : "tdash1own", memo: null, createdAt: at, ...(to === "core" ? { coreTxid: `payout-${id}` } : {}) });
  const payout = (id: string, duffs: number, at: number): TxRow => ({ ...core(`payout-${id}`, at, duffs), txType: "platformTransfer", category: "platform", address: "yOwn" });

  it("to the Dash wallet: one row once both payouts landed, with the move's amount and its fees summed", () => {
    const folded = withShieldedMoves([leg("b", "150000000000", "300000", 1100, "core"), leg("a", "599000000000", "500000", 1050, "core")], [move("core")]);
    const coreRows = withShieldedLegs([payout("b", 149_999_000, 1200), payout("a", 598_999_000, 1150), core("other", 900)], folded);
    const { rows } = activityList(withoutMovePayouts(coreRows, folded), false, folded.map((a) => shieldedRow(a)));
    expect(rows.map((r) => r.txid)).toEqual(["shielded:withdrawal:a", "other"]);
    // An internal move: its amount, no sign; the row's fee is the transitions' summed.
    expect(rows[0].amount).toBe(creditsToDuffs("749000000000"));
    expect(folded[0]).toMatchObject({ credits: "749000000000", feeCredits: "800000" });
  });

  it("to a Platform address: one row once both receipts landed", () => {
    const folded = withShieldedMoves([leg("b", "150000000000", "300000", 1100, "platform"), leg("a", "599000000000", "500000", 1050, "platform")], [move("platform")]);
    const receipts = moveLegRows(folded).receipts;
    const platform = [act("from-shielded-a", { kind: "fromShielded", credits: "599000000000", at: 1060 }), act("from-shielded-b", { kind: "fromShielded", credits: "150000000000", at: 1110 }), act("p-other")];
    const extra = [...platform.filter((a) => !receipts.has(a.id)).map((a, _, all) => platformRow(a, all)), ...folded.map((a) => shieldedRow(a))];
    const { rows } = activityList([core("other", 900)], false, extra);
    expect(rows.filter((r) => r.txid.includes("from-shielded") || r.txid.startsWith("shielded:"))).toHaveLength(1);
    expect(rows.map((r) => r.txid)).toContain("shielded:unshield:a");
  });
});

describe("an own lock shows one figure in every view and in its details", () => {
  const fmt = (duffs: number, signed: boolean) => `${signed && duffs > 0 ? "+" : ""}${duffs}`;
  const fund = (estimated = false) => platformRow(act("fund-lock", { kind: "fromCore", credits: "1980000000", at: 1200, estimated }));

  it("pairs an own Platform top-up the engine names with its exact credit, as a lock nothing names: one row, the credit and its estimate", () => {
    const named: TxRow = { ...core("lock", 1000, -2_000_000), txType: "assetLock", category: "platform", fee: 254, purpose: { kind: "platformTopUp" }, ownMove: true };
    expect(platformFundId(named)).toBe("fund-lock");
    const rows = mergeActivity([named], false, [fund(true)]);
    expect(ids(rows)).toEqual(["lock"]);
    expect(rowFigure(rows[0], fmt).text).toBe("≈ 1980000");
    expect(detailArrived(named, act("fund-lock", { kind: "fromCore", credits: "1980000000", estimated: true }), undefined)).toBe(1_980_000);
    // Another purpose, or a top-up that may fund someone else, keeps its own figure; its record stays apart.
    for (const other of [{ ...named, ownMove: false }, { ...named, purpose: { kind: "identityTopUp", identityIndex: null } } as TxRow]) {
      expect(platformFundId(other)).toBeNull();
      expect(ids(mergeActivity([other], false, [fund()]))).toEqual(["platform:fromCore:fund-lock", "lock"]);
    }
  });

  it("gives a Table or a search, which list no Platform or Shielded record, the figure the list shows", () => {
    const lock: TxRow = { ...core("lock", 1000, -2_000_000), txType: "assetLock", category: "platform", fee: 254 };
    const all = activityList([lock], false, [fund()]);
    const table = activityList([lock], false, [], undefined, { sources: [fund()] });
    expect(ids(table.rows)).toEqual(["lock"]);
    expect(table.extraShown).toEqual([]);
    expect(rowFigure(table.rows[0], fmt)).toEqual(rowFigure(all.rows[0], fmt));
    expect(rowFigure(table.rows[0], fmt)).toEqual({ text: "1980000", duffs: 1_980_000, below: false });
  });

  it("pairs two nearby Shields' unlinked adds as one set, so History and each details heading agree", () => {
    const lock = (txid: string, timestamp: number, amount: number): TxRow => ({ ...core(txid, timestamp), txType: "assetLock", category: "platform", amount, fee: 263, purpose: { kind: "shield" } });
    const add = (id: string, credits: string, createdAt: number) => shieldedRow(shield(id, { kind: "shieldFromCore", direction: "selfTransfer", credits, status: "confirmed", createdAt }));
    const locks = [lock("l2", 1010, -200_100_263), lock("l1", 1000, -200_000_263)];
    const adds = [add("a1", "199835860000", 1011), add("a2", "199935860000", 1020)];
    const listed = mergeActivity(locks, false, adds, locks);
    const shown = new Map(listed.map((row) => [row.txid, rowFigure(row, fmt).duffs]));
    for (const l of locks) expect(shieldArrived(l, adds, locks)).toBe(shown.get(l.txid));
    // A view that lists one of them pairs it as the whole list does.
    const one = activityList([locks[1]], false, [], undefined, { sources: adds, competing: locks });
    expect(rowFigure(one.rows[0], fmt).duffs).toBe(shown.get("l1"));
  });

  it("gives a Shield a rescan names the add it made, in its details as in History, not the amount it locked less its fee", () => {
    const lock: TxRow = { ...core("lock1", 900, -20_000_263), txType: "assetLock", category: "sent", fee: 263 };
    const legs = [shield("s1", { kind: "shieldFromCore", direction: "selfTransfer", credits: "19835860000", status: "confirmed", createdAt: 905, coreTxid: "lock1" })];
    const named = detailRow(lock, { shielded: { data: legs, isPending: false }, status: { data: null, isPending: false }, names: { data: new Map(), isPending: false } }).row;
    expect(named?.purpose).toEqual({ kind: "shield" });
    const listed = mergeActivity(withShieldedLegs([lock], legs), false, legs.map((a) => shieldedRow(a)));
    expect(rowFigure(listed[0], fmt).duffs).toBe(19_835_860);
    expect(detailArrived(named, undefined, legs)).toBe(19_835_860);
  });
});

describe("two Shields an add may come from pair alike in every view, and only once every Shield lock is read", () => {
  const fmt = (duffs: number, signed: boolean) => `${signed && duffs > 0 ? "+" : ""}${duffs}`;
  const lock = (txid: string, amount: number): TxRow => ({ ...core(txid, 1000), txType: "assetLock", category: "platform", amount, fee: 263, purpose: { kind: "shield" } });
  const leg = (id: string, credits: string, coreTxid?: string) => shield(id, { kind: "shieldFromCore", direction: "selfTransfer", credits, status: "confirmed", createdAt: 1005, ...(coreTxid ? { coreTxid } : {}) });
  const l2 = lock("l2", -200_100_263);
  const l1 = lock("l1", -200_000_263);
  const legs = [leg("a1", "199835860000"), leg("a2", "199935860000")];
  const figure = (row: ActivityRow | undefined) => (row ? (row.arrivalGap ?? rowFigure(row, fmt).duffs) : undefined);
  const READ = { platform: false, shielded: false, onTheWay: () => false, unnamed: () => false };
  const views = (locks: TxRow[], shown: ShieldedActivity[], competing: readonly TxRow[], pairUnlinked: boolean) => {
    const adds = shown.map((a) => shieldedRow(a));
    const arrived = detailArrived(l2, undefined, shown, competing, pairUnlinked);
    return {
      list: figure(mergeActivity(locks, false, adds, competing, pairUnlinked).find((r) => r.txid === "l2")),
      table: figure(activityList([l2], false, [], undefined, { sources: adds, competing, pairUnlinked }).rows[0]),
      filtered: figure(activityList([l2], false, adds, undefined, { competing, pairUnlinked }).rows.find((r) => r.txid === "l2")),
      details: arrivalGap({ ...l2, arrived }, READ) ?? lockArrived({ amount: l2.amount, fee: l2.fee, arrived }),
    };
  };

  it("breaks a tie in time on the add's and the lock's txids, whatever order a view lists them in", () => {
    for (const locks of [[l2, l1], [l1, l2]])
      for (const shown of [legs, [...legs].reverse()]) {
        const adds = shown.map((a) => shieldedRow(a));
        const paired = { list: 199_935_860, table: 199_935_860, filtered: 199_935_860, details: 199_935_860 };
        expect(views(locks, shown, locks, true)).toEqual(paired);
        expect(shieldArrived(l2, adds, locks)).toBe(199_935_860);
        expect(figure(mergeActivity(locks, false, adds, locks).find((r) => r.txid === "l1"))).toBe(199_835_860);
      }
  });

  it("while the other locks are not all read, gives an add no link names to no lock: each view says the amount isn't known", () => {
    const read = (rows: TxRow[], nextCursor: string | null = null) => ({ data: { rows, nextCursor, totalMatching: null }, isError: false });
    const named = (rows: TxRow[]) => rows;
    const nowhere = { list: "unknown", table: "unknown", filtered: "unknown", details: "unknown" };
    for (const set of [shieldLockSet(true, { isError: false }, named), shieldLockSet(true, { isError: true }, named), shieldLockSet(true, read([l2, l1], "next"), named)]) {
      expect(views([l2], legs, set.locks, set.pairUnlinked)).toEqual(nowhere);
      expect(views([l2, l1], legs, set.locks, set.pairUnlinked).list).toBe("unknown");
      // One add for each listed lock is not listed apart from it; the other, whose lock this view does not list, is.
      expect(ids(mergeActivity([l2, l1], false, legs.map((a) => shieldedRow(a)), set.locks, set.pairUnlinked))).toEqual(["l2", "l1"]);
      expect(ids(mergeActivity([l2], false, legs.map((a) => shieldedRow(a)), set.locks, set.pairUnlinked))).toEqual(["shielded:shieldFromCore:a2", "l2"]);
    }
    // An add no listed lock may have made is still listed.
    const far = [shield("sh-far", { kind: "shieldFromCore", direction: "selfTransfer", credits: "50000000000", status: "confirmed", createdAt: 1005 })];
    expect(ids(mergeActivity([l2], false, far.map((a) => shieldedRow(a)), [], false))).toEqual(["shielded:shieldFromCore:sh-far", "l2"]);
    // Once the read answers, every view shows the add the whole set pairs it with, together.
    const answered = shieldLockSet(true, read([l2, l1]), named);
    expect(views([l2], legs, answered.locks, answered.pairUnlinked)).toEqual({ list: 199_935_860, table: 199_935_860, filtered: 199_935_860, details: 199_935_860 });
    // An add that names its lock pairs with it whatever the read.
    const linked = [leg("a1", "199835860000", "l2"), leg("a2", "199935860000")];
    expect(views([l2], linked, [], false)).toEqual({ list: 199_835_860, table: 199_835_860, filtered: 199_835_860, details: 199_835_860 });
  });
});
