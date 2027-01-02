// Pay ▸ the two-step payment's words and model: what each state says, how a refusal reads, the
// step-2 grant's room, and that the flow runs one call at a time.

import { describe, expect, it, vi } from "vitest";
import type { SendRouteView } from "../../api/generated/types";
import { fakeVault } from "../../tools/testApi";
import { appError } from "../../onboarding/testWorld";
import { routeOpen } from "../../api/pending";
import { autoRefusalText, finishCap, refusalAdds, refusesFigures, routeErrorText, routeProgress, routeText, routeWaitsForSync, SendRouteFlow, type SendRouteApi } from "./sendRouteFlow";

const view = (state: SendRouteView["state"], source: SendRouteView["source"] = "platform"): SendRouteView => ({
  id: "r1",
  source,
  recipient: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf",
  amountDuffs: 25_000_000,
  step1Credits: "25001500000",
  step1FeeCredits: "1500000",
  step1ExpectedDuffs: 25_001_000,
  step2FeeDuffs: 1_000,
  ownAddress: "yOwn",
  createdAt: 0,
  state,
  arrivedDuffs: 0,
  step1Known: true,
  cancelWaits: false,
  acceptEarlier: [],
  auto: { kind: "off" },
});
const amount = (d: number) => `${d / 1e8} tDASH`;
const refused = (reason: string) => appError("send.route_refused", { kind: "reason", reason });

describe("a refusal of the figures", () => {
  it("is one of the total or the Dash wallet's coins; not of the network, the sync, another payment or another balance", () => {
    const changed = (reason: string) => appError("send.route_refused", { kind: "reason", reason });
    const codes = ["platform.grant_invalid", "platform.grant_exceeded", "send.grant_invalid", "send.grant_exceeded", "shielded.coins_changed", "shielded.funding_insufficient", "shielded.coins_locked", "shielded.too_many_inputs", "shielded.earlier_step"] as const;
    for (const e of [...codes.map((c) => appError(c)), changed("changed")]) expect(refusesFigures(e), e.code).toBe(true);
    const others = ["platform.unavailable", "platform.timeout", "platform.feature_off", "platform.broadcast_unknown", "platform.lease_revoked", "platform.sync_not_ready", "shielded.not_synced", "shielded.shield_pending", "shielded.move_running", "shielded.spend_pending", "platform.insufficient_credits", "shielded.insufficient_funds", "shielded.too_many_notes", "vault.locked", "internal"] as const;
    for (const e of [...others.map((c) => appError(c)), changed("open"), new Error("lost"), null, undefined]) expect(refusesFigures(e), JSON.stringify(e)).toBe(false);
  });
});

describe("two-step payment words", () => {
  it("says that the sync stopped while the first step is on its way, or may be", () => {
    const off = (v: SendRouteView) => routeText(v, amount, true, "stopped");
    const shows = "Not paid yet. The Dash for this payment may be on its way to your Dash wallet. If it is, it shows once the sync runs, and the payment goes on by itself or when you choose Resume. To start the sync again, restart the app.";
    const moving = view({ kind: "moving" }, "shielded");
    expect(off(moving)).toBe(shows);
    expect(off({ ...moving, auto: { kind: "armed" } })).toBe(shows);
    expect(off({ ...moving, step1Known: false })).toBe(shows);
    expect(routeProgress({ ...moving, auto: { kind: "armed" } }, { credits: String, duffs: String, chain: "Dash", unit: "tDASH" } as never, "stopped")).toEqual({ kind: "stopped", text: shows, resume: false, ended: false });
    // The Dash is there, and the payment would go by itself: not without the sync either.
    const armed = { ...view({ kind: "ready" }, "shielded"), arrivedDuffs: 25_001_000, auto: { kind: "armed" } as const };
    const there = "Not paid yet. The Dash for this payment is in your Dash wallet. The payment goes on by itself once the sync runs, or when you choose Resume. To start the sync again, restart the app.";
    expect(off(armed)).toBe(there);
    expect(routeText(armed, amount, true, "onHold")).toBe(there.replace("To start the sync again, restart the app.", "To sync again, connect to Wi-Fi, or choose Download now on Home."));
    expect(routeProgress(armed, { credits: String, duffs: String, chain: "Dash", unit: "tDASH" } as never, "stopped")).toEqual({ kind: "stopped", text: there, resume: false, ended: false });
    expect([moving, armed, { ...armed, auto: { kind: "off" } as const }, view({ kind: "sent", txid: "ab" })].map(routeWaitsForSync)).toEqual([true, true, false, false]);
    // Waiting for the user, or over: the sync has no say.
    for (const state of [{ kind: "ready" }, { kind: "sent", txid: "ab" }, { kind: "notMoved" }] as const)
      expect(off({ ...view(state), arrivedDuffs: 25_001_000 })).toBe(routeText({ ...view(state), arrivedDuffs: 25_001_000 }, amount));
  });

  it("says each state, and that a cancel keeps moved funds in the Dash wallet", () => {
    expect(routeText(view({ kind: "moving" }), amount)).toBe("Payment pending. This can take a few minutes.");
    expect(routeText({ ...view({ kind: "ready" }), arrivedDuffs: 25_001_000 }, amount)).toBe("Resume this payment to send it to the recipient.");
    expect(routeText(view({ kind: "sent", txid: "ab" }), amount)).toBe("Payment sent.");
    expect(routeText(view({ kind: "notMoved" }), amount)).toBe("Payment failed. Nothing was sent.");
    expect(routeText(view({ kind: "cancelled", moved: true }), amount)).toBe("Payment cancelled. Any funds already withdrawn stay in your Dash wallet.");
    expect(routeText(view({ kind: "cancelled", moved: false }), amount)).toBe("Cancelled. Nothing was moved or sent.");
  });

  it("says the funds are in the Dash wallet only while enough of them is at the route's address", () => {
    const ready = (arrivedDuffs: number) => routeText({ ...view({ kind: "ready" }), arrivedDuffs }, amount);
    const short =
      "There are fewer funds available than expected. Resuming will use other funds in your Dash wallet to pay 0.25 tDASH.";
    // The amount and step 2's fee: enough; the amount alone too (a delivery a little under the
    // quote leaves only the fee to other coins).
    expect(ready(25_001_000)).toBe("Resume this payment to send it to the recipient.");
    expect(ready(25_000_000)).toBe("Resume this payment to send it to the recipient.");
    // Spent since they arrived, or arrived short: step 2 draws on other coins.
    expect(ready(24_999_999)).toBe(short);
    expect(ready(0)).toBe(short);
  });

  it("says only what is known of step 1 while its source can't be read or held no record", () => {
    const unknown = (state: SendRouteView["state"], arrivedDuffs = 0) => routeText({ ...view(state, "shielded"), step1Known: false, arrivedDuffs }, amount);
    expect(unknown({ kind: "cancelled", moved: true })).toBe("Payment cancelled. Any funds that arrive will stay in your Dash wallet.");
    expect(unknown({ kind: "cancelled", moved: false })).toBe("Payment cancelled. Check your Shielded balance for any withdrawals.");
    expect(unknown({ kind: "notMoved" })).toBe(
      "Nothing was sent to the recipient. Check your Shielded balance before trying again.",
    );
    // Coins at the route's address after all: they are in the Dash wallet.
    expect(unknown({ kind: "notMoved" }, 5_000)).toBe("Nothing was sent to the recipient. The funds are in your Dash wallet.");
    expect(routeText({ ...view({ kind: "notMoved" }), arrivedDuffs: 5_000 }, amount)).toBe("Nothing was sent to the recipient. The funds are in your Dash wallet.");
    // Known: the plain words.
    expect(routeText(view({ kind: "cancelled", moved: false }), amount)).toBe("Cancelled. Nothing was moved or sent.");
    expect(routeText(view({ kind: "notMoved" }), amount)).toBe("Payment failed. Nothing was sent.");
  });

  it("never says credits", () => {
    const states: SendRouteView["state"][] = [{ kind: "moving" }, { kind: "ready" }, { kind: "sent", txid: "ab" }, { kind: "notMoved" }, { kind: "cancelled", moved: true }, { kind: "cancelled", moved: false }];
    for (const s of states) {
      for (const v of [view(s), { ...view(s), step1Known: false }, { ...view(s), arrivedDuffs: 1 }]) expect(routeText(v, amount)).not.toMatch(/credit/i);
    }
  });

  const fmt = { credits: (credits: string) => credits, duffs: amount, chain: "test" as const, unit: "DASH" as const };

  it("reads each refusal", () => {
    expect(routeErrorText(refused("open"), "start", fmt)).toBe("Another payment is pending. Wait for it to finish or cancel it first.");
    expect(routeErrorText(refused("changed"), "start", fmt)).toBe("The fees changed. Check the amounts and start again.");
    expect(routeErrorText(refused("moving"), "finish", fmt)).toBe("Payment pending. This can take a few minutes.");
    expect(routeErrorText(refused("sent"), "cancel", fmt)).toBe("Payment sent.");
    expect(routeErrorText(refused("busy"), "cancel", fmt)).toBe("Not cancelled: another payment was still being sent. Try again.");
    expect(routeErrorText(refused("whatever"), "finish", fmt)).toBe("Payment unavailable. Try again in a moment.");
  });

  it("reads a start refused for an ordinary send reason in the Send screen's words", () => {
    expect(routeErrorText(appError("send.dust_amount"), "start", fmt)).toBe("The amount is too small to send: it is below the dust threshold.");
    expect(routeErrorText(appError("send.invalid_address"), "start", fmt)).toBe("The recipient address is not valid. Please recheck.");
    expect(routeErrorText(appError("shielded.shield_pending"), "start", fmt, "core")).toBe("An earlier move into Shielded is still pending.");
    expect(routeErrorText(appError("shielded.funding_insufficient", { kind: "duffs", needed: 200000000, available: 0 }), "start", fmt, "core")).toContain("2 tDASH");
  });

  it("reads a Resume that fails for an ordinary send reason in plain words, never as a code", () => {
    const short = "Add funds to your Dash wallet to resume this payment, or cancel it.";
    expect(routeErrorText(appError("send.amount_exceeds_balance", { kind: "duffs", needed: null, available: 10 }), "finish", fmt)).toBe(short);
    expect(routeErrorText(appError("send.amount_with_fee_exceeds_balance", { kind: "fee", fee: 1_000, available: 10 }), "finish", fmt)).toBe(short);
    expect(routeErrorText(appError("send.no_peers"), "finish", fmt)).toBe("No connection to the Dash network. The payment was not sent.");
    expect(routeErrorText(appError("send.vault_locked"), "finish", fmt)).toBe("The wallet is locked. Unlock it to send.");
    // A code with no words of its own, a bare error: still words.
    for (const e of [appError("send.something_new" as never), appError("internal" as never), new Error("boom")]) {
      const text = routeErrorText(e, "finish", fmt);
      expect(text).toBe("Payment failed. Try again or cancel the payment.");
    }
    for (const code of ["send.amount_exceeds_balance", "send.no_peers", "send.tx_too_large", "send.grant_exceeded", "send.something_new", "storage"]) {
      expect(routeErrorText(appError(code as never), "finish", fmt)).not.toMatch(/send\.|_|stopped with/);
    }
  });

  it("says step 2 sends on its own while it is armed, and Resume otherwise", () => {
    const armed = (state: SendRouteView["state"], arrivedDuffs = 25_001_000, encrypted = true) => routeText({ ...view(state), arrivedDuffs, auto: { kind: "armed" } }, amount, encrypted);
    expect(armed({ kind: "moving" }, 0)).toBe("Sending… This can take a few minutes.");
    // Still armed once ready: an encrypted wallet's signing window didn't cover it, so the next unlock sends it.
    expect(armed({ kind: "ready" })).toBe("Sending… Keep your wallet unlocked and connected.");
    expect(armed({ kind: "ready" }, 25_001_000, false)).toBe("Sending… Waiting for a network connection.");
    // Short of the amount: never sent on its own, Resume asks.
    expect(armed({ kind: "ready" }, 1_000)).toMatch(/^There are fewer funds available/);
    // After a restart (nothing armed before the unlock), or a wallet that asks every payment: Resume.
    expect(routeText({ ...view({ kind: "moving" }) }, amount)).toBe("Payment pending. This can take a few minutes.");
    expect(routeText({ ...view({ kind: "ready" }), arrivedDuffs: 25_001_000 }, amount)).toBe("Resume this payment to send it to the recipient.");
  });

  it("offers Resume instead of claiming a device unlock is sending an older payment", () => {
    const waiting = { ...view({ kind: "ready" }), auto: { kind: "awaitingPassphrase" } as const, arrivedDuffs: 25_001_000 };
    expect(routeText(waiting, amount)).toContain("Choose Resume to send now, or unlock with your wallet passphrase");
    expect(routeText({ ...waiting, state: { kind: "moving" } }, amount)).toMatch(/^Payment pending/);
    expect(routeText({ ...waiting, arrivedDuffs: 0 }, amount)).toMatch(/^There are fewer funds/);
  });

  it("gives a refused automatic step 2's reason in Resume's plain words, only while Resume is offered", () => {
    const refusedAuto = (state: SendRouteView["state"], code: string): SendRouteView => ({ ...view(state), auto: { kind: "refused", error: appError(code as never) } });
    expect(autoRefusalText(refusedAuto({ kind: "ready" }, "send.amount_with_fee_exceeds_balance"), fmt)).toBe(
      "Couldn't send automatically. Add funds to your Dash wallet to resume this payment, or cancel it.",
    );
    expect(autoRefusalText(refusedAuto({ kind: "ready" }, "send.no_peers"), fmt)).toBe("Couldn't send automatically. No connection to the Dash network. The payment was not sent.");
    expect(autoRefusalText(refusedAuto({ kind: "ready" }, "vault.credential_required"), fmt)).toBe("Couldn't send automatically. Enter your passphrase to resume this payment.");
    // Not said to be to this address: the wallet may not know whom it was to.
    const said = "An earlier payment may still go through. Review this payment again before sending.";
    expect(routeErrorText(appError("shielded.earlier_open"), "finish", fmt)).toBe(said);
    expect(autoRefusalText(refusedAuto({ kind: "ready" }, "shielded.earlier_open"), fmt)).toBe(`Couldn't send automatically. ${said}`);
    expect(autoRefusalText(refusedAuto({ kind: "sent", txid: "a" }, "send.no_peers"), fmt)).toBeNull();
    expect(autoRefusalText({ ...view({ kind: "ready" }), auto: { kind: "armed" } }, fmt)).toBeNull();
  });

  it("shows the sheet that sent a payment sending until it is paid, and stops where the user is needed", () => {
    const armed = (state: SendRouteView["state"], arrivedDuffs = 25_001_000): SendRouteView => ({ ...view(state), arrivedDuffs, auto: { kind: "armed" } });
    expect(routeProgress(armed({ kind: "moving" }, 0), fmt)).toEqual({ kind: "sending" });
    expect(routeProgress(armed({ kind: "ready" }), fmt)).toEqual({ kind: "sending" });
    expect(routeProgress(view({ kind: "sent", txid: "a" }), fmt)).toEqual({ kind: "sent" });
    // Short of the amount: the card's words, never a spinner, and Resume is not the sheet's to offer while armed.
    expect(routeProgress(armed({ kind: "ready" }, 1_000), fmt)).toEqual({ kind: "stopped", text: expect.stringMatching(/^There are fewer funds available/), resume: false, ended: false });
    // Ready with nothing sending it: Resume is offered where its words name it.
    expect(routeProgress({ ...view({ kind: "ready" }), arrivedDuffs: 25_001_000 }, fmt)).toEqual({ kind: "stopped", text: "Resume this payment to send it to the recipient.", resume: true, ended: false });
    expect(routeProgress({ ...armed({ kind: "ready" }), auto: { kind: "awaitingPassphrase" } }, fmt)).toEqual({ kind: "stopped", text: expect.stringContaining("Choose Resume to send now"), resume: true, ended: false });
    expect(routeProgress({ ...armed({ kind: "ready" }), auto: { kind: "refused", error: appError("send.no_peers" as never) } }, fmt)).toEqual({
      kind: "stopped",
      text: "Couldn't send automatically. No connection to the Dash network. The payment was not sent.",
      resume: true,
      ended: false,
    });
    // Still moving after a lock took its authorization: it waits, with nothing to resume yet.
    expect(routeProgress(view({ kind: "moving" }), fmt)).toEqual({ kind: "stopped", text: "Payment pending. This can take a few minutes.", resume: false, ended: false });
    // Handed over: sending until the answer, then sent, or that nobody can tell.
    expect(routeProgress(view({ kind: "sending", txid: "a" }), fmt)).toEqual({ kind: "sending" });
    const unknown = { kind: "stopped", text: expect.stringMatching(/^This payment may have been sent\./), ended: false, unknown: true };
    expect(routeProgress(view({ kind: "unknown", txid: "a", held: true }), fmt)).toEqual({ ...unknown, resume: true });
    expect(routeProgress(view({ kind: "unknown", txid: "a", held: false }), fmt)).toEqual({ ...unknown, resume: false });
    // Ended unpaid.
    expect(routeProgress(view({ kind: "notMoved" }), fmt)).toEqual({ kind: "stopped", text: "Payment failed. Nothing was sent.", resume: false, ended: true });
    expect(routeProgress(view({ kind: "cancelled", moved: true }), fmt)).toMatchObject({ kind: "stopped", resume: false, ended: true });
  });

  it("says what the chosen coins lack when the Dash wallet pays a Shielded address from them", () => {
    const short = appError("shielded.funding_insufficient", { kind: "duffs", needed: 77_203_000, available: 77_193_247 });
    const held = appError("shielded.coins_locked");
    expect(routeErrorText(short, "start", fmt, "core", true)).toBe("Your selected coins hold 0.77193247 tDASH. This payment takes 0.77203 tDASH with the fee.");
    expect(routeErrorText(held, "start", fmt, "core", true)).toBe("A selected coin can't pay a Shielded address. Choose confirmed coins that aren't locked, mixed or in use.");
    // With no coins chosen the wallet's own words stand.
    expect(routeErrorText(short, "start", fmt, "core")).toBe("Not enough Dash in your wallet: 0.77203 tDASH needed with the fee, 0.77193247 tDASH available.");
    expect(routeErrorText(held, "start", fmt, "core")).toBe("A coin of 1,000 or 4,000 tDASH is set aside for a payment or a masternode. Try again once that is finished.");
  });

  it("is open while moving or ready only", () => {
    expect([routeOpen(view({ kind: "moving" })), routeOpen(view({ kind: "ready" })), routeOpen(view({ kind: "sent", txid: "a" })), routeOpen(view({ kind: "cancelled", moved: true }))]).toEqual([true, true, false, false]);
  });

  it("grants step 2 the confirmed amount and room for its fee, never the moved total", () => {
    expect(finishCap(view({ kind: "ready" }))).toBe(25_000_000 + 10_000);
    expect(finishCap({ amountDuffs: 1_000, step2FeeDuffs: 5_000 })).toBe(1_000 + 50_000);
  });
});

describe("SendRouteFlow", () => {
  const recipient = "tdash1z...";
  const toUser = { walletId: "wallet", identity: "alice", username: "alice", kind: "shielded" as const, address: recipient };
  const coreQuote = { source: "core" as const, recipient, amountDuffs: 1000, totalDuffs: 2000, paymentPlan: "ab".repeat(32), grant: { maxDuffs: 2000, maxCredits: "0" }, coins: null };
  const settled = { active: true, held: "0", unresolvedSpends: [], unrecordedSpends: [], pendingShields: [] };
  const fmt = { credits: (credits: string) => credits, duffs: (d: number) => String(d), chain: "test" as const, unit: "DASH" as const };

  it("pays a username's Shielded address from the Dash wallet once the address is read again", async () => {
    const { api } = fakeVault({ encrypted: false });
    const order: string[] = [];
    const dashpayTipAddresses = vi.fn(async () => (order.push("read"), { revision: "1", core: null, platform: null, shielded: recipient }));
    const shieldedStatus = vi.fn(async () => (order.push("status"), settled));
    const shieldPayment = vi.fn(async () => (order.push("pay"), { txid: "cd".repeat(32), state: { kind: "applied", balance: "0" } }));
    const flow = new SendRouteFlow({ ...api, dashpayTipAddresses, shieldedStatus, shieldPayment } as unknown as SendRouteApi, "wallet");
    expect(await flow.start(coreQuote, false, toUser)).toMatchObject({ txid: "cd".repeat(32) });
    expect(dashpayTipAddresses).toHaveBeenCalledWith("wallet", "alice", "alice");
    expect(order).toEqual(["read", "pay"]);
    // The engine keeps who the payment pays beside its lock, so a payment that does not finish at once still names them.
    expect(shieldPayment).toHaveBeenCalledWith("wallet", recipient, 1000, expect.any(String), null, { identity: "alice", username: "alice", dash: null }, []);
  });

  it("knows of no earlier payment where the records can't be read", () => {
    const refused = { code: "shielded.earlier_unchecked", message: "refused", data: { kind: "txid", txid: "0".repeat(64) } };
    for (const call of ["start", "finish"] as const) expect(routeErrorText(refused, call, fmt, "core")).toBe("The app can't check right now whether an earlier payment may still go through, so this one wasn't sent. Review it again before sending.");
  });

  it("names the earlier payments the user was warned of, and says why the engine refused one", async () => {
    for (const [code, text] of [
      ["earlier_open", "An earlier payment may still go through. Review this payment again before sending."],
      ["earlier_unconfirmed", "The app can't tell if an earlier payment arrived. Review this payment again before sending."],
      ["earlier_arrived", "Your earlier payment arrived after all, so this one wasn't sent."],
      ["earlier_unchecked", "Couldn't check the earlier payment just now. Try again."],
    ]) {
      const { api, calls } = fakeVault({ encrypted: false });
      const shieldPayment = vi.fn().mockRejectedValue({ code: `shielded.${code}`, message: "refused", data: { kind: "txid", txid: "ef".repeat(32) } });
      const flow = new SendRouteFlow({ ...api, shieldPayment } as unknown as SendRouteApi, "wallet");
      expect(await flow.start(coreQuote, false, undefined, ["ef".repeat(32)])).toBeNull();
      expect(shieldPayment).toHaveBeenCalledWith("wallet", recipient, 1000, expect.any(String), null, null, ["ef".repeat(32)]);
      expect(routeErrorText(flow.error?.error, "start", fmt, "core")).toBe(text);
      expect(calls.revoked, "the approval is given back").toHaveLength(1);
    }
  });

  it("does not pay a username whose Shielded address changed, was withdrawn or cannot be read", async () => {
    for (const published of [{ shielded: "tdash1zother" }, { shielded: null }, null]) {
      const { api } = fakeVault({ encrypted: false });
      const dashpayTipAddresses = published === null ? vi.fn().mockRejectedValue(new Error("offline")) : vi.fn().mockResolvedValue({ revision: "2", core: null, platform: null, ...published });
      const shieldPayment = vi.fn();
      const flow = new SendRouteFlow({ ...api, dashpayTipAddresses, shieldPayment } as unknown as SendRouteApi, "wallet");
      expect(await flow.start(coreQuote, false, toUser)).toBeNull();
      expect(flow.error?.call).toBe("start");
      expect(shieldPayment).not.toHaveBeenCalled();
    }
  });

  it("does not pay a username at an address other than the one its review was opened for", async () => {
    const { api } = fakeVault({ encrypted: false });
    const dashpayTipAddresses = vi.fn().mockResolvedValue({ revision: "1", core: null, platform: null, shielded: "tdash1zother" });
    const shieldPayment = vi.fn();
    const flow = new SendRouteFlow({ ...api, dashpayTipAddresses, shieldPayment } as unknown as SendRouteApi, "wallet");
    expect(await flow.start(coreQuote, false, { ...toUser, address: "tdash1zother" })).toBeNull();
    expect(shieldPayment).not.toHaveBeenCalled();
  });

  it("refuses a username on a two-step route before any authorization", async () => {
    const { api, calls } = fakeVault({ encrypted: false });
    const sendRouteStart = vi.fn();
    const dashpayTipAddresses = vi.fn();
    const flow = new SendRouteFlow({ ...api, dashpayTipAddresses, sendRouteStart } as unknown as SendRouteApi, "wallet");
    const quote = { source: "platform" as const, recipient: "yCore", amountDuffs: 1000, totalDuffs: 2000, step1Credits: "1", step2FeeDuffs: 1, grant: { maxDuffs: 0, maxCredits: "5" } };
    expect(await flow.start(quote as never, false, { ...toUser, kind: "core", address: "yCore" })).toBeNull();
    expect(flow.error?.call).toBe("start");
    expect(sendRouteStart).not.toHaveBeenCalled();
    expect(dashpayTipAddresses).not.toHaveBeenCalled();
    expect(calls.revoked).toEqual([]);
  });

  it("pays a Shielded address from the coins the quote chose, or from any when it chose none", async () => {
    const coins = [{ txid: "ab".repeat(32), vout: 1 }];
    for (const chosen of [coins, null]) {
      const { api } = fakeVault({ encrypted: false });
      const shieldPayment = vi.fn().mockResolvedValue({ txid: "cd".repeat(32), state: { kind: "applied", balance: "0" } });
      const flow = new SendRouteFlow({ ...api, shieldPayment } as unknown as SendRouteApi, "wallet");
      await flow.start({ source: "core", recipient: "tdash1z...", amountDuffs: 1000, totalDuffs: 2000, paymentPlan: "ab".repeat(32), grant: { maxDuffs: 2000, maxCredits: "0" }, coins: chosen });
      expect(shieldPayment).toHaveBeenCalledWith("wallet", "tdash1z...", 1000, "grant-1", chosen, null, []);
    }
  });

  it("is not sent where an earlier step into Shielded refused it, and may have been where its own result is unknown", async () => {
    const quote = { source: "core", recipient: "tdash1z...", amountDuffs: 1000, totalDuffs: 2000, paymentPlan: "ab".repeat(32), grant: { maxDuffs: 2000, maxCredits: "0" }, coins: null } as const;
    const paid = async (e: unknown) => {
      const { api } = fakeVault({ encrypted: false });
      const flow = new SendRouteFlow({ ...api, shieldPayment: vi.fn().mockRejectedValue(e) } as unknown as SendRouteApi, "wallet");
      return [await flow.start(quote), flow.error?.error ?? null];
    };
    for (const sending of [false, true]) {
      const earlier = appError("shielded.earlier_step", { kind: "earlierStep", artifact: "shield/0/funding", sending });
      expect(await paid(earlier)).toEqual([null, earlier]);
    }
    for (const code of ["platform.broadcast_unknown", "platform.will_be_sent"] as const)
      expect(await paid(appError(code, { kind: "artifact", artifact: "shield/pay-1/funding" }))).toEqual(["unknown", null]);
  });

  it("does not offer a second payment when a Core to Shielded reply is lost", async () => {
    const { api, calls } = fakeVault({ encrypted: false });
    const shieldPayment = vi.fn().mockRejectedValue(new Error("connection lost"));
    const flow = new SendRouteFlow({ ...api, shieldPayment } as unknown as SendRouteApi, "wallet");
    const outcome = await flow.start({ source: "core", recipient: "tdash1z...", amountDuffs: 1000, totalDuffs: 2000, paymentPlan: "ab".repeat(32), grant: { maxDuffs: 2000, maxCredits: "0" }, coins: null });
    expect(outcome).toBe("unknown");
    expect(shieldPayment).toHaveBeenCalledTimes(1);
    expect(calls.revoked).toEqual(["grant-1"]);
  });

  it.each(["platform.grant_invalid", "send.grant_invalid"] as const)("an approval that ran out as Send was pressed says so, and the next press asks again and pays once: %s", async (code) => {
    const { api, calls } = fakeVault({ encrypted: true });
    api.paymentAuthentication.mockResolvedValueOnce(false);
    let set = 0;
    const authorizeSet = vi.fn(async (_purposes: unknown, _walletId: string, _credential: { kind: string }) => [{ id: `move-${++set}` }, { id: `pay-${set}` }]);
    const paid: string[][] = [];
    const sendRouteStart = vi.fn(async (...args: unknown[]) => {
      if (sendRouteStart.mock.calls.length === 1) throw appError(code);
      paid.push([args[5] as string, args[6] as string]);
      return { ...view({ kind: "moving" }, "shielded"), auto: { kind: "armed" as const } };
    });
    const flow = new SendRouteFlow({ ...api, authorizeSet, sendRouteStart } as unknown as SendRouteApi, "wallet");
    const quote = { source: "shielded" as const, recipient: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf", amountDuffs: 1000, step1Credits: "3000000", step1FeeCredits: "1000000", step1ExpectedDuffs: 2000, step2FeeDuffs: 1000, leftOverDuffs: 0, grant: { maxDuffs: 0, maxCredits: "3000000" } };
    expect(await flow.start(quote)).toBeNull();
    expect(routeErrorText(flow.error?.error, "start", { credits: String, duffs: String, chain: "test", unit: "DASH" })).toBe("The authorization expired. Send again.");
    expect([calls.revoked.toSorted(), flow.grants.pending]).toEqual([["move-1", "pay-1"], null]);
    const again = flow.start(quote);
    await vi.waitFor(() => expect(flow.grants.pending).not.toBeNull());
    expect(sendRouteStart).toHaveBeenCalledTimes(1);
    await flow.grants.submit("pw");
    expect(await again).toMatchObject({ id: "r1" });
    expect(paid).toEqual([["pay-2", "move-2"]]);
    expect(authorizeSet.mock.calls.map((c) => c[2].kind)).toEqual(["unencrypted", "passphrase"]);
  });

  it("says to try again where the Dash wallet pays, as a new review takes the place of Send", () => {
    const f = { credits: String, duffs: String, chain: "test" as const, unit: "DASH" as const };
    const says = (source: SendRouteView["source"] | "core") => routeErrorText(appError("platform.grant_invalid"), "start", f, source);
    expect(says("core")).toBe("The authorization expired. Try again.");
    for (const source of ["shielded", "platform"] as const) expect(says(source)).toBe("The authorization expired. Send again.");
  });

  it("reads as sending from its authorization to Start's answer, and notes the route its sheet watches", async () => {
    const { api } = fakeVault({ encrypted: false });
    let answer: (v: SendRouteView) => void = () => {};
    const sendRouteStart = vi.fn(() => new Promise<SendRouteView>((resolve) => { answer = resolve; }));
    const authorizeSet = vi.fn(async () => [{ id: "move" }, { id: "pay" }]);
    const flow = new SendRouteFlow({ ...api, authorizeSet, sendRouteStart } as unknown as SendRouteApi, "wallet");
    const changes = vi.fn();
    flow.subscribe(changes);
    const started = flow.start({ source: "shielded", recipient: "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf", amountDuffs: 1000, step1Credits: "3000000", step1FeeCredits: "1000000", step1ExpectedDuffs: 2000, step2FeeDuffs: 1000, leftOverDuffs: 0, grant: { maxDuffs: 0, maxCredits: "3000000" } });
    expect(flow.sending).toBe(false);
    await vi.waitFor(() => expect(sendRouteStart).toHaveBeenCalledTimes(1));
    expect([flow.busy, flow.sending]).toEqual(["start", true]);
    answer({ ...view({ kind: "moving" }), auto: { kind: "armed" } });
    expect((await started as SendRouteView).id).toBe("r1");
    expect([flow.busy, flow.sending]).toEqual([null, false]);

    changes.mockClear();
    flow.watch("r1");
    flow.watch("r1");
    expect([flow.watched, changes.mock.calls.length]).toEqual(["r1", 1]);
    flow.watch(null);
    expect(flow.watched).toBeNull();
  });

  describe("Resume where another payment stands before it", () => {
    const earlier = (txid: string) => ({ txid, duffs: 1, to: "y", arrived: false, from: "dash", unsure: false, unread: false });
    const card = view({ kind: "ready" });
    const resumed = (read: SendRouteView[] | Error, standing: ReturnType<typeof earlier>[][]) => {
      const { api, calls } = fakeVault({ encrypted: false });
      const order: string[] = [];
      const abandonedPayments = vi.fn(async () => (order.push("earlier"), standing.length > 1 ? standing.shift()! : standing[0]));
      const sendRoutes = vi.fn(async () => {
        order.push("read");
        if (read instanceof Error) throw read;
        return read;
      });
      const sendRouteFinish = vi.fn(async () => (order.push("pay"), view({ kind: "sent", txid: "a" })));
      const flow = new SendRouteFlow({ ...api, abandonedPayments, sendRoutes, sendRouteFinish } as unknown as SendRouteApi, "w");
      const lock = flow.host();
      return { flow, calls, order, sendRouteFinish, lock, sendRoutes, abandonedPayments };
    };

    it("reads it again before it asks, and pays what that read says", async () => {
      const fresh = { ...card, amountDuffs: 30_000_000, step2FeeDuffs: 200_000, acceptEarlier: ["aa"] };
      const { flow, calls, order, sendRouteFinish } = resumed([view({ kind: "moving" }), fresh].map((v, n) => ({ ...v, id: n ? "r1" : "r0" })), [[earlier("aa"), earlier("bb")]]);
      const done = flow.finish(card);
      expect(await flow.finish(card), "a second press").toBeNull();
      await vi.waitFor(() => expect(flow.asking).not.toBeNull());
      expect(order).toEqual(["earlier", "read", "earlier"]);
      expect([flow.asking!.view.amountDuffs, flow.asking!.warns.map((p) => p.txid), calls.authorize]).toEqual([30_000_000, ["bb"], []]);
      flow.asking!.answer(true);
      expect(await done).toMatchObject({ state: { kind: "sent" } });
      expect(calls.authorize[0].purpose).toMatchObject({ kind: "payment", maxDuffs: finishCap(fresh), to: { amountDuffs: 30_000_000 } });
      expect(sendRouteFinish).toHaveBeenCalledWith("w", "r1", expect.any(String), ["bb"]);
    });

    it("asks nothing and takes no approval where it goes by itself, was sent, was cancelled, is gone or can't be read", async () => {
      const armed = { ...card, auto: { kind: "armed" as const } };
      for (const read of [[armed], [view({ kind: "sent", txid: "a" })], [view({ kind: "unknown", txid: "a", held: true })], [view({ kind: "cancelled", moved: true })], [], appError("vault.locked") as never as Error]) {
        const { flow, calls, order } = resumed(Array.isArray(read) ? read : Object.assign(new Error(), read), [[earlier("bb")]]);
        expect(await flow.finish(card)).toBeNull();
        expect([flow.asking, calls.authorize, order]).toEqual([null, [], ["earlier", "read"]]);
        expect(flow.error?.call ?? null).toBe(Array.isArray(read) ? null : "finish");
      }
    });

    it("pays without the question once the other one has its answer", async () => {
      const { flow, order, sendRouteFinish } = resumed([card], [[earlier("bb")], []]);
      expect(await flow.finish(card)).toMatchObject({ state: { kind: "sent" } });
      expect(order).toEqual(["earlier", "read", "earlier", "pay"]);
      expect(sendRouteFinish).toHaveBeenCalledWith("w", "r1", expect.any(String), []);
    });

    it("asks nothing and pays nothing after a lock, also once it is unlocked", async () => {
      for (const at of ["sendRoutes", "abandonedPayments"] as const) {
        const { flow, calls, lock, ...api } = resumed([card], [[earlier("bb")]]);
        const during = api[at].getMockImplementation()!;
        let called = 0;
        api[at].mockImplementation((async () => {
          const answer = await during();
          // The second time the other payment is looked at is after the read.
          if (at === "sendRoutes" || ++called === 2) lock(), flow.host();
          return answer;
        }) as never);
        expect(await flow.finish(card), at).toBeNull();
        expect([flow.asking, calls.authorize], at).toEqual([null, []]);
      }
      const { flow, lock } = resumed([card], [[earlier("bb")]]);
      const done = flow.finish(card);
      await vi.waitFor(() => expect(flow.asking).not.toBeNull());
      lock();
      expect(await done).toBeNull();
      expect(flow.asking).toBeNull();
    });

    it("leaves one that came after that read to the engine", async () => {
      const { flow, sendRouteFinish } = resumed([card], [[earlier("bb")], [earlier("cc")]]);
      await flow.finish(card);
      expect(sendRouteFinish).toHaveBeenCalledWith("w", "r1", expect.any(String), []);
    });
  });

  it("resumes a payment without an answer by handing it over again, with no authorization", async () => {
    const unknown = view({ kind: "unknown", txid: "a", held: true });
    const sendRouteResume = vi.fn(async () => view({ kind: "sending", txid: "a" }));
    const authorize = vi.fn();
    const flow = new SendRouteFlow({ sendRouteResume, authorize } as unknown as SendRouteApi, "w");
    expect(await flow.resume(unknown)).toMatchObject({ state: { kind: "sending" } });
    expect([sendRouteResume.mock.calls, authorize.mock.calls.length]).toEqual([[["w", "r1"]], 0]);
    sendRouteResume.mockRejectedValueOnce(appError("no_peers" as never));
    expect(await flow.resume(unknown)).toBeNull();
    expect(routeErrorText(flow.error!.error, flow.error!.call, fmt)).toBe("Not connected to the Dash network. Try again once the wallet is online.");
  });

  it("forgets a paid route at once when idle, else when the running call ends, and keeps a refusal for its card", async () => {
    let answer: (v: SendRouteView) => void = () => {};
    const sendRouteDismiss = vi.fn(async () => null);
    const api = {
      sendRouteCancel: vi.fn(() => new Promise<SendRouteView>((resolve) => { answer = resolve; })),
      sendRouteDismiss,
    } as unknown as SendRouteApi;
    const flow = new SendRouteFlow(api, "w");
    const paid = view({ kind: "sent", txid: "a" });
    const after = vi.fn();
    // Idle: at once, hidden from the card meanwhile.
    flow.forgetWhenIdle(paid, after);
    expect(flow.forgetting).toBe("r1");
    await vi.waitFor(() => expect(after).toHaveBeenCalledTimes(1));
    expect([sendRouteDismiss.mock.calls.length, flow.forgetting, flow.error]).toEqual([1, null, null]);

    // A call still runs: nothing is asked of the engine until it ends.
    const running = flow.cancel({ ...view({ kind: "ready" }), id: "r2" });
    flow.forgetWhenIdle(paid, after);
    await Promise.resolve();
    expect([sendRouteDismiss.mock.calls.length, flow.forgetting]).toEqual([1, "r1"]);
    answer(view({ kind: "cancelled", moved: true }));
    await running;
    await vi.waitFor(() => expect(after).toHaveBeenCalledTimes(2));
    expect([sendRouteDismiss.mock.calls.length, flow.forgetting]).toEqual([2, null]);

    // Refused: the route comes back to its card with the reason.
    sendRouteDismiss.mockRejectedValueOnce(refused("open"));
    flow.forgetWhenIdle(paid, after);
    await vi.waitFor(() => expect(after).toHaveBeenCalledTimes(3));
    expect(flow.forgetting).toBeNull();
    expect(flow.error).toEqual({ id: "r1", call: "dismiss", error: refused("open") });
  });

  it("says of a refused call how the payment stood then only while it stands so", () => {
    const states: SendRouteView["state"][] = [{ kind: "moving" }, { kind: "ready" }, { kind: "sending", txid: "ab" }, { kind: "sent", txid: "ab" }, { kind: "unknown", txid: "ab", held: true }, { kind: "notMoved" }, { kind: "cancelled", moved: true }];
    const shown = (reason: string) => states.filter((state) => refusalAdds(view(state), refused(reason))).map((state) => state.kind);
    for (const stood of ["sent", "cancelled", "moving", "notMoved", "ready"]) expect(shown(stood), stood).toEqual([stood]);
    expect(shown("unsure")).toEqual(["unknown"]);
    for (const other of ["busy", "changed", "open"]) expect(shown(other), other).toEqual(states.map((state) => state.kind));
  });

  it("keeps why a Cancel was refused past other calls, and says so while it fits the payment", async () => {
    const sendRouteCancel = vi.fn();
    const api = { sendRouteCancel, sendRouteDismiss: vi.fn(async () => null), sendRouteResume: vi.fn(async () => view({ kind: "unknown", txid: "ab", held: true })) } as unknown as SendRouteApi;
    const flow = new SendRouteFlow(api, "w");
    const unknown = view({ kind: "unknown", txid: "ab", held: true });
    const other = { ...view({ kind: "notMoved" }), id: "r2" };
    for (const [error, says] of [[refused("sent"), false], [refused("busy"), true], [appError("spv_not_running"), true]] as const) {
      sendRouteCancel.mockRejectedValueOnce(error);
      await flow.cancel(unknown);
      expect(flow.refusalOf("r1")).toEqual({ id: "r1", call: "cancel", error });
      await flow.dismiss(other);
      expect(flow.refusalOf("r1")).toEqual({ call: "cancel", error });
      expect(refusalAdds(unknown, error)).toBe(says);
    }
    await flow.resume(unknown);
    expect(flow.refusalOf("r1")).toBeNull();
  });

  it("runs one call at a time and keeps a refusal for its route", async () => {
    let release: () => void = () => {};
    const api = {
      sendRouteCancel: vi.fn(() => new Promise((resolve) => { release = () => resolve(view({ kind: "cancelled", moved: true })); })),
      sendRouteDismiss: vi.fn(() => Promise.reject(refused("open"))),
    } as unknown as SendRouteApi;
    const flow = new SendRouteFlow(api, "w");
    const first = flow.cancel(view({ kind: "ready" }));
    expect(flow.busy).toBe("cancel");
    expect(await flow.dismiss(view({ kind: "ready" }))).toBeNull();
    expect(api.sendRouteDismiss).not.toHaveBeenCalled();
    release();
    expect((await first)?.state).toEqual({ kind: "cancelled", moved: true });
    expect(await flow.dismiss(view({ kind: "ready" }))).toBeNull();
    expect(flow.error).toEqual({ id: "r1", call: "dismiss", error: refused("open") });
    flow.clearError();
    expect(flow.error).toBeNull();
  });
});
