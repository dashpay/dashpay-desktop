// `dashpay://sign` unit tests: error copy mapping (code-only, never engine message),
// passphrase-always grant requirement, and SignFlow state transitions over the fixture IPC.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ERROR_CODES } from "../api/generated/commands";
import type { AppError, LockStatus } from "../api/generated/types";
import { IpcBackend } from "../api/tauri";
import { installFixture } from "../fixture/index";
import { FIXTURE_PASSPHRASE, FIXTURE_WALLET_ID, SECOND_WALLET_ID } from "../fixture/scenarios";
import { SIGN_HOST, SIGN_LINKS, SIGN_TX_ID, type SignOutcome } from "../fixture/sign";
import { needsPassphrase, PIN_ONLY } from "../tools/grant";
import { applyLink } from "../app/shellBridge";
import { ui } from "../app/ui";
import { SignFlow, hasReturnAnswer, resetSignFlows, signErrorText, signFlowFor, signWarningText } from "./sign";
import { identityShortfall } from "./topup";

const err = (code: AppError["code"], data: AppError["data"] = null, message = "raw engine text"): AppError => ({ code, message, data });

describe("signErrorText", () => {
  it("never leaks the engine's raw error message", () => {
    const codes: AppError["code"][] = [
      "sign.unsupported",
      "sign.invalid",
      "sign.stale",
      "sign.no_eligible_key",
      "sign.fee_too_high",
      "sign.answered",
      "sign.broadcast_failed",
      "sign.outcome_unknown",
      "sign.nothing_to_retry",
      "sign.rejected",
      "platform.restored",
      "platform.unavailable",
      "platform.timeout",
    ];
    for (const code of codes) {
      const text = signErrorText(err(code), "testnet");
      expect(text).not.toContain("raw engine text");
      expect(text.length).toBeGreaterThan(10);
    }
  });

  it("formats structured error data for network, unknown identity, wrong wallet, and credits", () => {
    expect(signErrorText(err("sign.network", { kind: "connectNetwork", requested: "mainnet" }), "testnet")).toContain("Mainnet");
    expect(signErrorText(err("sign.unknown_identity", { kind: "signUnknownIdentity", identity: "9UnknownIdnttyMk2Lq9XzDh11111111111111111111" }), "testnet")).toContain("isn't in any wallet");
    expect(
      signErrorText(
        err("sign.wrong_wallet", {
          kind: "signWrongWallet",
          walletId: SECOND_WALLET_ID,
          walletName: "Savings",
          identity: "7BobRecipntCntrctBm9xWb6n1111111111111111111",
          username: "savings_alice",
        }),
        "testnet",
      ),
    ).toContain("Savings");
    expect(signErrorText(err("sign.credits", { kind: "credits", needed: "1500000000", available: "500000000" }), "testnet")).toContain("Top up");
    // Only an outcome that isn't known is told so, never one Platform refused.
    const unclear = ERROR_CODES.filter((code) => signErrorText(err(code), "testnet").includes("can't tell"));
    expect(unclear).toEqual(["sign.broadcast_failed"]);
  });

  it("renders every warning kind with plain language", () => {
    expect(signWarningText("masterKey", 0)).toContain("MASTER");
    expect(signWarningText("feeIncrease", 15)).toContain("+15%");
    expect(signWarningText("movesFunds", 0)).toContain("spends, sells or gives away something of value");
    expect(signWarningText("partialDescription", 0)).toContain("decoded fields");
  });
});

describe("appSign grant policy", () => {
  const unlocked: LockStatus = {
    state: "unlocked",
    encrypted: true,
    quickUnlockEnrolled: true,
    failedAttempts: 0,
    retryAfterSecs: null,
    walletsWithSecrets: [FIXTURE_WALLET_ID],
  };

  it("requires explicit passphrase/PIN authentication even when unlocked and paymentAuth is off", () => {
    const purpose = { kind: "appSign" as const, identity: "id", transitionHash: "00".repeat(32), keyId: 3 };
    expect(needsPassphrase(purpose, unlocked, false)).toBe(true);
    expect(needsPassphrase(purpose, { ...unlocked, encrypted: false }, false)).toBe(false);
    expect(PIN_ONLY.has("appSign")).toBe(true);
  });
});

describe("SignFlow over fixture IPC", () => {
  let backend: IpcBackend;
  let fixture: ReturnType<typeof installFixture>;

  beforeEach(() => {
    vi.stubGlobal("window", globalThis);
    fixture = installFixture({ scenario: "dashpay-registered" });
    backend = new IpcBackend("fixture");
  });

  afterEach(() => {
    resetSignFlows();
    clearMocks();
    vi.unstubAllGlobals();
  });

  async function open(outcome: SignOutcome, returnsTo: string | null = SIGN_HOST, walletId = FIXTURE_WALLET_ID) {
    fixture.deliverLinks([{ kind: "appSign", linkId: SIGN_LINKS[outcome], returnsTo }]);
    await backend.takeLinks("testnet");
    let closed = false;
    const flow = new SignFlow(backend, walletId, SIGN_LINKS[outcome], returnsTo, () => {
      closed = true;
    });
    await flow.load();
    return { flow, isClosed: () => closed };
  }

  it("lets the user retry a signing request when the quorum key was unavailable", async () => {
    const read = vi.spyOn(backend, "appSignSheet").mockRejectedValueOnce(err("platform.context_unavailable"));
    const { flow } = await open("ok");
    expect(flow.canRetryLoad).toBe(true);
    await flow.load();
    expect([read.mock.calls.length, flow.phase, flow.canRetryLoad]).toEqual([2, "sheet", false]);
    expect(fixture.world.sign?.[SIGN_LINKS.ok]?.answer).toBeNull();
  });

  async function waitingFlow() {
    fixture.deliverLinks([{ kind: "appSign", linkId: SIGN_LINKS.ok, returnsTo: SIGN_HOST }]);
    await backend.takeLinks("testnet");
    const flow = new SignFlow(backend, FIXTURE_WALLET_ID, SIGN_LINKS.ok, SIGN_HOST, vi.fn());
    flow.setNetworkReady(false);
    return flow;
  }

  it("restarts a temporary read that began before the network became ready", async () => {
    const flow = await waitingFlow();
    let rejectFirst!: (e: unknown) => void;
    const read = vi.spyOn(backend, "appSignSheet").mockImplementationOnce(() => new Promise((_, reject) => { rejectFirst = reject; }));
    flow.ensureLoaded();
    flow.setNetworkReady(true);
    rejectFirst(err("platform.timeout"));
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
    expect([read.mock.calls.length, flow.canRetryLoad]).toEqual([2, false]);
  });

  it("offers Try again after one failed read when the network is ready", async () => {
    const flow = await waitingFlow();
    flow.setNetworkReady(true);
    const read = vi.spyOn(backend, "appSignSheet").mockRejectedValue(err("platform.timeout"));
    flow.ensureLoaded();
    await vi.waitFor(() => expect(flow.phase).toBe("refused"));
    expect([read.mock.calls.length, flow.canRetryLoad]).toEqual([1, true]);
  });

  it("does not read again while it waits, however often the sheet is drawn", async () => {
    const flow = await waitingFlow();
    const read = vi.spyOn(backend, "appSignSheet").mockRejectedValue(err("platform.timeout"));
    flow.ensureLoaded();
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    for (let i = 0; i < 3; i++) {
      flow.rebind(backend, FIXTURE_WALLET_ID, vi.fn());
      flow.ensureLoaded();
      flow.setNetworkReady(false);
      await Promise.resolve();
    }
    expect([read.mock.calls.length, flow.phase, flow.waitingForNetwork]).toEqual([1, "loading", true]);
  });

  it.each(["while the read runs", "while it waits"])("a lock %s ends in the request after the unlock", async (when) => {
    const flow = await waitingFlow();
    let rejectFirst!: (e: unknown) => void;
    const read = vi.spyOn(backend, "appSignSheet").mockImplementationOnce(() => new Promise((_, reject) => { rejectFirst = reject; }));
    flow.ensureLoaded();
    if (when === "while it waits") rejectFirst(err("platform.timeout"));
    await Promise.resolve();
    flow.pause();
    if (when === "while the read runs") rejectFirst(err("platform.timeout"));
    await new Promise((done) => setTimeout(done, 0));
    expect(read).toHaveBeenCalledTimes(1);
    flow.setNetworkReady(true);
    flow.ensureLoaded();
    flow.resume();
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
    expect(read).toHaveBeenCalledTimes(2);
  });

  it.each([
    ["during the lock", "run out"],
    ["during the lock", "still valid"],
    ["after the unlock", "run out"],
    ["after the unlock", "still valid"],
  ])("a read from before a lock that ends %s is done again: %s", async (ends, then) => {
    const stale = then === "run out";
    const flow = await waitingFlow();
    flow.setNetworkReady(true);
    const real = backend.appSignSheet.bind(backend);
    let release!: () => void;
    const read = vi.spyOn(backend, "appSignSheet")
      .mockImplementationOnce(() => new Promise((resolve) => { release = () => void real(FIXTURE_WALLET_ID, SIGN_LINKS.ok).then(resolve); }));
    if (stale) read.mockRejectedValueOnce(err("sign.stale"));
    const shown: string[] = [];
    flow.subscribe(() => shown.push(flow.phase));
    flow.ensureLoaded();
    flow.pause();
    if (ends === "during the lock") {
      release();
      await new Promise((done) => setTimeout(done, 20));
      expect([flow.phase, flow.sheet, read.mock.calls.length]).toEqual(["loading", null, 1]);
      flow.resume();
    } else {
      flow.resume();
      release();
    }
    await vi.waitFor(() => expect(flow.phase).toBe(stale ? "refused" : "sheet"));
    expect([read.mock.calls.length, flow.canRetryLoad, shown.includes("sheet")]).toEqual([2, false, !stale]);
  });

  it("a refusal that comes while the wallet is locked is the one shown after the unlock", async () => {
    fixture.deliverLinks([{ kind: "appSign", linkId: SIGN_LINKS.stale, returnsTo: SIGN_HOST }]);
    await backend.takeLinks("testnet");
    const flow = new SignFlow(backend, FIXTURE_WALLET_ID, SIGN_LINKS.stale, SIGN_HOST, vi.fn());
    flow.ensureLoaded();
    flow.pause();
    await new Promise((done) => setTimeout(done, 20));
    flow.resume();
    await vi.waitFor(() => expect(flow.phase).toBe("refused"));
    expect([flow.error, hasReturnAnswer(flow.error)]).toEqual([expect.objectContaining({ code: "sign.stale" }), true]);
  });

  it.each(["sheet", "signing", "broadcastFailed", "retrying", "done", "denied", "wrongWallet", "refused"] as const)("a lock leaves a request that is %s as it is", async (phase) => {
    const { flow } = await open("ok");
    const read = vi.spyOn(backend, "appSignSheet");
    const { sheet } = flow;
    flow.phase = phase;
    flow.pause();
    flow.setNetworkReady(false);
    flow.setNetworkReady(true);
    flow.ensureLoaded();
    flow.resume();
    expect([flow.phase, flow.sheet, read.mock.calls.length]).toEqual([phase, sheet, 0]);
  });

  it("a lock while Deny runs doesn't read the request again", async () => {
    const flow = await waitingFlow();
    const read = vi.spyOn(backend, "appSignSheet").mockRejectedValue(err("platform.timeout"));
    flow.ensureLoaded();
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    const denied = flow.deny();
    flow.pause();
    await denied;
    flow.resume();
    expect([read.mock.calls.length, flow.phase]).toEqual([1, "denied"]);
  });

  it.each([true, false])("a read the locked wallet refused starts again after the unlock (network ready: %s)", async (ready) => {
    const flow = await waitingFlow();
    flow.setNetworkReady(ready);
    const read = vi.spyOn(backend, "appSignSheet").mockRejectedValueOnce({ code: "vault.locked", message: "", data: { kind: "lockGate" } });
    flow.ensureLoaded();
    await new Promise((done) => setTimeout(done, 0));
    expect([read.mock.calls.length, flow.phase, flow.error]).toEqual([1, "loading", null]);
    flow.pause();
    flow.resume();
    await vi.waitFor(() => expect(flow.phase).toBe("sheet"));
  });

  it("a request closed while it waits is not read again", async () => {
    const flow = await waitingFlow();
    const read = vi.spyOn(backend, "appSignSheet").mockRejectedValue(err("platform.timeout"));
    flow.ensureLoaded();
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    await new Promise((done) => setTimeout(done, 0));
    flow.close();
    flow.setNetworkReady(true);
    await new Promise((done) => setTimeout(done, 0));
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("loads the sheet, requires passphrase, approves, and returns to the app", async () => {
    const { flow, isClosed } = await open("ok");
    expect(flow.phase).toBe("sheet");
    expect(flow.sheet?.signingKey.keyId).toBe(3);
    expect(flow.sheet?.warnings).toContain("movesFunds");

    const approving = flow.approve();
    await new Promise((r) => setTimeout(r, 0));
    expect(flow.grants.pending?.purpose.kind).toBe("appSign");
    expect(await flow.grants.submit(FIXTURE_PASSPHRASE)).toBe(true);
    await approving;

    expect(flow.phase).toBe("done");
    expect(flow.done?.transactionId).toBe(SIGN_TX_ID);
    expect(fixture.world.sign?.[SIGN_LINKS.ok]?.answer).toBe("ok");

    await flow.returnToApp();
    expect(isClosed()).toBe(true);
    expect(fixture.world.sign?.[SIGN_LINKS.ok]?.returned).toBe(true);
  });

  it("retries broadcast idempotently after broadcastFailed without re-prompting", async () => {
    const { flow } = await open("broadcastFailed");
    expect(flow.phase).toBe("sheet");

    const approving = flow.approve();
    await new Promise((r) => setTimeout(r, 0));
    await flow.grants.submit(FIXTURE_PASSPHRASE);
    await approving;

    expect(flow.phase).toBe("broadcastFailed");
    expect(flow.grants.pending).toBeNull();

    await flow.retryBroadcast();
    expect(flow.phase).toBe("done");
    expect(flow.done?.transactionId).toBe(SIGN_TX_ID);
    expect(fixture.world.sign?.[SIGN_LINKS.broadcastFailed]?.retries).toBe(1);
  });

  it("enters wrongWallet phase naming the holding wallet without refusing the link", async () => {
    const { flow } = await open("wrongWallet");
    expect(flow.phase).toBe("wrongWallet");
    expect(flow.wrongWallet?.walletId).toBe(SECOND_WALLET_ID);
    expect(fixture.world.sign?.[SIGN_LINKS.wrongWallet]?.answer).toBeNull();
  });

  it("denies and closes immediately when there is no return link", async () => {
    const { flow, isClosed } = await open("ok", null);
    await flow.deny();
    expect(isClosed()).toBe(true);
    expect(fixture.world.sign?.[SIGN_LINKS.ok]?.answer).toBe("declined");
  });

  it("refuses stale requests and keeps returnToApp available", async () => {
    const { flow } = await open("stale");
    expect(flow.phase).toBe("refused");
    expect(hasReturnAnswer(flow.error)).toBe(true);
    expect(fixture.world.sign?.[SIGN_LINKS.stale]?.answer).toBe("refused");
    await flow.returnToApp();
    expect(fixture.world.sign?.[SIGN_LINKS.stale]?.returned).toBe(true);
  });

  it("handles sign.credits as parked broadcastFailed with identityShortfall and retries without re-signing", async () => {
    const { flow } = await open("credits");
    expect(flow.phase).toBe("sheet");

    const approving = flow.approve();
    await new Promise((r) => setTimeout(r, 0));
    await flow.grants.submit(FIXTURE_PASSPHRASE);
    await approving;

    expect(flow.phase).toBe("broadcastFailed");
    expect(identityShortfall(flow.actionError)).toBe(1_000_000_000n);
    expect(fixture.world.sign?.[SIGN_LINKS.credits]?.parked).toBe(true);

    flow.clearActionError();
    expect(flow.actionError).toBeNull();

    await flow.retryBroadcast();
    expect(flow.phase).toBe("done");
    expect(fixture.world.sign?.[SIGN_LINKS.credits]?.retries).toBe(1);
  });

  it("only offers Return to app for error codes that record a DIP return status", () => {
    for (const code of ["sign.network", "sign.unsupported", "sign.invalid", "sign.stale", "sign.unknown_identity", "sign.no_eligible_key", "sign.fee_too_high", "sign.rejected"] as const) {
      expect(hasReturnAnswer(err(code))).toBe(true);
    }
    for (const code of ["sign.answered", "sign.broadcast_failed", "sign.outcome_unknown", "sign.nothing_to_retry", "sign.credits", "platform.restored", "platform.unavailable", "platform.grant_invalid"] as const) {
      expect(hasReturnAnswer(err(code))).toBe(false);
    }
  });

  it("preserves done and broadcastFailed state across lock/unlock remounts via signFlowFor", async () => {
    fixture.deliverLinks([{ kind: "appSign", linkId: SIGN_LINKS.broadcastFailed, returnsTo: SIGN_HOST }]);
    await backend.takeLinks("testnet");
    let closed = false;
    const first = signFlowFor(backend, FIXTURE_WALLET_ID, SIGN_LINKS.broadcastFailed, SIGN_HOST, () => {
      closed = true;
    });
    first.ensureLoaded();
    await vi.waitFor(() => expect(first.phase).toBe("sheet"));

    const approving = first.approve();
    await new Promise((r) => setTimeout(r, 0));
    await first.grants.submit(FIXTURE_PASSPHRASE);
    await approving;
    expect(first.phase).toBe("broadcastFailed");

    const dismiss = vi.spyOn(backend, "appSignDismiss");
    // Simulate unmount (wallet lock) and remount (wallet unlock): signFlowFor
    // returns the exact live flow and ensureLoaded does NOT re-call app_sign_sheet.
    const resumed = signFlowFor(backend, FIXTURE_WALLET_ID, SIGN_LINKS.broadcastFailed, SIGN_HOST, () => {
      closed = true;
    });
    resumed.ensureLoaded();
    expect(resumed).toBe(first);
    expect(resumed.phase).toBe("broadcastFailed");

    expect(dismiss).not.toHaveBeenCalled();
    const retrying = resumed.retryBroadcast();
    expect([resumed.phase, resumed.closable]).toEqual(["retrying", false]);
    resumed.close();
    expect([closed, dismiss.mock.calls.length]).toEqual([false, 0]);
    await retrying;
    expect(resumed.phase).toBe("done");
    expect(resumed.done?.transactionId).toBe(SIGN_TX_ID);

    // Remount again after done: Return to app and tx id stay intact until explicit close.
    const afterDone = signFlowFor(backend, FIXTURE_WALLET_ID, SIGN_LINKS.broadcastFailed, SIGN_HOST, () => {
      closed = true;
    });
    afterDone.ensureLoaded();
    expect(afterDone.phase).toBe("done");

    await afterDone.returnToApp();
    expect(closed).toBe(true);
    expect(dismiss.mock.calls).toEqual([[FIXTURE_WALLET_ID, SIGN_LINKS.broadcastFailed]]);
  });

  it("retries and closes a request under the wallet that approved it, whichever is open by then", async () => {
    const { flow } = await open("broadcastFailed");
    const approving = flow.approve();
    await new Promise((r) => setTimeout(r, 0));
    await flow.grants.submit(FIXTURE_PASSPHRASE);
    await approving;
    const retry = vi.spyOn(backend, "appSignRetryBroadcast").mockRejectedValue(err("sign.broadcast_failed"));
    const dismiss = vi.spyOn(backend, "appSignDismiss").mockResolvedValue(null);
    flow.rebind(backend, "b2".repeat(32), vi.fn());
    await flow.retryBroadcast();
    flow.close();
    for (const call of [retry, dismiss]) expect(call.mock.calls).toEqual([[FIXTURE_WALLET_ID, SIGN_LINKS.broadcastFailed]]);
  });

  it("keeps a request that could not be sent while a lock keeps its signed bytes, and for no other error", async () => {
    const { flow, isClosed } = await open("broadcastFailed");
    const approving = flow.approve();
    await new Promise((r) => setTimeout(r, 0));
    await flow.grants.submit(FIXTURE_PASSPHRASE);
    await approving;
    const dismiss = vi.spyOn(backend, "appSignDismiss").mockRejectedValueOnce(err("vault.locked")).mockRejectedValue(err("platform.unavailable"));
    flow.close();
    flow.close();
    expect([flow.busy, flow.closing]).toEqual([true, true]);
    await vi.waitFor(() => expect(flow.busy).toBe(false));
    expect(flow.closing).toBe(false);
    expect([flow.closed, flow.phase, flow.actionError]).toEqual([false, "broadcastFailed", null]);
    expect(dismiss).toHaveBeenCalledTimes(1);
    expect(isClosed()).toBe(false);
    flow.close();
    await vi.waitFor(() => expect(isClosed()).toBe(true));
  });

  it("queues incoming appConnect while appSign is active instead of preempting it", () => {
    ui.set({ appConnect: null, appConnectQueue: [], appSign: null, appSignQueue: [] });
    applyLink({ kind: "appSign", linkId: SIGN_LINKS.ok, returnsTo: SIGN_HOST });
    expect(ui.get().appSign?.linkId).toBe(SIGN_LINKS.ok);
    expect(ui.get().appConnect).toBeNull();

    // Incoming appConnect must queue rather than replacing/covering active appSign.
    applyLink({ kind: "appConnect", linkId: "cccccccccccccccccccccccccccccccc", returnsTo: "app.example" });
    expect(ui.get().appSign?.linkId).toBe(SIGN_LINKS.ok);
    expect(ui.get().appConnect).toBeNull();
    expect(ui.get().appConnectQueue).toHaveLength(1);

    // Vice versa: incoming appSign while appConnect is active queues rather than preempting.
    ui.set({ appConnect: { linkId: "cccccccccccccccccccccccccccccccc", returnsTo: "app.example" }, appConnectQueue: [], appSign: null, appSignQueue: [] });
    applyLink({ kind: "appSign", linkId: SIGN_LINKS.ok, returnsTo: SIGN_HOST });
    expect(ui.get().appConnect?.linkId).toBe("cccccccccccccccccccccccccccccccc");
    expect(ui.get().appSign).toBeNull();
    expect(ui.get().appSignQueue).toHaveLength(1);

    ui.set({ appConnect: null, appConnectQueue: [], appSign: null, appSignQueue: [] });
  });
});

describe("a wallet without its keys", () => {
  it("is told what it needs, not to try again", () => {
    expect(signErrorText({ code: "signer.no_secret", message: "", data: null }, "testnet")).toBe("Add this wallet's keys first.");
  });
});
