import { QueryClient } from "@tanstack/react-query";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "./backend";
import { LOCKED_COMMANDS as ANSWERED } from "./generated/commands";
import type { LockStatus } from "./generated/types";
import {
  closeWalletGate,
  CONFIRM_DEADLINE_MS,
  CONFIRM_RETRY_MAX_MS,
  CONFIRM_RETRY_MS,
  confirmLockState,
  disposeConfirm,
  followLockStatus,
  forgetWalletContent,
  freshLockStatus,
  guardWhileLocked,
  keptWhileLocked,
  ENCRYPT_ANSWER_MS,
  LOCK_ANSWER_MS,
  lockAsked,
  lockGeneration,
  lockStateChanged,
  lockUnanswered,
  lockUnconfirmed,
  LOCKED_COMMANDS,
  refusedWhileLocked,
  resetWalletGate,
  seedLockStatus,
  subscribeLockEnd,
  subscribeWalletGate,
  walletGateClosed,
  walletIdsPastLock,
  walletNamesForRecovery,
} from "./lockGate";
import { keys } from "./queries";
import { IpcBackend } from "./tauri";
import { pinCredential } from "../app/deviceUnlock";

const STATUS: LockStatus = { state: "unlocked", encrypted: true, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] };

beforeEach(() => resetWalletGate());
afterEach(() => resetWalletGate());

describe("forgetWalletContent", () => {
  it("keeps the lock screen's reads and the network, and drops everything else", () => {
    const client = new QueryClient();
    const kept = [keys.network, keys.lockStatus, keys.lastLockReport, [...keys.lockReconcile, { flows: [] }], keys.lockDrain, keys.upgradeNotice, keys.receiveAddress("w"), [...keys.deviceUnlock, "locked", true, 1]];
    const dropped = [
      keys.wallets,
      keys.balance("w"),
      keys.history("w", {} as never, 20),
      keys.contactsAll("w"),
      keys.sync,
      keys.receiveAll("w"),
      keys.receiveRequests("w"),
      keys.receiveUsername("w"),
      keys.usernameInRequests("w"),
      ["receive", "w", "address", "extra"],
      ["qr", "dash:x"],
    ];
    for (const k of [...kept, ...dropped]) client.setQueryData(k, "x");
    forgetWalletContent(client);
    for (const k of kept) expect(client.getQueryData(k)).toBe("x");
    for (const k of dropped) expect(client.getQueryData(k)).toBeUndefined();
    expect(keptWhileLocked(keys.lockStatus)).toBe(true);
    expect(keptWhileLocked(keys.receiveAddress("w"))).toBe(true);
    expect(keptWhileLocked(keys.receiveRequests("w"))).toBe(false);
    expect(keptWhileLocked(keys.receiveUsername("w"))).toBe(false);
    expect(keptWhileLocked(keys.usernameInRequests("w"))).toBe(false);
    expect(keptWhileLocked(keys.receiveAll("w"))).toBe(false);
    expect(keptWhileLocked(keys.wallets)).toBe(false);
  });

  it("a read under way when the lock comes does not put its answer back", async () => {
    const client = new QueryClient();
    let answer!: (v: string) => void;
    const read = client.fetchQuery({ queryKey: keys.balance("w"), queryFn: () => new Promise<string>((r) => (answer = r)) }).catch(() => "cancelled");
    forgetWalletContent(client);
    answer("32.04698287");
    expect(await read).toBe("cancelled");
    expect(client.getQueryData(keys.balance("w"))).toBeUndefined();
    expect(client.getQueryCache().find({ queryKey: keys.balance("w") })).toBeUndefined();
  });
});

describe("the lock gate", () => {
  it("closes at once on the lock, says locked meanwhile, and opens only once a status read says unlocked", () => {
    const client = new QueryClient();
    client.setQueryData(keys.lockStatus, STATUS);
    client.setQueryData(keys.balance("w"), "x");
    const stop = followLockStatus(client);
    const seen: boolean[] = [];
    const unsubscribe = subscribeWalletGate(() => seen.push(walletGateClosed()));
    expect(walletGateClosed()).toBe(false);
    closeWalletGate(client);
    expect(walletGateClosed()).toBe(true);
    expect(client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("locked");
    expect(client.getQueryData(keys.balance("w"))).toBeUndefined();
    client.setQueryData(keys.lockStatus, { ...STATUS, state: "locked" });
    expect(walletGateClosed()).toBe(true);
    // A status read before the lock, written after it, does not open the gate.
    client.setQueryData(keys.lockStatus, STATUS);
    expect(walletGateClosed()).toBe(true);
    seedLockStatus(client, { ...STATUS, state: "unlockedMixingOnly" }, lockGeneration());
    expect(walletGateClosed()).toBe(false);
    expect(seen).toEqual([true, false]);
    unsubscribe();
    stop();
  });

  it("follows a status that starts locked", () => {
    const client = new QueryClient();
    client.setQueryData(keys.lockStatus, { ...STATUS, state: "locked" });
    const stop = followLockStatus(client);
    expect(walletGateClosed()).toBe(true);
    stop();
  });

  it("refuses every wallet command while closed without asking the engine, and lets the locked window's through", async () => {
    const client = new QueryClient();
    const asked: string[] = [];
    const ask = (name: string) => async () => (asked.push(name), name);
    const backend = guardWhileLocked({ kind: "fixture", balance: ask("balance"), draftBroadcast: ask("draftBroadcast"), unlock: ask("unlock"), quickUnlockProvider: ask("provider"), quickUnlock: ask("device"), lockStatus: ask("lockStatus"), onEvent: ask("onEvent") } as unknown as Backend);
    expect(await backend.balance("w")).toBe("balance");
    closeWalletGate(client);
    const refused = await backend.draftBroadcast(1, 2).catch((e: unknown) => e);
    expect(refusedWhileLocked(refused)).toBe(true);
    expect(refused).toMatchObject({ code: "vault.locked" });
    await expect(backend.balance("w")).rejects.toMatchObject({ code: "vault.locked" });
    expect(await backend.unlock({ kind: "passphrase", passphrase: "p" } as never)).toBe("unlock");
    expect(await backend.quickUnlockProvider()).toBe("provider");
    expect(await backend.quickUnlock()).toBe("device");
    expect(await backend.lockStatus()).toBe("lockStatus");
    expect(backend.kind).toBe("fixture");
    expect(asked).toEqual(["balance", "unlock", "provider", "device", "lockStatus"]);
    expect(refusedWhileLocked({ code: "vault.locked", message: "", data: null })).toBe(false);
  });

  it("lets a PIN unlock and a restore onto a PIN through while locked, and nothing else a PIN does", async () => {
    const client = new QueryClient();
    const asked: string[] = [];
    const ask = (name: string) => async () => (asked.push(name), name);
    const backend = guardWhileLocked({
      kind: "fixture",
      unlock: ask("unlock"),
      unlockMixingOnly: ask("unlockMixingOnly"),
      recoverWithMnemonic: ask("recoverWithMnemonic"),
      changePassphrase: ask("changePassphrase"),
      setPinBiometric: ask("setPinBiometric"),
      onEvent: ask("onEvent"),
    } as unknown as Backend);
    closeWalletGate(client);
    const pin = pinCredential("482916");
    expect(await backend.unlock(pin)).toBe("unlock");
    expect(await backend.unlockMixingOnly(pin)).toBe("unlockMixingOnly");
    expect(await backend.recoverWithMnemonic("w", "phrase", "", pin)).toBe("recoverWithMnemonic");
    await expect(backend.changePassphrase(pin, pinCredential("000000"))).rejects.toMatchObject({ code: "vault.locked" });
    await expect(backend.setPinBiometric!(pin, true)).rejects.toMatchObject({ code: "vault.locked" });
    expect(asked).toEqual(["unlock", "unlockMixingOnly", "recoverWithMnemonic"]);
  });

  it("lets Scan to pay read a code while locked, and still refuses the send it leads to", async () => {
    const client = new QueryClient();
    const asked: string[] = [];
    const ask = (name: string) => async () => (asked.push(name), name);
    const backend = guardWhileLocked({
      kind: "fixture",
      scanQrImage: ask("scanQrImage"),
      classifyAddress: ask("classifyAddress"),
      routeLink: ask("routeLink"),
      draftBroadcast: ask("draftBroadcast"),
      onEvent: ask("onEvent"),
    } as unknown as Backend);
    closeWalletGate(client);
    expect(await backend.scanQrImage("frame")).toBe("scanQrImage");
    expect(await backend.classifyAddress("testnet", "x")).toBe("classifyAddress");
    expect(await backend.routeLink("testnet", "dash:x")).toBe("routeLink");
    await expect(backend.draftBroadcast(1, 2)).rejects.toMatchObject({ code: "vault.locked" });
    expect(asked).toEqual(["scanQrImage", "classifyAddress", "routeLink"]);
  });

  it("lets a first run read and make its network choice through a gate that never opened (#1867)", async () => {
    resetWalletGate(true);
    const asked: string[] = [];
    const ask = (name: string) => async () => (asked.push(name), name);
    const backend = guardWhileLocked({ networkChoice: ask("networkChoice"), switchNetwork: ask("switchNetwork"), listWallets: ask("listWallets") } as unknown as Backend);
    expect(await backend.networkChoice()).toBe("networkChoice");
    expect(await backend.switchNetwork("testnet")).toBe("switchNetwork");
    await expect(backend.listWallets()).rejects.toMatchObject({ code: "vault.locked" });
    expect(asked).toEqual(["networkChoice", "switchNetwork"]);
  });

  it("lets Quit and Restart through a gate that never opened, as on a refused or held store", async () => {
    resetWalletGate(true);
    const asked: string[] = [];
    const ask = (name: string) => async () => (asked.push(name), null);
    const backend = guardWhileLocked({ quitApp: ask("quitApp"), restartApp: ask("restartApp"), balance: ask("balance") } as unknown as Backend);
    await expect(backend.balance("w")).rejects.toMatchObject({ code: "vault.locked" });
    expect(await backend.quitApp()).toBeNull();
    expect(await backend.restartApp()).toBeNull();
    expect(asked).toEqual(["quitApp", "restartApp"]);
  });

  it("knows from just before each call that locks the wallet that a lock is under way, and from no other call", async () => {
    const during: [string, boolean][] = [];
    const ask = (name: string) => () => (during.push([name, lockAsked()]), new Promise(() => undefined));
    for (const [name, ...args] of [["lock"], ["autoLock"], ["quitApp"], ["restartApp"], ["restartToUpdate"], ["encryptVault", "p", "g"], ["consoleExecute", "w", " walletlock"], ["consoleExecute", "w", "getbalance"], ["balance", "w"]] as const) {
      const client = new QueryClient();
      const backend = guardWhileLocked({ [name]: ask(name) } as unknown as Backend) as unknown as Record<string, (...a: unknown[]) => Promise<unknown>>;
      expect(lockAsked()).toBe(false);
      void backend[name](...args).catch(() => undefined);
      closeWalletGate(client);
      expect(lockAsked()).toBe(false);
      resetWalletGate();
    }
    expect(during).toEqual([["lock", true], ["autoLock", true], ["quitApp", true], ["restartApp", true], ["restartToUpdate", true], ["encryptVault", true], ["consoleExecute", true], ["consoleExecute", false], ["balance", false]]);
  });

  it("a lock without an answer fails after a while, a first passphrase after longer, a restart never, and all end unknown", async () => {
    vi.useFakeTimers();
    const ends: string[] = [];
    const stop = subscribeLockEnd((how) => ends.push(how));
    try {
      const said: string[] = [];
      const backend = guardWhileLocked({ lock: () => new Promise(() => undefined), restartToUpdate: () => new Promise(() => undefined), encryptVault: () => new Promise(() => undefined) } as unknown as Backend);
      backend.encryptVault("p", "g").catch((e) => said.push(lockUnanswered(e) ? "passphrase unanswered" : "other"));
      backend.lock().catch((e) => said.push(lockUnanswered(e) ? "unanswered" : "other"));
      backend.restartToUpdate().catch(() => said.push("restart"));
      await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS - 1);
      expect(said).toEqual([]);
      expect(lockAsked()).toBe(true);
      await vi.advanceTimersByTimeAsync(1);
      expect(said).toEqual(["unanswered"]);
      expect(ends).toEqual(["unknown", "unknown"]);
      await vi.advanceTimersByTimeAsync(ENCRYPT_ANSWER_MS - LOCK_ANSWER_MS - 1);
      expect(ends).toHaveLength(2);
      expect(lockAsked()).toBe(true);
      await vi.advanceTimersByTimeAsync(1);
      expect(said).toEqual(["unanswered", "passphrase unanswered"]);
      expect(ends).toEqual(["unknown", "unknown", "unknown"]);
      expect(lockAsked()).toBe(false);
    } finally {
      stop();
      vi.useRealTimers();
    }
  });

  it("a lock asked for while the status is only being read has its time limit too", async () => {
    vi.useFakeTimers();
    try {
      const client = new QueryClient();
      confirmLockState(client, () => new Promise(() => undefined));
      const asked: string[] = [];
      const ask = (name: string) => () => (asked.push(name), new Promise(() => undefined));
      const backend = guardWhileLocked({ lock: ask("lock"), autoLock: ask("autoLock"), balance: ask("balance") } as unknown as Backend);
      const said: boolean[] = [];
      backend.lock().catch((e) => said.push(lockUnanswered(e)));
      backend.autoLock().catch((e) => said.push(lockUnanswered(e)));
      await expect(backend.balance("w")).rejects.toMatchObject({ code: "vault.locked" });
      expect([asked, lockAsked()]).toEqual([["lock", "autoLock"], true]);
      await vi.advanceTimersByTimeAsync(LOCK_ANSWER_MS);
      expect([said, lockAsked()]).toEqual([[true, true], false]);
    } finally {
      disposeConfirm();
      vi.useRealTimers();
    }
  });

  it("lets the refused open's restore and recover calls and Report a problem through a gate that never opened", async () => {
    resetWalletGate(true);
    const asked: string[] = [];
    const ask = (name: string, answer: unknown = null) => async () => (asked.push(name), answer);
    const backend = guardWhileLocked({
      restoreAvailable: ask("restoreAvailable", true),
      requestRestore: ask("requestRestore"),
      keepCurrentFiles: ask("keepCurrentFiles"),
      cancelRestore: ask("cancelRestore"),
      recoverInFreshFolder: ask("recoverInFreshFolder"),
      openProjectLink: ask("openProjectLink"),
      contactPay: ask("contactPay"),
    } as unknown as Backend);
    await expect(backend.contactPay("w", "i", "c", {} as never, "g")).rejects.toMatchObject({ code: "vault.locked" });
    expect(await backend.restoreAvailable()).toBe(true);
    expect(await backend.requestRestore()).toBeNull();
    expect(await backend.keepCurrentFiles()).toBeNull();
    expect(await backend.cancelRestore()).toBeNull();
    expect(await backend.recoverInFreshFolder()).toBeNull();
    expect(await backend.openProjectLink("issues")).toBeNull();
    expect(asked).toEqual(["restoreAvailable", "requestRestore", "keepCurrentFiles", "cancelRestore", "recoverInFreshFolder", "openProjectLink"]);
  });

  it("stays closed from the start until a status says the vault is not locked", () => {
    resetWalletGate(true);
    const client = new QueryClient();
    const stop = followLockStatus(client);
    expect(walletGateClosed()).toBe(true);
    seedLockStatus(client, STATUS, lockGeneration());
    expect(walletGateClosed()).toBe(false);
    stop();
  });

  it("keeps closed when the network's opening status was read before a lock event", () => {
    resetWalletGate(true);
    const client = new QueryClient();
    const stop = followLockStatus(client);
    const since = lockGeneration();
    lockStateChanged();
    closeWalletGate(client);
    seedLockStatus(client, STATUS, since);
    expect(walletGateClosed()).toBe(true);
    expect(client.getQueryData(keys.lockStatus)).toBeUndefined();
    stop();
  });

  it("does not close for a lock call that answers after a newer unlock", () => {
    const client = new QueryClient();
    client.setQueryData(keys.lockStatus, STATUS);
    const stop = followLockStatus(client);
    const since = lockGeneration();
    lockStateChanged();
    closeWalletGate(client);
    lockStateChanged();
    seedLockStatus(client, STATUS, lockGeneration());
    expect(walletGateClosed()).toBe(false);
    closeWalletGate(client, since);
    expect(walletGateClosed()).toBe(false);
    const now = lockGeneration();
    closeWalletGate(client, now);
    expect(walletGateClosed()).toBe(true);
    stop();
  });

  it("reads the status again when the lock state changed during the read", async () => {
    const answers: LockStatus[] = [STATUS, { ...STATUS, state: "locked" }];
    let reads = 0;
    const status = await freshLockStatus(async () => {
      const s = answers[reads++];
      if (reads === 1) lockStateChanged();
      return s;
    });
    expect(reads).toBe(2);
    expect(status.state).toBe("locked");
  });

  /** A wallet command through the guard, and what reached the engine. */
  const guarded = () => {
    const asked: string[] = [];
    const backend = guardWhileLocked({ balance: async () => (asked.push("balance"), 1) } as unknown as Backend);
    return { asked, balance: () => backend.balance("w").catch((e: unknown) => e) };
  };
  /** A status read answered or refused by the test, one call at a time. */
  const reads = () => {
    const calls: { answer: (s: LockStatus) => void; fail: (e: unknown) => void }[] = [];
    const read = () => new Promise<LockStatus>((answer, fail) => calls.push({ answer, fail }));
    return { calls, read };
  };

  /** Lets the replies already given reach the gate. */
  const settle = () => vi.advanceTimersByTimeAsync(0);
  const withTimers = (body: () => Promise<void>) => async () => {
    vi.useFakeTimers();
    try {
      await body();
      disposeConfirm();
    } finally {
      vi.useRealTimers();
    }
  };

  it(
    "lost events close the gate and forget the wallet at once, refuse commands without reading again, and open on a read that succeeds",
    withTimers(async () => {
      const client = new QueryClient();
      client.setQueryData(keys.lockStatus, STATUS);
      client.setQueryData(keys.balance("w"), "x");
      const stop = followLockStatus(client);
      const { asked, balance } = guarded();
      const { calls, read } = reads();
      confirmLockState(client, read);
      expect(walletGateClosed()).toBe(true);
      expect(client.getQueryData(keys.balance("w"))).toBeUndefined();
      expect(client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("locked");
      expect(refusedWhileLocked(await balance())).toBe(true);
      expect(asked).toEqual([]);
      expect(calls).toHaveLength(1);
      calls[0].answer(STATUS);
      await settle();
      expect(walletGateClosed()).toBe(false);
      expect(lockUnconfirmed()).toBe(false);
      expect(await balance()).toBe(1);
      expect(asked).toEqual(["balance"]);
      stop();
    }),
  );

  it(
    "7: a read that never settles fails at its deadline, the gate stays closed, the next read comes after the wait, and the late reply is ignored",
    withTimers(async () => {
      const client = new QueryClient();
      client.setQueryData(keys.lockStatus, STATUS);
      const { calls, read } = reads();
      confirmLockState(client, read);
      await vi.advanceTimersByTimeAsync(CONFIRM_DEADLINE_MS - 1);
      expect(calls).toHaveLength(1);
      await vi.advanceTimersByTimeAsync(1);
      expect(walletGateClosed()).toBe(true);
      expect(calls).toHaveLength(1);
      await vi.advanceTimersByTimeAsync(CONFIRM_RETRY_MS);
      expect(calls).toHaveLength(2);
      calls[0].answer(STATUS);
      await settle();
      expect(walletGateClosed()).toBe(true);
      expect(lockUnconfirmed()).toBe(true);
      calls[1].answer(STATUS);
      await settle();
      expect(walletGateClosed()).toBe(false);
    }),
  );

  it(
    "7: failed reads wait twice as long each time up to the cap, and no command, event or further loss cuts a wait short",
    withTimers(async () => {
      const client = new QueryClient();
      const { balance } = guarded();
      const { calls, read } = reads();
      confirmLockState(client, read);
      let wait = CONFIRM_RETRY_MS;
      for (let i = 0; i < 8; i++) {
        calls[i].fail(new Error("no answer"));
        await vi.advanceTimersByTimeAsync(wait - 1);
        expect(refusedWhileLocked(await balance())).toBe(true);
        confirmLockState(client, read);
        expect(calls).toHaveLength(i + 1);
        await vi.advanceTimersByTimeAsync(1);
        expect(calls).toHaveLength(i + 2);
        wait = Math.min(CONFIRM_RETRY_MAX_MS, wait * 2);
      }
      expect(wait).toBe(CONFIRM_RETRY_MAX_MS);
      expect(walletGateClosed()).toBe(true);
    }),
  );

  it(
    "7: lost events while closed, the read failing and then succeeding unlocked, open the gate",
    withTimers(async () => {
      resetWalletGate(true);
      const client = new QueryClient();
      const { calls, read } = reads();
      confirmLockState(client, read);
      calls[0].fail(new Error("no answer"));
      await vi.advanceTimersByTimeAsync(CONFIRM_RETRY_MS);
      expect(walletGateClosed()).toBe(true);
      calls[1].answer(STATUS);
      await settle();
      expect(walletGateClosed()).toBe(false);
      expect(client.getQueryData(keys.lockStatus)).toEqual(STATUS);
    }),
  );

  it(
    "8: an unlocked reply whose generation a lock moved before it lands is read again, and the gate stays closed",
    withTimers(async () => {
      const client = new QueryClient();
      client.setQueryData(keys.lockStatus, STATUS);
      const stop = followLockStatus(client);
      const { calls, read } = reads();
      confirmLockState(client, read);
      // The reply is in, and a lock completes before the gate hears of it.
      calls[0].answer(STATUS);
      lockStateChanged();
      closeWalletGate(client);
      await settle();
      expect(walletGateClosed()).toBe(true);
      expect(calls).toHaveLength(2);
      calls[1].answer({ ...STATUS, state: "locked" });
      await settle();
      expect(walletGateClosed()).toBe(true);
      expect(lockUnconfirmed()).toBe(false);
      expect(client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("locked");
      stop();
    }),
  );

  it("8: a status query accepted before a lock and written after it does not open the gate", async () => {
    resetWalletGate(true);
    const client = new QueryClient();
    const stop = followLockStatus(client);
    const status = await freshLockStatus(async () => STATUS);
    closeWalletGate(client);
    client.setQueryData(keys.lockStatus, status);
    expect(walletGateClosed()).toBe(true);
    stop();
  });

  it("5: a lock state change between a status read's acceptance and the query's write opens nothing, and a read begun since does", async () => {
    resetWalletGate(true);
    const client = new QueryClient();
    const stop = followLockStatus(client);
    let reads = 0;
    const read = async () => (reads++, STATUS);
    // freshLockStatus accepts the reply in its generation; the engine's event lands before the query writes it.
    await client.fetchQuery({ queryKey: keys.lockStatus, queryFn: () => freshLockStatus(read).then((s) => (lockStateChanged(), s)) });
    expect(reads).toBe(1);
    expect(client.getQueryData<LockStatus>(keys.lockStatus)?.state).toBe("unlocked");
    expect(walletGateClosed()).toBe(true);
    expect(client.getQueryState(keys.lockStatus)?.isInvalidated).toBe(true);
    await client.fetchQuery({ queryKey: keys.lockStatus, queryFn: () => freshLockStatus(read) });
    expect(reads).toBe(2);
    expect(walletGateClosed()).toBe(false);
    stop();
  });

  it(
    "9: a newer loss during a read is answered by a read begun after it, never two at once",
    withTimers(async () => {
      const client = new QueryClient();
      client.setQueryData(keys.lockStatus, STATUS);
      const { calls, read } = reads();
      confirmLockState(client, read);
      confirmLockState(client, read);
      expect(calls).toHaveLength(1);
      calls[0].answer(STATUS);
      await settle();
      expect(walletGateClosed()).toBe(true);
      expect(calls).toHaveLength(2);
      calls[1].answer(STATUS);
      await settle();
      expect(walletGateClosed()).toBe(false);
    }),
  );

  it(
    "9: a status read since the loss opens the gate and ends the confirmation; its own late reply then counts for nothing",
    withTimers(async () => {
      const client = new QueryClient();
      client.setQueryData(keys.lockStatus, STATUS);
      const stop = followLockStatus(client);
      const { calls, read } = reads();
      confirmLockState(client, read);
      seedLockStatus(client, STATUS, lockGeneration());
      expect(walletGateClosed()).toBe(false);
      expect(lockUnconfirmed()).toBe(false);
      calls[0].answer({ ...STATUS, state: "locked" });
      await settle();
      expect(walletGateClosed()).toBe(false);
      expect(vi.getTimerCount()).toBe(0);
      stop();
    }),
  );

  it(
    "9: the confirmation ends with its bridge: no timer is left, and a reply after opens nothing",
    withTimers(async () => {
      const client = new QueryClient();
      const { calls, read } = reads();
      confirmLockState(client, read);
      calls[0].fail(new Error("no answer"));
      await settle();
      expect(vi.getTimerCount()).toBe(1);
      disposeConfirm();
      expect(vi.getTimerCount()).toBe(0);
      expect(lockUnconfirmed()).toBe(false);
      confirmLockState(client, read);
      disposeConfirm();
      calls[1].answer(STATUS);
      await settle();
      expect(walletGateClosed()).toBe(true);
      expect(vi.getTimerCount()).toBe(0);
    }),
  );

  it(
    "marks lockUnconfirmed before closeWalletGate notifies cache and gate subscribers during confirmLockState",
    withTimers(async () => {
      const client = new QueryClient();
      client.setQueryData(keys.lockStatus, STATUS);
      const seenDuringCache: boolean[] = [];
      const seenDuringGate: boolean[] = [];
      const unsubCache = client.getQueryCache().subscribe((e) => {
        if (e.query.queryKey[0] === keys.lockStatus[0]) seenDuringCache.push(lockUnconfirmed());
      });
      const unsubGate = subscribeWalletGate(() => {
        seenDuringGate.push(lockUnconfirmed());
      });
      const { calls, read } = reads();
      confirmLockState(client, read);
      expect(seenDuringCache).toEqual([true]);
      expect(seenDuringGate).toEqual([true]);
      calls[0].answer(STATUS);
      await settle();
      unsubCache();
      unsubGate();
    }),
  );

  it("answers the wallets' names while locked, and nothing else of them", async () => {
    const client = new QueryClient();
    const account = { walletId: "w", index: 1, walletName: "Main" };
    const names = [
      { walletId: "w", name: "Main", customName: null, dpnsUsername: null, account: null },
      { walletId: "a", name: "Account 2", customName: null, dpnsUsername: null, account },
    ];
    const backend = guardWhileLocked({ listWallets: async () => names, walletNames: async () => names } as unknown as Backend);
    closeWalletGate(client);
    await expect(backend.listWallets()).rejects.toMatchObject({ code: "vault.locked" });
    expect(await walletNamesForRecovery(backend)).toEqual([{ walletId: "w", name: "Main", accounts: ["a"] }]);
    expect(await walletIdsPastLock(backend)).toEqual(["w", "a"]);
    // Its wallet is closed: still the one whose phrase keeps the account.
    const second = { ...names[1], walletId: "b", account: { ...account, index: 2 } };
    const closed = { walletNames: async () => [names[1], second] } as unknown as Backend;
    expect(await walletNamesForRecovery(closed)).toEqual([{ walletId: "w", name: "Main", accounts: ["a", "b"] }]);
  });

  it("takes dw-app's refusal for its own: neither command ran", () => {
    expect(refusedWhileLocked({ code: "vault.locked", message: "the wallet is locked", data: { kind: "lockGate" } })).toBe(true);
    expect(refusedWhileLocked({ code: "vault.locked", message: "", data: null })).toBe(false);
  });

  it("asks a locked wallet only for what dw-app answers", async () => {
    const sent: string[] = [];
    vi.stubGlobal("window", globalThis);
    mockIPC((command) => (sent.push(command), null));
    const backends = [new IpcBackend("tauri"), new IpcBackend("fixture")];
    for (const backend of backends)
      for (const name of LOCKED_COMMANDS) {
        const call = (backend as unknown as Record<string, (...args: string[]) => Promise<unknown>>)[name];
        await call.call(backend, "a", "b", "c", "d", "e").catch(() => undefined);
      }
    clearMocks();
    vi.unstubAllGlobals();
    expect(sent.length).toBeGreaterThan(LOCKED_COMMANDS.size);
    expect(sent.filter((command) => !(ANSWERED as readonly string[]).includes(command))).toEqual([]);
  });
});
