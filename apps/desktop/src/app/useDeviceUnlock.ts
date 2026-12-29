// The device-unlock facts for screens (app/deviceUnlock.ts, docs/design/MOBILE-UNLOCK.md).

import { useQuery, useQueryClient, type Query, type QueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DeviceUnlockStatus, LockStatus, PinProbeStatus } from "../api/generated/types";
import { keys, useBackend, useLockStatus } from "../api/queries";
import { useT } from "../i18n";
import { device, type DeviceInfo } from "./device";
import { needsItsKeys } from "./needsItsKeys";
import { isPinWallet } from "./pin";
import { monotonicMs } from "./monotonic";

export const deviceUnlockKey = (lock: LockStatus | undefined) =>
  [...keys.deviceUnlock, lock?.state ?? null, lock?.encrypted ?? null, lock?.walletsWithSecrets?.length ?? 0] as const;

/** What opens the wallet changed (a new PIN or passphrase): no screen draws from what an earlier read
 * said of the old one, so the next lock screen never shows the old PIN's dots and then the new one's. */
export function credentialChanged(client: QueryClient) {
  client.removeQueries({ queryKey: keys.deviceUnlock, type: "inactive" });
  void client.invalidateQueries({ queryKey: keys.deviceUnlock });
}

/** A PIN wallet's status without its PIN's length (the phone could not read it) is read again each
 * second, this many times in a row: until it is known a pad may draw the wrong number of dots. */
export const PIN_LENGTH_READS = 20;
/** How many reads, failed ones too, a status query had made at its last answer that needed no other. */
const readsWithLength = new WeakMap<object, number>();

/** Whether `query` is read again for the PIN's length its last answers lacked. */
export function rereadPinLength(query: Pick<Query<DeviceUnlockStatus | null>, "state">): boolean {
  const { data, dataUpdateCount, errorUpdateCount } = query.state;
  const reads = dataUpdateCount + errorUpdateCount;
  if (data?.pin && !data.keyLost && data.pinLength === undefined) return reads - (readsWithLength.get(query) ?? 0) < PIN_LENGTH_READS;
  readsWithLength.set(query, reads);
  return false;
}

/** The device-unlock status query. Read again whenever the vault's state changes; nothing is read
 * while `enabled` is false (a held sheet). */
export function useDeviceUnlockQuery(enabled = true) {
  const backend = useBackend();
  const lock = useLockStatus(enabled).data;
  return useQuery({
    queryKey: deviceUnlockKey(lock),
    queryFn: async (): Promise<DeviceUnlockStatus | null> => (backend.deviceUnlockStatus ? await backend.deviceUnlockStatus() : null),
    staleTime: 0,
    // Back in the app the PIN's wait is read again: the time away counted there, not here.
    refetchOnWindowFocus: "always",
    refetchInterval: (query) => (rereadPinLength(query) ? 1_000 : false),
    enabled,
  });
}

/** Whether this phone can keep a new app PIN, for a screen about to offer one only (onboarding's
 * protect step, Security's move to a PIN, Forgot's new credential): never the lock screen or the
 * shell, whose statuses never wait on the probe. Asked again each second while the probe is out. A
 * lasting "cannot" is read into the status too (no "set a screen lock" where that would not help). */
export function usePinProbeQuery() {
  const backend = useBackend();
  const queryClient = useQueryClient();
  return useQuery({
    queryKey: keys.pinProbe,
    queryFn: async (): Promise<PinProbeStatus | null> => {
      const answer = backend.deviceUnlockPinProbe ? await backend.deviceUnlockPinProbe() : null;
      if (answer?.pinReason != null) void queryClient.invalidateQueries({ queryKey: keys.deviceUnlock });
      return answer;
    },
    staleTime: 0,
    refetchInterval: (query) => (query.state.data?.pinUnknown === true ? 1_000 : false),
    enabled: device.info.mobile,
  });
}

/** A phone has not yet said whether the open wallet is device-protected. A credential prompt
 * waits for it, so it never draws a passphrase field and then swaps it for the device button. */
export function useDeviceProtectedUnknown(): boolean {
  return useDeviceUnlockQuery().isPending && device.info.mobile;
}

/** What the phone offers and whether the open wallet is device-protected; `null` on the desktop
 * and before the engine answers. */
export function useDeviceUnlock(enabled = true): DeviceUnlockStatus | null {
  return useDeviceUnlockQuery(enabled).data ?? null;
}

/** A new app PIN can be asked for: the build makes PIN wallets, and this device can keep one. The
 * probe says why not (`pinReason`, e.g. no secure hardware on the Android emulator) before any PIN
 * pad shows, so nobody types a PIN twice to learn it was never possible. */
export function usePinAvailable(): boolean {
  const supported = useBackend().pinSupported === true;
  const probe = usePinProbeQuery().data;
  // Only the probe's own answer offers a PIN: one not yet read, or still out (`pinUnknown`), is not
  // one this device can keep. A status's cached fields never do.
  return supported && probe != null && probe.pinUnknown !== true && probe.pinReason == null;
}

/** How long a screen waits for the phone's answer before it draws without a PIN offer: a status
 * that never comes (a wedged store call) leaves no screen blank. */
export const PIN_OFFER_WAIT_MS = 5_000;
/** Onboarding's protect step waits longer: a PIN is its default, and a healthy phone answers well
 * inside this. */
export const ONBOARDING_PIN_WAIT_MS = 15_000;

/** On a phone, whether a new PIN is offered: `"waiting"` until the probe has answered (not yet
 * read, or still out), so a screen never shows a PIN pad and then takes
 * it back; `"gaveUp"` once `waitMs` passed with no answer: no PIN offered, which is always possible
 * (a later answer may still offer one). A computer offers none and never waits. */
export function usePinOffer(waitMs = PIN_OFFER_WAIT_MS): boolean | "waiting" | "gaveUp" {
  const available = usePinAvailable();
  const query = usePinProbeQuery();
  const unknown = query.isPending || query.data?.pinUnknown === true;
  const waiting = device.info.mobile && unknown;
  const [gaveUp, setGaveUp] = useState(false);
  useEffect(() => {
    if (!waiting) return;
    const timer = setTimeout(() => setGaveUp(true), waitMs);
    return () => clearTimeout(timer);
  }, [waiting, waitMs]);
  if (!device.info.mobile) return false;
  if (unknown) return gaveUp ? "gaveUp" : "waiting";
  return available;
}

/** [`usePinOffer`] decided once, for a flow that must not change kind half way (onboarding's
 * protect step, the reset with the recovery phrase): `null` while waiting, then the first answer,
 * or `"gaveUp"`, for good. */
export function usePinOfferDecided(waitMs = PIN_OFFER_WAIT_MS): boolean | "gaveUp" | null {
  const offer = usePinOffer(waitMs);
  const decided = useRef<boolean | "gaveUp" | null>(null);
  if (decided.current === null && offer !== "waiting") decided.current = offer;
  return decided.current;
}

/** When a PIN wallet's wait (`pinWaitSecs`) ends, on [`monotonicMs`] (never the wall clock), timed
 * from the status read that reported it: every read (each refusal, each return to the app) starts
 * it afresh. `null`: no wait, or one an older read reported that is over by now. */
export function usePinWaitUntil(enabled = true): number | null {
  const query = useDeviceUnlockQuery(enabled);
  const secs = query.data?.pin ? (query.data.pinWaitSecs ?? 0) : 0;
  // eslint-disable-next-line react-hooks/exhaustive-deps -- the reading's own moment
  const readAt = useMemo(() => monotonicMs(), [query.dataUpdatedAt]);
  const end = secs > 0 ? readAt + secs * 1000 : null;
  return end !== null && end > monotonicMs() ? end : null;
}

/** After a refused PIN: reads the status again (a wait it may have started, or the PIN gone);
 * `rechecking` holds the pad until the answer is in, so no key shows enabled that would be refused.
 * `recheck` answers with the status as it then is. */
export function usePinRecheck(): { rechecking: boolean; recheck: () => Promise<DeviceUnlockStatus | null | undefined> } {
  const queryClient = useQueryClient();
  const [pending, setPending] = useState(0);
  const recheck = useCallback(async () => {
    setPending((n) => n + 1);
    try {
      await queryClient.invalidateQueries({ queryKey: ["deviceUnlock"] });
      return queryClient.getQueryData<DeviceUnlockStatus | null>(deviceUnlockKey(queryClient.getQueryData<LockStatus>(keys.lockStatus)));
    } finally {
      setPending((n) => n - 1);
    }
  }, [queryClient]);
  return { rechecking: pending > 0, recheck };
}

/** The credential prompt says itself what opens the wallet now: a new PIN, or on a PIN wallet its recovery
 * phrase. A wallet that opens with the phone's lock and whose phrase is backed up has no such prompt. */
export const saysKeyLost = (status: DeviceUnlockStatus | null | undefined): boolean => status?.newPinDue === true || (isPinWallet(status) && status?.keyLost === true);

/** The engine has not yet answered for the vault's current state. */
export function useDeviceUnlockPending(): boolean {
  return useDeviceUnlockQuery().isPending;
}

/** Whether the open wallet is device-protected, and whether a phone has yet to hear it: until then
 * a passphrase field could be the wrong thing to show. */
export function useDeviceProtection(enabled = true): { isProtected: boolean; pending: boolean } {
  const query = useDeviceUnlockQuery(enabled);
  return { isProtected: query.data?.protected === true, pending: enabled && device.info.mobile && query.isPending };
}

/** The wallets of this network open with a secret only this phone keeps (its PIN, biometric or lock):
 * a backup file would open nowhere else, so the recovery phrase is their only way back. `null` while
 * a phone has not said: nothing may then name a backup file as a way back. */
export function usePhraseOnly(): boolean | null {
  const status = useDeviceUnlockQuery().data;
  if (status === undefined && device.info.mobile) return null;
  return status?.protected === true || status?.pin === true;
}

/** How long a page waits for the wallets just added; then they count as unknown. */
const ADDED_WALLETS_WAIT_MS = 10_000;

/** Whether the file or keys that `walletIds` were just added with on a phone must be kept: `false` only once the
 * wallets, read afresh, say that a recovery phrase brings each of them back. `null` while they are read: nobody
 * may leave the page yet. What stays unknown then counts as `true`: a wallet the list lacks, a list that failed or
 * never came. */
export function useKeysAreItsBackup(walletIds: readonly string[]): boolean | null {
  const backend = useBackend();
  const asked = device.info.mobile && walletIds.length > 0;
  // A read of its own: the list on screen may still be the one from before the import.
  const list = useQuery({ queryKey: ["addedWallets", ...walletIds], queryFn: () => backend.listWallets(), staleTime: 0, gcTime: 0, enabled: asked });
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!asked || !list.isPending) return;
    const timer = setTimeout(() => setLate(true), ADDED_WALLETS_WAIT_MS);
    return () => clearTimeout(timer);
  }, [asked, list.isPending]);
  if (!asked) return false;
  if (list.isPending && !late) return null;
  const covered = (id: string) => list.data?.some((w) => w.walletId === id && !needsItsKeys(w)) === true;
  return !walletIds.every(covered);
}

/** The open wallet is device-protected: passphrase prompts become the device prompt. */
export function useDeviceProtected(enabled = true): boolean {
  return useDeviceUnlockQuery(enabled).data?.protected === true;
}

import { biometricMethod, type UnlockMethod } from "./deviceUnlock";

export { biometricIcon, biometricMethod, type UnlockMethod } from "./deviceUnlock";

export function unlockMethod(status: DeviceUnlockStatus | null, info: DeviceInfo = device.info): UnlockMethod {
  const biometric = status ? status.biometrics : info.capabilities.biometrics;
  if (!biometric) return info.os === "ios" ? "passcode" : "screenLock";
  return biometricMethod(info);
}

/** The open wallet's unlock method, named for a sentence ("Face ID", "passcode"). */
export function useUnlockMethodName(): string {
  const t = useT();
  return t(`lock.method.${unlockMethod(useDeviceUnlock())}`);
}
