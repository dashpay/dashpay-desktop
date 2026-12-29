// GrantModel's request lifecycle (U-05 D7, D15, D17, D12): one request at a time, and a grant
// that arrives for a request no longer waiting is revoked, never handed on.

import { describe, expect, it, vi } from "vitest";
import { device, installDeviceBridge, webDeviceInfo } from "../app/device";
import { quickValue } from "../api/quickUnlock";
import { appError, WALLET_A } from "../onboarding/testWorld";
import { GrantModel, grantPurposes, namedElsewhere, notePressedAction } from "./grant";
import { fakeVault } from "./testApi";

const SPEND = { kind: "spend", maxDuffs: 1000 } as const;
const PAYS = { maxDuffs: 1000, to: { kind: "address", address: "payee", amountDuffs: 900, receivedDuffs: null } } as const;

const until = async (cond: () => boolean) => {
  for (let i = 0; i < 100 && !cond(); i++) await new Promise((r) => setTimeout(r, 0));
  expect(cond()).toBe(true);
};

describe("GrantModel", () => {
  it("on a phone never refuses a wallet with its keys, nor one whose state can't be read or is not read yet", async () => {
    const computer = device.info;
    installDeviceBridge({ info: webDeviceInfo("", "?device=android") });
    const { api } = fakeVault();
    const here = [{ walletId: WALLET_A, watchOnly: false, trezor: false }];
    let answer: (wallets: unknown) => void = () => undefined;
    const reads = {
      "with keys": async () => here,
      "still locked": async () => Promise.reject(appError("vault.locked")),
      "not listed yet": async () => [],
      "answered late": () => new Promise((resolve) => (answer = resolve)),
    };
    for (const [name, listWallets] of Object.entries(reads)) {
      const grants = new GrantModel({ ...api, listWallets } as unknown as typeof api);
      let settled: unknown = null;
      const asked = grants.obtain(SPEND, WALLET_A).then(() => (settled = "asked"), (e) => (settled = e));
      if (name === "answered late") {
        await new Promise((r) => setTimeout(r, 5));
        expect([grants.pending, settled], name).toEqual([null, null]);
        answer(here);
      }
      await until(() => grants.pending !== null || settled !== null);
      grants.cancel();
      await asked;
      expect(settled, name).toBe("asked");
    }
    installDeviceBridge({ info: computer });
  });

  it("on a phone asks a wallet without its keys for no PIN, but still for what attached keys sign", async () => {
    const computer = device.info;
    installDeviceBridge({ info: webDeviceInfo("", "?device=android") });
    const { api, calls } = fakeVault();
    const wallet = (rest: object) => ({ ...api, listWallets: async () => [{ walletId: WALLET_A, watchOnly: true, trezor: false, ...rest }] }) as unknown as typeof api;
    const grants = new GrantModel(wallet({}));
    for (const purpose of [SPEND, { kind: "platformOp", maxDuffs: 0, maxCredits: "1" }, { kind: "signMessage" }] as const) await expect(grants.obtain(purpose, WALLET_A)).rejects.toMatchObject({ code: "signer.no_secret" });
    expect([grants.pending, calls.authorize.length]).toEqual([null, 0]);
    const asks = [[wallet({}), { kind: "masternodeOp", maxDuffs: 0 }], [wallet({ trezor: true }), SPEND], [wallet({ watchOnly: false }), SPEND], [api, SPEND]] as const;
    for (const [from, purpose] of asks) {
      const model = new GrantModel(from);
      let given = false;
      const answer = model.obtain(purpose, WALLET_A).then(() => (given = true));
      await until(() => given || model.pending !== null);
      model.cancel();
      await answer;
    }
    // A Trezor that this wallet does not name may sign for it.
    installDeviceBridge({ info: computer });
    const there = new GrantModel(wallet({}));
    let given = false;
    const answer = there.obtain(SPEND, WALLET_A).then(() => (given = true));
    await until(() => given || there.pending !== null);
    there.cancel();
    await answer;
  });

  it("counts the whole payment against the device limit before offering approval", () => {
    expect(quickValue({ kind: "shieldPayment", maxDuffs: 1234, plan: "quote" })).toBe(1234n);
    const move = { kind: "platformOp", maxDuffs: 0, maxCredits: "1234001" } as const;
    const purposes = grantPurposes({ ...move, pays: PAYS });
    expect(purposes).toEqual([move, { kind: "payment", ...PAYS }]);
    expect(purposes.reduce((total, purpose) => total + quickValue(purpose)!, 0n)).toBe(2235n);
  });

  it("never prices a masternode operation or a vote for device approval", () => {
    expect(quickValue({ kind: "masternodeOp", maxDuffs: 0 })).toBeNull();
    expect(quickValue({ kind: "governance" })).toBeNull();
  });

  it.each([
    ["vault.passphrase_stale", "Enter your wallet passphrase to use quick unlock again."],
    ["vault.quick_unlock_unavailable", "Quick unlock didn’t finish. Try again or use your wallet passphrase."],
    ["vault.quick_unlock_limit_exceeded", "This payment exceeds your quick unlock spending limit. Enter your wallet passphrase."],
    ["vault.credential_required", "Enter your wallet passphrase."],
    ["io", "The file could not be read or written."],
  ] as const)("explains %s on device approval and keeps passphrase fallback", async (code, message) => {
    const { api } = fakeVault();
    api.authorize.mockRejectedValueOnce(appError(code, null, "private details"));
    const grants = new GrantModel(api);
    const answer = grants.obtain(SPEND, WALLET_A);
    await until(() => grants.pending !== null);
    expect(await grants.submit(null)).toBe(false);
    expect(grants.lock.message).toBe(message);
    expect(grants.lock.failedAttempts).toBe(0);
    expect(await grants.submit("pw")).toBe(true);
    expect((await answer)?.id).toBe("grant-1");
  });

  it("revokes a device grant if the wallet changed during confirmation", async () => {
    const { api, calls } = fakeVault();
    const grants = new GrantModel(api);
    const answer = grants.obtain(SPEND, WALLET_A);
    await until(() => grants.pending !== null);
    const submitted = grants.submit(null);
    grants.cancel();
    expect(await submitted).toBe(false);
    expect(await answer).toBeNull();
    expect(calls.authorize[0].credential).toEqual({ kind: "quickUnlock" });
    expect(calls.revoked).toEqual(["grant-1"]);
  });

  it("carries what the action that started it named on its request, once, however long after it is asked", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    const summary = { head: "Withdraw 0.10 tDASH", tail: "to yAddr" };
    vi.useFakeTimers({ toFake: ["performance", "Date"] });
    try {
      grants.name(namedElsewhere(summary));
      vi.advanceTimersByTime(60_000);
    } finally {
      vi.useRealTimers();
    }
    const first = grants.obtain(SPEND, WALLET_A);
    await until(() => grants.pending !== null);
    expect(grants.pending?.named?.summary).toEqual(summary);
    grants.cancel();
    expect(await first).toBeNull();
    // Used once: the next request names nothing of it.
    const second = grants.obtain(SPEND, WALLET_A);
    await until(() => grants.pending !== null);
    expect(grants.pending?.named).toBeUndefined();
    grants.cancel();
    await second;
  });

  it("names a request by its caller's own words over the action's, one request at a time", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    grants.name(namedElsewhere({ head: "Recover 0.75 tDASH", tail: "" }));
    const first = grants.obtain(SPEND, WALLET_A, grants.epoch, undefined, namedElsewhere({ head: "Recover 0.50 tDASH", tail: "" }));
    await until(() => grants.pending !== null);
    expect(grants.pending?.named?.summary.head).toBe("Recover 0.50 tDASH");
    grants.cancel();
    await first;
  });

  it("never names a request by an action pressed before the one that started it", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    grants.name({ ...namedElsewhere({ head: "Shield 1.00 tDASH", tail: "" }), own: true });
    // Another action, elsewhere, starts this request: the earlier review's words are not its.
    notePressedAction();
    const first = grants.obtain(SPEND, WALLET_A);
    await until(() => grants.pending !== null);
    expect(grants.pending?.named).toBeUndefined();
    expect(grants.pending?.held).toBeUndefined();
    grants.cancel();
    await first;
  });

  it("names a request asked after an await by what its own press named, taken at the press, never a later press's", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    const other = new GrantModel(api);
    notePressedAction();
    grants.name({ ...namedElsewhere({ head: "Send 0.25 tDASH", tail: "to yAddr" }), own: true });
    // The action takes what its press named, then awaits a read; meanwhile another press names another model.
    const named = grants.pressed();
    notePressedAction();
    other.name({ ...namedElsewhere({ head: "Finish this transfer of 0.50 tDASH", tail: "" }), own: true });
    expect(grants.pressed()).toBeUndefined();
    const first = grants.obtain(SPEND, WALLET_A, grants.epoch, undefined, named);
    await until(() => grants.pending !== null);
    expect(grants.pending?.named?.summary).toEqual({ head: "Send 0.25 tDASH", tail: "to yAddr" });
    expect(grants.pending?.held?.summary.head).toBe("Send 0.25 tDASH");
    grants.cancel();
    await first;
    // A request no press started (a retry) names nothing.
    const again = grants.obtain(SPEND, WALLET_A);
    await until(() => grants.pending !== null);
    expect(grants.pending?.named).toBeUndefined();
    grants.cancel();
    await again;
  });

  it("takes a caller that passes what it took at the press at its word, even nothing: no fallback to the press in its task", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    notePressedAction();
    grants.name({ ...namedElsewhere({ head: "Send 0.25 tDASH", tail: "to yAddr" }), own: true });
    const asked = grants.obtain(SPEND, WALLET_A, grants.epoch, undefined, undefined);
    await until(() => grants.pending !== null);
    expect(grants.pending?.named).toBeUndefined();
    expect(grants.pending?.held).toBeUndefined();
    grants.cancel();
    await asked;
    // Through withGrant too.
    notePressedAction();
    grants.name({ ...namedElsewhere({ head: "Send 0.25 tDASH", tail: "to yAddr" }), own: true });
    const run = grants.withGrant(SPEND, WALLET_A, async () => "sent", undefined, undefined, undefined);
    await until(() => grants.pending !== null);
    expect(grants.pending?.named).toBeUndefined();
    grants.cancel();
    expect(await run).toBeNull();
  });

  it("holds a review to what it said only where the request is named by it, not by its caller's own words", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    grants.name({ ...namedElsewhere({ head: "Finish this transfer of 0.25 tDASH", tail: "" }), own: true });
    const first = grants.obtain(SPEND, WALLET_A, grants.epoch, undefined, namedElsewhere({ head: "Recover 0.50 tDASH", tail: "" }));
    await until(() => grants.pending !== null);
    expect(grants.pending?.named?.summary.head).toBe("Recover 0.50 tDASH");
    expect(grants.pending?.held).toBeUndefined();
    grants.cancel();
    await first;
  });

  it("revokes both parts of a payment cancelled during authorization", async () => {
    const { api, calls } = fakeVault();
    const move = { kind: "platformOp", maxDuffs: 0, maxCredits: "1234000" } as const;
    const authorizeSet = vi.fn(async () => Promise.all([move, { kind: "payment", ...PAYS } as const].map((purpose) => api.authorize(purpose, WALLET_A, { kind: "passphrase", passphrase: "pw" }))));
    const grants = new GrantModel({ ...api, authorizeSet });
    const answer = grants.obtain({ ...move, pays: PAYS }, WALLET_A);
    await until(() => grants.pending !== null);
    const submitted = grants.submit("pw");
    grants.cancel();
    expect(await submitted).toBe(false);
    expect(await answer).toBeNull();
    expect(authorizeSet).toHaveBeenCalledExactlyOnceWith([move, { kind: "payment", ...PAYS }], WALLET_A, { kind: "passphrase", passphrase: "pw" });
    expect(calls.revoked.sort()).toEqual(["grant-1", "grant-2"]);
  });

  it("asks for a Platform send's grant by its operation, behind the payment passphrase", async () => {
    const { api, calls } = fakeVault();
    const grants = new GrantModel(api);
    const answer = grants.obtain({ kind: "platformSend", operation: "op-7" }, WALLET_A);
    // An encrypted vault with "every payment" on: the passphrase first, as for `platformOp`.
    await until(() => grants.pending !== null);
    expect(await grants.submit("pw")).toBe(true);
    expect((await answer)?.id).toBe("grant-1");
    expect(calls.authorize).toEqual([{ purpose: { kind: "platformSend", operation: "op-7" }, walletId: WALLET_A, credential: { kind: "passphrase", passphrase: "pw" } }]);
    expect(api.authorize).not.toHaveBeenCalled();
  });

  it("a second request while one is asked for is refused at once", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    const first = grants.obtain(SPEND, WALLET_A);
    await expect(grants.obtain(SPEND, WALLET_A)).rejects.toThrow("already being asked for");
    await until(() => grants.pending !== null);
    grants.cancel();
    expect(await first).toBeNull();
  });

  it("a cancel while the passphrase is checked revokes the grant it brings", async () => {
    const { api, calls } = fakeVault();
    const grants = new GrantModel(api);
    const answer = grants.obtain(SPEND, WALLET_A);
    await until(() => grants.pending !== null);
    const submitted = grants.submit("pw");
    grants.cancel();
    expect(await submitted).toBe(false);
    expect(await answer).toBeNull();
    expect(calls.revoked).toEqual(["grant-1"]);

    // The next request is not answered with that grant.
    const next = grants.obtain(SPEND, WALLET_A);
    await until(() => grants.pending !== null);
    expect(grants.pending).not.toBeNull();
    grants.cancel();
    expect(await next).toBeNull();
  });

  it("a cancel before the prompt shows ends the request; a grant issued meanwhile is revoked", async () => {
    const prompt = fakeVault();
    const asking = new GrantModel(prompt.api);
    const asked = asking.obtain(SPEND, WALLET_A);
    asking.cancel();
    expect(await asked).toBeNull();
    expect(asking.pending).toBeNull();

    const unencrypted = fakeVault({ encrypted: false });
    const authorize = unencrypted.api.authorize.getMockImplementation()!;
    let release = () => {};
    unencrypted.api.authorize.mockImplementationOnce(async (...args) => {
      await new Promise<void>((r) => (release = r));
      return authorize(...args);
    });
    const silent = new GrantModel(unencrypted.api);
    const issued = silent.obtain({ kind: "signMessage" }, WALLET_A);
    await until(() => unencrypted.api.authorize.mock.calls.length === 1);
    silent.cancel();
    release();
    expect(await issued).toBeNull();
    await until(() => unencrypted.calls.revoked.length === 1);
    expect(unencrypted.calls.revoked).toEqual(["grant-1"]);
  });

  it("withGrant revokes a grant its call did not use, and passes a cancel on as null", async () => {
    const { api, calls } = fakeVault({ encrypted: false });
    const grants = new GrantModel(api);
    await expect(
      grants.withGrant(SPEND, WALLET_A, async () => {
        throw new Error("refused");
      }),
    ).rejects.toThrow("refused");
    await until(() => calls.revoked.length === 1);
    expect(await grants.withGrant(SPEND, WALLET_A, async (g) => g.id)).toEqual({ value: "grant-2" });

    const asked = fakeVault();
    const prompting = new GrantModel(asked.api);
    const run = vi.fn(async () => "ran");
    const cancelled = prompting.withGrant(SPEND, WALLET_A, run);
    await until(() => prompting.pending !== null);
    prompting.cancel();
    expect(await cancelled).toBeNull();
    expect(run).not.toHaveBeenCalled();
  });

  it("a request made after a cancel that came after its action began is not asked (since)", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    const since = grants.epoch;
    grants.cancel(); // the tab or wallet switched while the action awaited something else
    expect(await grants.obtain(SPEND, WALLET_A, since)).toBeNull();
    expect(await grants.withGrant(SPEND, WALLET_A, async () => "ran", since)).toBeNull();
    expect(grants.pending).toBeNull();
    expect(api.lockStatus).not.toHaveBeenCalled();
    // A request from an action begun after the cancel is asked as usual.
    const next = grants.obtain(SPEND, WALLET_A, grants.epoch);
    await until(() => grants.pending !== null);
    grants.cancel();
    expect(await next).toBeNull();
  });

  it("a cancel while the vault's credential is refused does not fall through to the prompt", async () => {
    const { api } = fakeVault({ encrypted: false });
    let refuse = () => {};
    api.authorize.mockImplementationOnce(async () => {
      await new Promise<void>((r) => (refuse = r));
      throw appError("vault.locked");
    });
    const grants = new GrantModel(api);
    const asked = grants.obtain({ kind: "signMessage" }, WALLET_A);
    await until(() => api.authorize.mock.calls.length === 1);
    grants.cancel();
    refuse();
    expect(await asked).toBeNull();
    expect(grants.pending).toBeNull();
  });
});

describe("a hand-over of a username or tokens", () => {
  const FEE = { kind: "platformOp", maxDuffs: 0, maxCredits: "300000000" } as const;

  it("asks although payments under the limit don't, and the vault gets the plain purpose", async () => {
    const { api, calls } = fakeVault();
    api.paymentAuthentication.mockResolvedValue(false);
    const grants = new GrantModel(api);
    const asked = grants.obtain({ ...FEE, handsOver: true }, WALLET_A);
    await until(() => grants.pending !== null);
    expect(calls.authorize).toEqual([]);
    expect(await grants.submit("pw")).toBe(true);
    expect((await asked)?.id).toBe("grant-1");
    expect(calls.authorize).toEqual([{ purpose: FEE, walletId: WALLET_A, credential: { kind: "passphrase", passphrase: "pw" } }]);
    expect(await grants.obtainQuietly({ ...FEE, handsOver: true }, WALLET_A)).toBeNull();
  });

  it("asks for finishing a payment whose recipient was paid again since, and only for that", async () => {
    const FINISH = { kind: "shieldPayment", maxDuffs: 1, plan: "p" } as const;
    const { api, calls } = fakeVault();
    api.paymentAuthentication.mockResolvedValue(false);
    const grants = new GrantModel(api);
    expect(await grants.obtain(FINISH, WALLET_A)).not.toBeNull();
    const asked = grants.obtain({ ...FINISH, handsOver: true }, WALLET_A);
    await until(() => grants.pending !== null);
    expect(await grants.submit("pw")).toBe(true);
    expect(await asked).not.toBeNull();
    expect(calls.authorize.map((c) => c.purpose)).toEqual([FINISH, FINISH]);
  });

  it("the same fee for anything else still takes the short path", async () => {
    const { api, calls } = fakeVault();
    api.paymentAuthentication.mockResolvedValue(false);
    const grants = new GrantModel(api);
    for (const purpose of [FEE, { ...FEE, handsOver: false }]) expect(await grants.obtain(purpose, WALLET_A)).not.toBeNull();
    expect(grants.pending).toBeNull();
    expect(calls.authorize.map((c) => [c.purpose, c.credential])).toEqual([[FEE, { kind: "unencrypted" }], [FEE, { kind: "unencrypted" }]]);
  });

  it("asks for nothing on a wallet without a passphrase", async () => {
    const { api } = fakeVault({ encrypted: false, state: "unencrypted" });
    api.paymentAuthentication.mockResolvedValue(false);
    const grants = new GrantModel(api);
    expect(await grants.obtain({ ...FEE, handsOver: true }, WALLET_A)).not.toBeNull();
    expect(grants.pending).toBeNull();
  });
});

describe("GrantModel.obtainQuietly (a wallet's own finish of a transfer)", () => {
  const OP = { kind: "platformOp", maxDuffs: 1, maxCredits: "0" } as const;

  it("never prompts where the vault asks for every payment", async () => {
    const { api, calls } = fakeVault();
    const grants = new GrantModel(api);
    expect(await grants.obtainQuietly(OP, WALLET_A)).toBeNull();
    expect(grants.pending).toBeNull();
    expect(calls.authorize).toEqual([]);
  });

  it("never prompts while the vault is locked", async () => {
    const { api, calls } = fakeVault({ state: "locked" });
    api.paymentAuthentication.mockResolvedValue(false);
    const grants = new GrantModel(api);
    expect(await grants.obtainQuietly(OP, WALLET_A)).toBeNull();
    expect(grants.pending).toBeNull();
    expect(calls.authorize).toEqual([]);
  });

  it("takes the grant the vault's signing window issues with no credential", async () => {
    const { api, calls } = fakeVault();
    api.paymentAuthentication.mockResolvedValue(false);
    const grants = new GrantModel(api);
    expect((await grants.obtainQuietly(OP, WALLET_A))?.id).toBe("grant-1");
    expect(calls.authorize).toEqual([{ purpose: OP, walletId: WALLET_A, credential: { kind: "unencrypted" } }]);
  });

  it("gives up, without a prompt, when the policy asks for a credential after all", async () => {
    const { api } = fakeVault();
    api.paymentAuthentication.mockResolvedValue(false);
    api.authorize.mockRejectedValueOnce(appError("vault.credential_required"));
    const grants = new GrantModel(api);
    expect(await grants.obtainQuietly(OP, WALLET_A)).toBeNull();
    expect(grants.pending).toBeNull();
  });

  it("stands aside while the user is being asked for another grant", async () => {
    const { api } = fakeVault();
    const grants = new GrantModel(api);
    const asking = grants.obtain(SPEND, WALLET_A);
    expect(await grants.obtainQuietly(OP, WALLET_A)).toBeNull();
    await until(() => grants.pending !== null);
    grants.cancel();
    expect(await asking).toBeNull();
  });
});
