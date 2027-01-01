import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { TxStatusInfo } from "../api/generated/types";
import { abandonQuestion, actionProblem, confirmationDetail, headingAmount, phoneStatus, RawTransactionRow, statusText } from "./TxDetailSheet";
import { summary, WALLET_A } from "../onboarding/testWorld";

const status = (over: Partial<TxStatusInfo> = {}): TxStatusInfo => ({
  kind: "confirmed",
  confirmations: 10,
  instantLocked: false,
  chainLocked: false,
  maturesIn: null,
  ...over,
});

describe("transaction detail status", () => {
  it("says confirmed or waiting, never a raw confirmation count", () => {
    expect(statusText(status({ kind: "unconfirmed", confirmations: 0 }))).toBe("Waiting for confirmation");
    expect(statusText(status({ kind: "unconfirmed", instantLocked: true, confirmations: 0 }))).toBe("InstantSend");
    expect(statusText(status({ kind: "confirming", confirmations: 3 }))).toBe("Confirmed");
    expect(statusText(status({ kind: "confirmed", confirmations: 6 }))).toBe("Confirmed");
    expect(statusText(status({ kind: "confirmed", confirmations: 7 }))).toBe("Confirmed");
    expect(statusText(status({ kind: "confirmed", confirmations: 1 }))).not.toContain("0/");
    expect(statusText(status({ kind: "unconfirmed" }))).not.toMatch(/unconfirmed/i);
  });

  it("an InstantSend-locked row that a block confirmed reads as confirmed", () => {
    expect(statusText(status({ kind: "confirmed", confirmations: 150, instantLocked: true }))).toBe("Confirmed");
    expect(statusText(status({ kind: "confirming", confirmations: 2, instantLocked: true }))).toBe("Confirmed");
    expect(statusText(status({ kind: "confirmed", confirmations: 1, chainLocked: true }))).toBe("Confirmed");
  });

  it("keeps the confirmation count for the folded details", () => {
    expect(confirmationDetail(status({ kind: "unconfirmed", confirmations: 0 }))).toBeNull();
    expect(confirmationDetail(status({ kind: "confirming", confirmations: 1 }))).toBe("1 confirmation");
    expect(confirmationDetail(status({ kind: "confirmed", confirmations: 6 }))).toBe("6 confirmations");
    expect(confirmationDetail(status({ kind: "immature", confirmations: 1, maturesIn: 99 }))).toBe("1 confirmation · Available in 99 more blocks");
    expect(confirmationDetail(status({ kind: "immature", confirmations: 40, maturesIn: null }))).toBe("40 confirmations");
    // No "0 confirmations", whatever the status says.
    expect(confirmationDetail(status({ kind: "confirming", confirmations: 0 }))).toBeNull();
    expect(confirmationDetail(status({ kind: "confirmed", confirmations: 0 }))).toBeNull();
    expect(confirmationDetail(status({ kind: "immature", confirmations: 0, maturesIn: 100 }))).toBe("Available in 100 more blocks");
  });

  it("keeps the problem states readable", () => {
    expect(statusText(status({ kind: "conflicted" }))).toBe("Conflicted");
    expect(statusText(status({ kind: "abandoned" }))).toBe("Abandoned");
    expect(statusText(status({ kind: "notAccepted" }))).toBe("Not accepted");
    expect(statusText(status({ kind: "immature", confirmations: 1, maturesIn: 99 }))).toBe("Maturing");
  });
});

describe("the heading's amount", () => {
  it("has no sign while the name is held, a lock's minus included, and its own sign after", () => {
    expect(headingAmount(-100_000_226, "assetLock", true)).toEqual({ duffs: 100_000_226, signed: false });
    expect(headingAmount(19_998_000, "platformTransfer", true)).toEqual({ duffs: 19_998_000, signed: false });
    expect(headingAmount(-100_000_226, "assetLock", false)).toEqual({ duffs: -100_000_226, signed: true });
    expect(headingAmount(19_998_000, "platformTransfer", false)).toEqual({ duffs: 19_998_000, signed: false });
  });
});

describe("the abandon confirmation", () => {
  const OUTGOING = "Abandon this transaction? It may still go through. Before paying again, make sure it can no longer confirm, or you could pay twice.";
  const INCOMING = "Abandon this transaction? It stops counting toward your balance. If it confirms anyway, it counts again.";
  const UNKNOWN_INPUTS =
    "Abandon this transaction? If it confirms anyway, it counts again. If you sent this payment, make sure it can no longer confirm before paying again, or you could pay twice.";

  it("warns about paying twice when the wallet spent inputs", () => {
    expect(abandonQuestion({ totalDebit: 50_000_226, inputsUnresolved: false })).toBe(OUTGOING);
    expect(abandonQuestion({ totalDebit: 50_000_226, inputsUnresolved: true })).toBe(OUTGOING);
  });

  it("treats a payment to yourself as outgoing: it nets only the fee but spends this wallet's coins", () => {
    // Inputs 1.00000226 DASH of ours, 1 DASH back to an address of ours: net -226, the fee.
    expect(abandonQuestion({ totalDebit: 100_000_226, inputsUnresolved: false })).toBe(OUTGOING);
  });

  it("uses the recipient's text when the wallet spent nothing and knows every input", () => {
    expect(abandonQuestion({ totalDebit: 0, inputsUnresolved: false })).toBe(INCOMING);
  });

  it("says a payment sent elsewhere could pay twice when an input's coin is unknown", () => {
    // Another installation's payment, its change to a receiving address and no sent mark here.
    expect(abandonQuestion({ totalDebit: 0, inputsUnresolved: true })).toBe(UNKNOWN_INPUTS);
  });

  it("takes the spending text when the debit is unknown", () => {
    expect(abandonQuestion({ totalDebit: null, inputsUnresolved: true })).toBe(OUTGOING);
  });
});

describe("a refused resend", () => {
  it.each(["no_peers", "spv_not_running", "send.route_refused"])("says that it couldn't send it again (%s)", (code) => {
    expect(actionProblem({ code, message: "engine text", data: null }, "resend")).toBe("Couldn't send the transaction again. Try again in a moment.");
  });
});

describe("a resend nobody can tell of", () => {
  it("says neither that it was sent nor that it wasn't", () => {
    expect(actionProblem({ code: "send.broadcast_unknown", message: "engine text", data: null }, "resend")).toBe("Couldn't confirm it was sent.");
  });
});

describe("a refused abandon", () => {
  const refused = (refusal: string, message: string) => ({ code: "tx_action_refused", message, data: { kind: "txAction", refusal } });

  it("gives a rescanFirst refusal's steps from the catalog, not the engine's text", () => {
    expect(actionProblem(refused("rescanFirst", "engine text"), "abandon")).toBe("Restart DashPay Desktop, run Rescan from the wallet's birth, then try Abandon again.");
  });

  it("says an Abandon refused while the wallet catches up after a fork can be tried once it has", () => {
    expect(actionProblem({ code: "rescan_in_progress", message: "a rescan is in progress", data: null }, "abandon")).toBe(
      "The wallet is catching up with the network. Try again once it has finished.",
    );
  });

  it("says why a Resend is refused while the wallet catches up", () => {
    expect(actionProblem({ code: "rescan_in_progress", message: "a rescan is in progress", data: null }, "resend")).toBe("The wallet is catching up with the network. Try again once it has finished.");
  });

  it("says why a payment locked before the update can't be abandoned, and that this ends, from the catalog", () => {
    expect(actionProblem(refused("lockAwaited", "engine text"), "abandon")).toBe(
      "The network has already accepted this payment, so it can't be abandoned. It will confirm by itself.",
    );
  });

  it("says why a payment with a locked or confirmed later payment can't be abandoned, from the catalog", () => {
    expect(actionProblem(refused("settledDescendant", "engine text"), "abandon")).toBe(
      "This can't be abandoned: a later transaction that depends on it has already confirmed.",
    );
  });

  it("says why a payment funding an unfinished Platform transfer can't be abandoned, from the catalog", () => {
    expect(actionProblem(refused("platformFunding", "engine text"), "abandon")).toBe(
      "This can't be abandoned: it pays for a Platform transfer, top-up or username that hasn't finished. DashPay Desktop keeps sending it until it does.",
    );
  });

  it("names Repair when Resend is refused for a transfer Platform takes no more", () => {
    expect(actionProblem(refused("platformFunding", "engine text"), "resend")).toBe(
      "Dash Platform no longer accepts this transfer, so the app won't send it. To get this Dash back, open Tools ▸ Repair.",
    );
  });

  it("names the update when Resend is refused under rules this version doesn't know", () => {
    expect(actionProblem(refused("platformRules", "engine text"), "resend")).toBe(
      "Dash Platform's rules changed. Nothing was sent. Update DashPay Desktop, then try again.",
    );
  });

  it("says why a payment its seller confirmed meanwhile wasn't abandoned, from the catalog", () => {
    expect(actionProblem(refused("withSeller", "engine text"), "abandon")).toBe("The merchant confirmed the payment.");
  });

  it("says that a later payment was made while an Abandon waited, from the catalog", () => {
    expect(actionProblem(refused("changed", "engine text"), "abandon")).toBe("Something changed since you reviewed this. Review it again.");
  });

  it("names the wallet whose saved transaction doesn't read, and what to do, from the catalog", () => {
    const unreadable = { ...refused("recordUnreadable", "engine text"), data: { kind: "txAction", refusal: "recordUnreadable", walletId: WALLET_A } };
    const savings = summary(WALLET_A, "Savings");
    expect(actionProblem(unreadable, "abandon", [savings, summary("b2".repeat(32), "Spending")])).toBe(
      "DashPay Desktop can't read one of the transaction records in Savings, so Abandon and Remove unconfirmed transactions are unavailable in every wallet until it's fixed. To fix it, you'll remove Savings and restore it from its recovery phrase. First make sure you have that phrase and your own copies of any masternode keys or shared-masternode standbys you added, because the phrase doesn't restore them. Then, in Settings ▸ Wallet, remove Savings and restore it with Add wallet and its phrase. Its coins come back once it syncs. Wait until it has finished syncing before you use Abandon or Remove unconfirmed transactions in any wallet.",
    );
    expect(actionProblem(unreadable, "abandon", [savings])).toBe(
      "DashPay Desktop can't read one of the transaction records in Savings, so Abandon and Remove unconfirmed transactions are unavailable until it's fixed. To fix it, you'll remove Savings and restore it from its recovery phrase. First make sure you have that phrase and your own copies of any masternode keys or shared-masternode standbys you added, because the phrase doesn't restore them. Then, in Settings ▸ Wallet: add another wallet (a new one is fine), remove Savings, and restore it with Add wallet and its phrase. Its coins come back once it syncs. Wait until it has finished syncing before you use Abandon or Remove unconfirmed transactions. You can remove the extra wallet afterwards.",
    );
  });

  it("never shows any other refusal's engine text", () => {
    expect(actionProblem(refused("instantLocked", "transaction action refused: InstantLocked"), "abandon")).toBe("This can't be done with this transaction now.");
  });
});

describe("a phone's status (A-55)", () => {
  const s = (over: Partial<TxStatusInfo>): TxStatusInfo => ({ kind: "confirmed", confirmations: 3, instantLocked: false, chainLocked: false, maturesIn: null, ...over }) as TxStatusInfo;
  it("says Pending while it waits and Confirmed once final, an InstantSend lock included", () => {
    expect(phoneStatus(s({ kind: "unconfirmed", confirmations: 0 }))).toEqual({ text: "Pending", tone: "progress" });
    expect(phoneStatus(s({ kind: "unconfirmed", confirmations: 0, instantLocked: true }))).toEqual({ text: "Confirmed", tone: "final" });
    expect(phoneStatus(s({ kind: "confirming" }))).toEqual({ text: "Confirmed", tone: "final" });
    expect(phoneStatus(s({ kind: "immature", maturesIn: 10 })).tone).toBe("progress");
    expect(phoneStatus(s({ kind: "conflicted" })).tone).toBe("problem");
  });
});

describe("raw transaction hex viewer (issue 452)", () => {
  const longHex = "0200000001" + "ab".repeat(60);
  const shortHex = "0200000001abcdef";

  it("shows a collapsed truncated preview by default and reveals the full rawHex when expanded", () => {
    const collapsed = renderToStaticMarkup(createElement(RawTransactionRow, { rawHex: longHex }));
    expect(collapsed).toContain(`${longHex.slice(0, 32)}…`);
    expect(collapsed).toContain('data-testid="tx-detail-raw-toggle"');
    expect(collapsed).toContain('aria-expanded="false"');
    expect(collapsed).not.toContain('data-testid="tx-detail-raw-full"');
    expect(collapsed).not.toContain(longHex);

    const expanded = renderToStaticMarkup(createElement(RawTransactionRow, { rawHex: longHex, defaultExpanded: true }));
    expect(expanded).toContain('aria-expanded="true"');
    expect(expanded).toContain('data-testid="tx-detail-raw-full"');
    expect(expanded).toContain(longHex);
  });

  it("omits the toggle when rawHex fits within 32 characters", () => {
    const html = renderToStaticMarkup(createElement(RawTransactionRow, { rawHex: shortHex }));
    expect(html).toContain(shortHex);
    expect(html).not.toContain('data-testid="tx-detail-raw-toggle"');
  });
});
