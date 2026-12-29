import { describe, expect, it } from "vitest";
import type { AppError, MnWithdrawalQuote } from "../api/generated/types";
import { destinationNote, payoutUnconfirmedRefusal, withdrawalRequest, withdrawDestinationText, withdrawUnverifiedText, type WithdrawDestination } from "./withdraw";

const err = (code: AppError["code"]): AppError => ({ code, message: code, data: null });
const UNVERIFIED = "DashPay Desktop can't check this masternode's details yet. Try again in a few minutes.";
const fixed: WithdrawDestination = { kind: "fixed", address: "yPay8vK2Lw2dCsWHrPJeS4tYGmEGQnWm4c" };
const checking = (reason: Extract<WithdrawDestination, { kind: "checking" }>["reason"]): WithdrawDestination => ({ kind: "checking", reason });

describe("reviewing a reward withdrawal", () => {
  const quote: MnWithdrawalQuote = {
    proTxHash: "de".repeat(32), claimableCredits: "9007199254741000", minCredits: "2000000", feeCredits: "11000",
    expectedDuffs: 9007199253741, open: null, ownerDestination: fixed, payoutDestination: fixed,
    ownerKey: { source: { kind: "attached_owner" }, identityKeyId: 0 }, payoutKey: { source: { kind: "attached_payout" }, identityKeyId: 1 },
  };

  it("keeps the exact cap, never an editable destination, for a fixed owner payout and blocks known P2SH", () => {
    expect(withdrawalRequest(quote, "owner", quote.claimableCredits, "ignored")).toEqual({
      proTxHash: quote.proTxHash, credits: quote.claimableCredits, feeCredits: quote.feeCredits,
      target: { key: "owner", reviewedAddress: fixed.address },
    });
    expect(withdrawalRequest({ ...quote, ownerDestination: checking("owner_payout_p2sh") }, "owner", "2000000", "")).toBeNull();
    expect(withdrawalRequest({ ...quote, ownerDestination: checking("unknown_protocol") }, "owner", "2000000", "")).toBeNull();
  });

  it("requires a held payout key, verified quote, recipient and in-range amount", () => {
    const payout = (patch: Partial<MnWithdrawalQuote>, credits = "2000000", to = " other ") => withdrawalRequest({ ...quote, ...patch }, "payout", credits, to);
    expect(payout({ payoutKey: null })).toBeNull();
    expect(payout({ payoutDestination: checking("unverified") })).toBeNull();
    expect(payout({}, "2000000", " ")).toBeNull();
    expect(payout({}, "1999999")).toBeNull();
    expect(payout({}, "9007199254741001")).toBeNull();
    expect(payout({})?.target).toEqual({ key: "payout", destination: "other", reviewedKey: quote.payoutKey });
  });
});

describe("the evonode withdrawal over unverified data (H-09)", () => {
  it("shows the address once fixed, Checking… while it is not", () => {
    expect(withdrawDestinationText(fixed)).toBe(fixed.address);
    expect(withdrawDestinationText(checking("unverified"))).toBe("Checking…");
    expect(withdrawDestinationText(checking("spv_unsynced"))).toBe("Checking…");
  });

  it("says the masternode's details can't be checked yet under an unverified destination only", () => {
    expect(destinationNote(checking("unverified"))).toBe(UNVERIFIED);
    expect(destinationNote(checking("platform_behind"))).toBeNull();
    expect(destinationNote(fixed)).toBeNull();
    expect(destinationNote(null)).toBeNull();
  });

  it("maps withdrawal_unverified, and destination_checking whose destination is unverified", () => {
    expect(withdrawUnverifiedText(err("masternodes.withdrawal_unverified"))).toBe(UNVERIFIED);
    expect(withdrawUnverifiedText(err("masternodes.withdrawal_destination_checking"), checking("unverified"))).toBe(UNVERIFIED);
    expect(withdrawUnverifiedText(err("masternodes.withdrawal_destination_checking"), checking("payout_change_pending"))).toBeNull();
    expect(withdrawUnverifiedText(err("masternodes.withdrawal_destination_checking"), checking("payout_change_unconfirmed"))).toBeNull();
    expect(withdrawUnverifiedText(err("masternodes.withdrawal_destination_checking"))).toBeNull();
    expect(withdrawUnverifiedText(err("platform.context_unavailable"))).toBeNull();
  });
});

describe("the evonode withdrawal held by an unconfirmed payout change", () => {
  const LINE = "A payout change hasn't confirmed yet. You can withdraw once it does, so rewards go to the new address.";
  const WAIT = "This evonode's payout is changing. Withdraw once the change confirms, so rewards go to the new address.";
  const ABANDON =
    "If the change will never confirm, abandon it in Activity and withdraw then. Don't abandon one that may still confirm, or rewards can go to the old address.";

  it("says under the destination that the change hasn't confirmed", () => {
    expect(destinationNote(checking("payout_change_unconfirmed"))).toBe(LINE);
    expect(destinationNote(checking("payout_change_pending"))).toBeNull();
  });

  it("says under the destination that an abandoned payout change holds withdrawals (P16)", () => {
    expect(destinationNote(checking("payout_change_abandoned"))).toBe(
      "An abandoned payout change may still confirm, so withdrawals wait. Send one of its coins to yourself to end the wait.",
    );
  });

  it("refuses with waiting first, then when abandoning is safe", () => {
    const e = err("masternodes.withdrawal_destination_checking");
    expect(payoutUnconfirmedRefusal(e, checking("payout_change_unconfirmed"))).toEqual([WAIT, ABANDON]);
    expect(payoutUnconfirmedRefusal(e, checking("payout_change_pending"))).toBeNull();
    expect(payoutUnconfirmedRefusal(e, fixed)).toBeNull();
    expect(payoutUnconfirmedRefusal(e)).toBeNull();
    expect(payoutUnconfirmedRefusal(err("masternodes.withdrawal_unverified"), checking("payout_change_unconfirmed"))).toBeNull();
  });
});

describe("the owner-key withdrawal of an evonode whose payout is P2SH", () => {
  it("explains why the owner key is blocked and what to do", () => {
    const note = destinationNote(checking("owner_payout_p2sh"));
    expect(note).toContain("registered payout address is a P2SH address");
    expect(note).toContain("Your rewards are safe on Platform.");
    expect(note).toContain("Change the registered payout address to a regular Dash address first");
    expect(payoutUnconfirmedRefusal(err("masternodes.withdrawal_destination_checking"), checking("owner_payout_p2sh"))).toBeNull();
  });
});

describe("the owner-key withdrawal on a Platform newer than the app", () => {
  it("asks for an update", () => {
    expect(destinationNote(checking("unknown_protocol"))).toBe("Update DashPay Desktop to withdraw with the owner key. This version can't tell which address Platform will pay.");
  });
});
