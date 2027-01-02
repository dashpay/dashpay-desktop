// The renderer's lock gate: closed at start until a status says the vault is not locked, and from
// the moment the vault locks (its `vaultLockState` event, or the renderer's own lock answered)
// until a status read since says so again. While it is closed the shell shows no wallet view, the
// cache keeps only the lock screen's own reads, wallet toasts are held, and the backend refuses
// every command but the ones the locked window needs (`guardWhileLocked`), so no wallet read
// starts in between.
//
// A lock this page asks for (Lock, Auto-Lock, the console's `walletlock`, a first passphrase, a quit or
// a restart) is known from just before its call goes out (`lockAsked`): the wallet's events wait from
// then on (events.ts), until the wallet has locked, the call failed, or nothing answered in
// `LOCK_ANSWER_MS` (`ENCRYPT_ANSWER_MS` for a first passphrase) and the status is read.
//
// Every report of the lock state counts against one generation, bumped by each change the engine
// announces (its events, a lock answered) and by a lost event queue: a status read, the network's
// opening status or a lock's answer from before a newer change is never applied.
//
// A lost event queue may have held a lock, so it closes the gate as a lock does, and only a status
// read that succeeds opens it again (`confirmLockState`):
// - each read has a token and a deadline: a reply after its deadline, or to a read superseded, is
//   ignored, and a failure or a deadline never opens the gate but schedules the next read, after a
//   wait that doubles up to `CONFIRM_RETRY_MAX_MS`, which nothing cuts short;
// - a status opens the gate only in the generation it was read in, checked in the same step that
//   writes it and opens the gate; a status from before a change is read again;
// - a newer loss while a read is under way is answered by a read begun after it, and the bridge
//   that started the confirmation ends it with its timers (`disposeConfirm`).

import { useSyncExternalStore } from "react";
import type { QueryClient, QueryKey } from "@tanstack/react-query";
import { holdWalletToasts } from "../components/toast";
import { groupName, phraseWallet, walletGroups } from "../format/accounts";
import { walletDisplayName } from "../format/walletName";
import type { Backend } from "./backend";
import type { AppError, LockStatus } from "./generated/types";
import type { IpcBackend } from "./tauri";
import { keys } from "./queries";

// Read when first asked: queries.ts imports this module too.
let kept: Set<unknown> | undefined;

export const keptWhileLocked = (key: QueryKey): boolean => {
  if (key[0] === keys.receiveAddress("_")[0]) return key.length === 3 && key[2] === keys.receiveAddress("_")[2];
  return (kept ??= new Set<unknown>([keys.network[0], keys.lockStatus[0], keys.quickUnlockProvider[0], keys.lastLockReport[0], keys.lockReconcile[0], keys.lockDrain[0], keys.upgradeNotice[0], keys.deviceUnlock[0]])).has(key[0]);
};

/** Removes every query the lock screen does not read. A read still under way is cancelled with
 * its query, so its answer lands nowhere. */
export function forgetWalletContent(client: QueryClient) {
  client.removeQueries({ predicate: (q) => !keptWhileLocked(q.queryKey) });
}

let closed = true;
let generation = 0;
/** Locks that are known; a gate closed only until the status is read again is none. */
let locks = 0;
/** The generation the cached status was read in: it opens the gate only while that is current. */
let statusGeneration = -1;
holdWalletToasts(true);
const listeners = new Set<() => void>();
const notify = () => listeners.forEach((l) => l());

export const walletGateClosed = (): boolean => closed;

export const lockCount = (): number => locks;

/** How a lock this page asked for ended: the wallet locked, it did not, or nothing says which. */
export type LockEnd = "locked" | "failed" | "unknown";
/** Ends each lock this page asked for. */
const askedLocks = new Set<(how: LockEnd) => void>();
const lockEndListeners = new Set<(how: LockEnd) => void>();

const lockedListeners = new Set<() => void>();

/** Calls `l` each time the wallet is known to have locked, whoever locked it and whether or not a lock's call has
 * answered. Returns the undo. */
export function subscribeLocked(l: () => void): () => void {
  lockedListeners.add(l);
  return () => void lockedListeners.delete(l);
}

/** Whether this page has asked for a lock and does not know yet how it ended. */
export const lockAsked = (): boolean => askedLocks.size > 0;

export function subscribeLockEnd(l: (how: LockEnd) => void): () => void {
  lockEndListeners.add(l);
  return () => void lockEndListeners.delete(l);
}

/** How long a lock may take before the status is read instead. */
export const LOCK_ANSWER_MS = 10_000;
/** The same for a first passphrase, whose sheet waits for it. */
export const ENCRYPT_ANSWER_MS = 60_000;

const UNANSWERED: AppError = { code: "internal", message: "The lock did not answer.", data: null };
/** A lock without an answer in time: the status is read (events.ts), and what it answers later counts for nothing. */
export const lockUnanswered = (e: unknown): boolean => e === UNANSWERED;

/** Calls `ask`, `command`'s, which locks the wallet: `lockAsked` from just before it goes out until its end is known.
 * One that ends the app, or the console's, may take longer to answer without failing here. */
function askLock(command: string, ask: () => Promise<unknown>): Promise<unknown> {
  return new Promise((settle, fail) => {
    const end = (how: LockEnd) => {
      if (!askedLocks.delete(end)) return;
      clearTimeout(timer);
      lockEndListeners.forEach((l) => l(how));
    };
    const timer = setTimeout(() => {
      if (LOCKS.has(command) || command === ENCRYPT) fail(UNANSWERED);
      end("unknown");
    }, command === ENCRYPT ? ENCRYPT_ANSWER_MS : LOCK_ANSWER_MS);
    askedLocks.add(end);
    // The caller hears the answer first: a lock's closes the gate.
    const answered = (how: LockEnd) => void setTimeout(() => end(how));
    let answer: Promise<unknown>;
    try {
      answer = ask();
    } catch (e) {
      answer = Promise.reject(e);
    }
    answer.then(
      (value) => {
        settle(value);
        if (!LEAVES.has(command)) answered("unknown");
      },
      (e: unknown) => {
        fail(e);
        answered("failed");
      },
    );
  });
}

/** The lock state's generation: a status read, or a lock's answer, begun under another is older
 * than what the window knows. */
export const lockGeneration = (): number => generation;

/** The engine announced a lock state, or events were lost that may have: older reports go. */
export function lockStateChanged() {
  generation++;
}

/** Reads the lock status, again while the lock state changed during the read, so the status is
 * never older than the last change. */
export async function freshLockStatus(read: () => Promise<LockStatus>): Promise<LockStatus> {
  for (;;) {
    const since = generation;
    const status = await read();
    if (since === generation) {
      statusGeneration = since;
      return status;
    }
  }
}

/** The network opened with `status`, read from generation `since`: it stands for the lock status
 * unless the state changed meanwhile, when the status is read again. */
export function seedLockStatus(client: QueryClient, status: LockStatus, since: number) {
  if (since === generation) {
    statusGeneration = since;
    client.setQueryData(keys.lockStatus, status);
  } else void client.invalidateQueries({ queryKey: keys.lockStatus });
}

export function subscribeWalletGate(l: () => void): () => void {
  listeners.add(l);
  return () => void listeners.delete(l);
}

/** Settles while the wallet is unlocked: at once, or with the next unlock. */
export function whenUnlocked(): Promise<void> {
  return new Promise((settle) => {
    if (!closed) return settle();
    const stop = subscribeWalletGate(() => {
      if (closed) return;
      stop();
      settle();
    });
  });
}

export const useWalletGateClosed = (): boolean => useSyncExternalStore(subscribeWalletGate, walletGateClosed);

/** The vault locked: the gate closes at once, before anything is invalidated or read again. A
 * status read already under way may predate the lock, so it is dropped and the cached status
 * says locked until a read begun since answers. `since`: the generation a lock call began in,
 * whose answer counts only if nothing changed since (an unlock after it, say). `known`: the engine
 * said so itself, whatever status is still being read. */
export function closeWalletGate(client: QueryClient, since?: number, known = confirmation === null) {
  if (since !== undefined && since !== generation) return;
  generation++;
  if (known) locks++;
  const status = client.getQueryData<LockStatus>(keys.lockStatus);
  if (status && status.state !== "locked") {
    void client.cancelQueries({ queryKey: keys.lockStatus });
    client.setQueryData<LockStatus>(keys.lockStatus, { ...status, state: "locked" });
  }
  forgetWalletContent(client);
  if (!closed) {
    closed = true;
    holdWalletToasts(true);
    notify();
  }
  if (!known) return;
  for (const end of [...askedLocks]) end("locked");
  for (const l of [...lockedListeners]) l();
}

function openWalletGate() {
  endConfirm();
  if (!closed) return;
  closed = false;
  holdWalletToasts(false);
  notify();
}

/** The first wait before a failed confirming read is tried again, and the longest. */
export const CONFIRM_RETRY_MS = 1_000;
export const CONFIRM_RETRY_MAX_MS = 30_000;
/** How long a confirming read may take before it counts as failed. */
export const CONFIRM_DEADLINE_MS = 10_000;

/** A lost event queue's status still to be read: how, and for which cache. */
let confirmation: { client: QueryClient; read: () => Promise<LockStatus>; failures: number } | null = null;
/** The read under way: its token, and the timer of its deadline. */
let inflight: { token: number; deadline: ReturnType<typeof setTimeout> } | null = null;
let retry: ReturnType<typeof setTimeout> | undefined;
let tokens = 0;

function endConfirm() {
  confirmation = null;
  if (inflight) clearTimeout(inflight.deadline);
  inflight = null;
  clearTimeout(retry);
  retry = undefined;
}

function startRead() {
  const c = confirmation;
  if (!c || inflight || retry !== undefined) return;
  const token = ++tokens;
  const since = generation;
  inflight = { token, deadline: setTimeout(() => finish(token, since, null), CONFIRM_DEADLINE_MS) };
  let reply: Promise<LockStatus>;
  try {
    reply = c.read();
  } catch {
    reply = Promise.reject(new Error("lock status unreadable"));
  }
  reply.then(
    (status) => finish(token, since, status),
    () => finish(token, since, null),
  );
}

/** Read `token`, begun in generation `since`, answered `status`, or failed or ran out of time. */
function finish(token: number, since: number, status: LockStatus | null) {
  if (inflight?.token !== token) return;
  clearTimeout(inflight.deadline);
  inflight = null;
  const c = confirmation;
  if (!c) return;
  if (status && since === generation) {
    endConfirm();
    statusGeneration = since;
    c.client.setQueryData(keys.lockStatus, status);
    if (status.state === "locked") closeWalletGate(c.client);
    else openWalletGate();
  } else if (status) startRead();
  else {
    c.failures++;
    retry = setTimeout(() => {
      retry = undefined;
      startRead();
    }, Math.min(CONFIRM_RETRY_MAX_MS, CONFIRM_RETRY_MS * 2 ** (c.failures - 1)));
  }
}

/** Events were lost, a lock among them perhaps: the gate closes as for a lock, and opens only once
 * a status read begun since succeeds and says the vault is not locked. */
export function confirmLockState(client: QueryClient, read: () => Promise<LockStatus>) {
  // Mark unconfirmed before closing the gate so subscribers triggered by the provisional `locked`
  // status see `lockUnconfirmed() === true`. A read under way began before this loss: its answer
  // is from an older generation, so the next read starts when it ends.
  if (confirmation) Object.assign(confirmation, { client, read });
  else confirmation = { client, read, failures: 0 };
  closeWalletGate(client);
  startRead();
}

/** The bridge that confirms goes: its reads answer nothing and its timers stop. */
export function disposeConfirm() {
  endConfirm();
}

/** Whether the status is still to be read, after lost events, a lock without an answer or a lookup refused as locked. */
export const lockUnconfirmed = (): boolean => confirmation !== null;

/** Keeps the gate on the cached lock status: it opens only once a status read in the current
 * generation says the vault is not locked; an older one is read again. Returns the unsubscribe. */
export function followLockStatus(client: QueryClient): () => void {
  const apply = () => {
    const status = client.getQueryData<LockStatus>(keys.lockStatus);
    if (!status) return;
    if (status.state === "locked") closeWalletGate(client);
    else if (statusGeneration === generation) openWalletGate();
    else void client.invalidateQueries({ queryKey: keys.lockStatus });
  };
  apply();
  return client.getQueryCache().subscribe((e) => {
    if (e.type === "updated" && e.action.type === "success" && e.query.queryKey[0] === keys.lockStatus[0]) apply();
  });
}

/** What the locked window may ask: the window and its settings, the lock, the unlock and the lock
 * report, Forgot passphrase, links and the menus, the calls that end what a lock cut short, and the
 * actions of the screens shown when the network's data can't be opened (the gate never opens there: no
 * lock status is read): Quit, Restart, Report a problem and the restore's calls, which run before the
 * stores open and touch no keys or funds. A first run reads the network choice and makes it
 * before any network is open, so no lock status is read and the gate stays closed: the switch
 * itself opens the chosen network and closes the vault of the one it leaves (issue 1867).
 * Scan to pay reads a QR code on the lock screen: the image's decoder and an address's class read
 * nothing of a wallet, and a link's routing is the intake an OS link gets while locked. */
export const LOCKED_COMMANDS: ReadonlySet<string> = new Set<keyof IpcBackend>([
  "launchInfo",
  "openNetwork",
  "networkChoice",
  "switchNetwork",
  "uiSettings",
  "setUiSettings",
  "lockStatus",
  "lock",
  "unlock",
  "quickUnlockProvider",
  "quickUnlock",
  "unlockMixingOnly",
  // A PIN the phone dropped is set again from the lock screen, behind the PIN's biometric prompt:
  // an unlock path like the biometric unlock above. dw-app refuses it for any PIN that still works
  // and returns no secret.
  "resetPinWithBiometric",
  "deviceUnlockStatus",
  // Forgot's new credential on the lock screen asks whether a new PIN can be kept: a throwaway
  // item no wallet holds, written and deleted; it reads and returns nothing of a wallet.
  "deviceUnlockPinProbe",
  "lastLockReport",
  "leases",
  "dispatchStatus",
  // A restore's answer about its download, given or taken back around a lock: it holds or starts the sync only.
  "syncWait",
  "answerWifi",
  "wifiImportEnded",
  "checkMnemonic",
  "recoverWithMnemonic",
  // A phone lost the key: an empty vault takes the place of one nothing opens. Returns no secret.
  "startOver",
  // The wallets' ids and names: Forgot passphrase's choice, and the wallet a tapped notification names.
  "walletNames",
  "takeLinks",
  "shellSync",
  "openReleasesPage",
  "endFlow",
  "revokeGrant",
  "draftAbandon",
  "closeDraft",
  "bitrefillGiftCardCancelSignIn",
  // A phone's copy of a file it picked may hold keys: a lock ends its import, and the copy goes.
  "forgetPickedFile",
  // The sheet that showed a recovery phrase closes with the lock: dw-app forgets its unanswered check too.
  "dropPhraseCheck",
  "quitApp",
  "restartApp",
  "openProjectLink",
  "restoreAvailable",
  "requestRestore",
  "keepCurrentFiles",
  "cancelRestore",
  "finishWithoutPlatform",
  "currentReceiveAddress",
  "buildPaymentUri",
  "qrMatrix",
  "recoverInFreshFolder",
  "scanQrImage",
  "classifyAddress",
  "routeLink",
]);

/** The backend's own members that ask the engine nothing. */
const NOT_COMMANDS: ReadonlySet<string> = new Set<keyof IpcBackend>(["onEvent", "onShellEvent", "now"]);

const LOCKED: AppError = { code: "vault.locked", message: "The wallet is locked.", data: { kind: "lockGate" } };

/** A command the lock gate refused, here or in dw-app (`locked.rs`): it never ran. */
export const refusedWhileLocked = (e: unknown): boolean => (e as Partial<AppError> | null)?.data?.kind === "lockGate";

const UNGUARDED = Symbol("unguarded");

const LOCKS: ReadonlySet<string> = new Set<keyof IpcBackend>(["lock", "autoLock"]);
/** The app ends with these, and the wallet locks on the way: their answer says nothing of the lock. */
const LEAVES: ReadonlySet<string> = new Set<keyof IpcBackend>(["quitApp", "restartApp", "restartToUpdate"]);
const CONSOLE: keyof IpcBackend = "consoleExecute";
/** A first passphrase leaves the wallet locked. */
const ENCRYPT: keyof IpcBackend = "encryptVault";
const locksWallet = (command: string, args: unknown[]): boolean =>
  LOCKS.has(command) || LEAVES.has(command) || command === ENCRYPT || (command === CONSOLE && /^\s*walletlock\b/i.test(String(args[1])));

/** `backend`, refusing every command outside `LOCKED_COMMANDS` while the gate is closed, without
 * asking the engine. */
export function guardWhileLocked<B extends Backend>(backend: B): B {
  return new Proxy(backend, {
    get(target, prop, receiver) {
      if (prop === UNGUARDED) return target;
      const value = Reflect.get(target, prop, receiver);
      if (typeof value !== "function" || typeof prop !== "string" || NOT_COMMANDS.has(prop)) return value;
      const whileLocked = LOCKED_COMMANDS.has(prop);
      if (whileLocked && !LOCKS.has(prop) && !LEAVES.has(prop)) return value;
      return (...args: unknown[]) => {
        // Closed only until the status is read, the wallet may be open: a lock is asked for as ever.
        if (closed && !(confirmation !== null && LOCKS.has(prop))) return whileLocked ? value.apply(target, args) : Promise.reject(LOCKED);
        return locksWallet(prop, args) ? askLock(prop, () => value.apply(target, args) as Promise<unknown>) : value.apply(target, args);
      };
    },
  });
}

/** The ids of the wallets this network holds, also while locked (a tapped notification, which
 * opens behind the lock screen). */
export async function walletIdsPastLock(backend: Pick<Backend, "walletNames">): Promise<string[]> {
  return (await backend.walletNames()).map((w) => w.walletId);
}

/** The wallets Forgot passphrase can name while locked: their ids and names, nothing else. An account is not
 * among them, but its wallet, open or closed: the wallet's phrase opens both, and keeps the account's keys. */
export async function walletNamesForRecovery(backend: Pick<Backend, "walletNames">): Promise<{ walletId: string; name: string; accounts: string[] }[]> {
  const names = await backend.walletNames();
  const named = new Map<string, { walletId: string; name: string; accounts: string[] }>();
  for (const { wallet, accounts } of walletGroups(names)) {
    const walletId = phraseWallet(wallet);
    const further = accounts.filter((a) => a.walletId !== walletId).map((a) => a.walletId);
    const name = wallet.account?.walletName ?? (further.length > 0 ? groupName(wallet) : walletDisplayName(wallet));
    named.set(walletId, { walletId, name, accounts: [...(named.get(walletId)?.accounts ?? []), ...further] });
  }
  return [...named.values()];
}

/** Tests: the gate as at start, or open (`closedNow` false). */
export function resetWalletGate(closedNow = false) {
  closed = closedNow;
  endConfirm();
  for (const end of [...askedLocks]) end("locked");
  statusGeneration = generation;
  holdWalletToasts(closedNow);
  notify();
}
