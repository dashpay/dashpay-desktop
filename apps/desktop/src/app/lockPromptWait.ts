// After a lock the user asked for (Lock wallet, the header's lock, its shortcut), the lock screen
// waits for a tap on its unlock control: the phone's prompt does not start by itself, so a face in
// front of the phone does not open the wallet again at once. It starts by itself, as before, at
// app start, after an automatic lock, and once the user has left the app and come back
// (docs/design/MOBILE-UNLOCK.md, "Lock screen"). Kept in memory only, so a restart asks.
//
// Whatever its value, it only ever holds back a prompt the lock screen would otherwise start: a
// tap asks as before, and no attempt, wait or counter changes.

let waits = false;
const listeners = new Set<() => void>();

function set(next: boolean) {
  if (waits === next) return;
  waits = next;
  for (const listener of listeners) listener();
}

/** The vault locked; `manual`: the user asked for it. */
export function lockedBy(source: "manual" | "auto") {
  set(source === "manual");
}

/** The user left the app, or the wallet opened: the next lock screen asks by itself again. */
export function promptMayStart() {
  set(false);
}

/** The lock screen waits for a tap before it starts the phone's prompt. */
export function promptWaitsForTap(): boolean {
  return waits;
}

export function subscribePromptWait(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}
