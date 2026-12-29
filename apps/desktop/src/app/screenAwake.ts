// Whether the phone's shell keeps the screen on for a long catch-up (dw-app `shell::awake`), as its last
// `awake` event said (app/vaultLockGuard.ts): the sync sheet asks to keep the app open for as long.

import { useSyncExternalStore } from "react";

let on = false;
const listeners = new Set<() => void>();

export function noteScreenAwake(next: boolean) {
  if (next === on) return;
  on = next;
  for (const listener of listeners) listener();
}

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

export const useScreenAwake = (): boolean => useSyncExternalStore(subscribe, () => on, () => false);
