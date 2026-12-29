// A phone's shell lays a cover over the app as it stops (tauri-plugin-dw-device: Android
// Privacy.kt, iOS Cover.swift) and keeps it until the renderer has drawn the return, so the wallet
// as it was before leaving never shows again. The shell decides Auto-Lock before it says `front`
// (dw-app shell/mobile.rs), so the lock status read then is the one to draw: locked, the cover goes
// once the wallet gate has closed (the wallet's views are gone, the lock screen is up); otherwise
// at once. A gate a lock closed while away (not one closed until the status is read, which a
// read begun before the return could still reopen) lifts it without that read.

import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "../api/backend";
import { lockUnconfirmed, subscribeWalletGate, walletGateClosed } from "../api/lockGate";
import { device } from "./device";

/** `unconfirmed`: the gate is closed only until the status is read (`lockUnconfirmed`). */
type Gate = { closed(): boolean; subscribe(listener: () => void): () => void; unconfirmed?(): boolean };
/** Where the shell can see a return (the root's `data-dw-return`): "away" until this page hears
 * `front`, "pending" while it draws it, no mark once drawn. Each shell lifts its cover by itself
 * only for a page that heard that return's `front`. `data-dw-return-watch` says a watcher runs, so
 * no mark on a page still loading (reloaded under the cover) does not read as drawn. */
type Mark = (state: "away" | "pending" | "drawn") => void;

/** "drawn" removes only this page's own "pending": an "away" laid since (the shell covered the app) stays. */
export const markOn =
  (root: { dwReturn?: string }): Mark =>
  (state) => {
    if (state === "drawn") {
      if (root.dwReturn === "pending") delete root.dwReturn;
    } else root.dwReturn = state;
  };

const markRoot: Mark = (state) => markOn(document.documentElement.dataset)(state);

/** An unread lock status is taken as locked, and asked again, each wait longer, up to the last. */
const STATUS_RETRY_MS = 300;
const STATUS_RETRY_MAX_MS = 5_000;

/** Calls `uncover` once per return, when its frame holds nothing of the wallet that should not show;
 * `current()` says, when the frame is drawn, whether that return is still the latest. */
export function watchReturnCover(
  backend: Pick<Backend, "onShellEvent" | "lockStatus">,
  gate: Gate,
  uncover: (current: () => boolean) => void,
  mark: Mark = markRoot,
  listening: () => void = () => undefined,
): () => void {
  // After a `front`: whether the gate must be closed first; `null` while the status is read.
  let lockFirst: boolean | null = null;
  let waiting = false;
  let live = true;
  // Each presence event starts over: an answer or a frame for an earlier return is dropped.
  let generation = 0;
  const check = () => {
    if (!live || !waiting || lockFirst === null || (lockFirst && !gate.closed())) return;
    waiting = false;
    lockFirst = null;
    mark("drawn");
    const mine = generation;
    uncover(() => live && mine === generation);
  };
  const unsubscribe = gate.subscribe(check);
  const off = backend.onShellEvent((event) => {
    if (event.kind !== "presence") return;
    const mine = ++generation;
    waiting = event.state === "front";
    lockFirst = null;
    // Any other presence: not back. A `front` from before it that lands late must not read as drawn.
    if (!waiting) {
      mark("away");
      return;
    }
    mark("pending");
    // The wallet gate already closed while the app was away (a lock decided then): the frame holds
    // the lock screen and nothing of the wallet, so no status read stands between it and the lift.
    if (gate.closed() && !gate.unconfirmed?.()) {
      lockFirst = true;
      check();
      return;
    }
    const read = (wait: number): void =>
      void backend.lockStatus().then(
        (status) => {
          if (mine !== generation) return;
          lockFirst = status.state === "locked";
          check();
        },
        () => {
          if (mine !== generation) return;
          // Unread, it is taken as locked: a closed gate lifts the cover now; else ask again.
          lockFirst = true;
          check();
          if (!waiting) return;
          setTimeout(() => {
            if (live && mine === generation && waiting) read(Math.min(wait * 2, STATUS_RETRY_MAX_MS));
          }, wait);
        },
      );
    read(STATUS_RETRY_MS);
  });
  // Once the listener is in place, the shell may repeat a `front` this page missed (a reload).
  void off.then(() => live && listening(), () => undefined);
  return () => {
    live = false;
    if (waiting) mark("drawn");
    unsubscribe();
    void off.then((f) => f(), () => undefined);
  };
}

/** The shell's cover is up: from a return's first presence until this page sent `uncover` for it.
 * What would open over it (the lock screen's own prompt) waits. */
let shellCovered = false;
const coverListeners = new Set<() => void>();
function setShellCovered(covered: boolean) {
  if (shellCovered === covered) return;
  shellCovered = covered;
  for (const l of coverListeners) l();
}
const subscribeCover = (l: () => void) => {
  coverListeners.add(l);
  return () => void coverListeners.delete(l);
};
export const isShellCovered = (): boolean => shellCovered;
export const useShellCovered = (): boolean => useSyncExternalStore(subscribeCover, isShellCovered, () => false);

/** After React has committed the change the gate announced; the shell then waits for its frame. */
const afterCommit = (f: () => void) => requestAnimationFrame(() => setTimeout(f));

export function useReturnCover(backend: Pick<Backend, "onShellEvent" | "lockStatus">) {
  useEffect(() => {
    if (!device.coversReturns) return;
    // A page loaded while covered (the web content process was killed in the background and reloaded)
    // has heard no `front` yet: it must not read as drawn.
    const root = document.documentElement.dataset;
    if (root.dwReturn === undefined) root.dwReturn = "away";
    root.dwReturnWatch = "on";
    setShellCovered(true);
    const stop = watchReturnCover(
      backend,
      { closed: walletGateClosed, subscribe: subscribeWalletGate, unconfirmed: lockUnconfirmed },
      (current) =>
        afterCommit(() => {
          if (!current()) return;
          device.uncover();
          setShellCovered(false);
        }),
      (state) => {
        markRoot(state);
        if (state !== "drawn") setShellCovered(true);
      },
      () => device.pageLoaded(),
    );
    return () => {
      stop();
      delete root.dwReturnWatch;
      setShellCovered(false);
    };
  }, [backend]);
}
