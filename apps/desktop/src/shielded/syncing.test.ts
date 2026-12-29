import { describe, expect, it } from "vitest";
import type { ShieldedStatus, ShieldedSyncInfo } from "../api/generated/types";
import { SHIELDED_SCAN_POLL_MS, shieldedBindable, shieldedStatusRefetchMs, shieldedSyncInfoRefetchMs } from "../api/queries";
import { scanShare, shieldedReceiveGate, shieldedSyncing, shieldedSyncText, shieldedWait, shieldedWaitText, syncingRefusal } from "./syncing";
import { shieldedErrorText } from "./flow";

const status = (over: Partial<ShieldedStatus>): ShieldedStatus =>
  ({ active: true, ready: true, syncing: false, balance: "0", pending: "0", pendingShields: [], proverReady: true, ...over }) as ShieldedStatus;

describe("Shielded syncing adapter (DEC-1058)", () => {
  it("DEC1058_syncingIsActiveAndNotReady", () => {
    expect(shieldedSyncing(status({ ready: false, syncing: true }))).toBe(true);
    expect(shieldedSyncing(status({ ready: true }))).toBe(false);
    expect(shieldedSyncing(status({ active: false, ready: false }))).toBe(false);
    expect(shieldedSyncing(null)).toBe(false);
    expect(shieldedSyncing(undefined)).toBe(false);
  });

  it("maps its own code always, and a Platform refusal only while syncing", () => {
    expect(syncingRefusal("shielded.not_synced", false)).toBe(true);
    expect(syncingRefusal("platform.unavailable", true)).toBe(true);
    expect(syncingRefusal("platform.unavailable", false)).toBe(false);
    expect(syncingRefusal("shielded.insufficient_funds", true)).toBe(false);
  });

  it("says Scanning… while a pass runs, else when the last pass ended", () => {
    const now = 1_800_000_000;
    expect(shieldedSyncText(status({ syncing: true, syncedIndex: 4096, lastSyncAt: now - 600 }), now)).toBe("Scanning…");
    expect(shieldedSyncText(status({ syncing: true, ready: false, syncedIndex: null, lastSyncAt: null }), now)).toBe("Scanning…");
    expect(shieldedSyncText(status({ syncedIndex: 4096, lastSyncAt: now - 20 }), now)).toBe("Last checked just now");
    expect(shieldedSyncText(status({ syncedIndex: 4096, lastSyncAt: now - 300 }), now)).toBe("Last checked 5 min ago");
    expect(shieldedSyncText(status({ syncedIndex: 4096, lastSyncAt: now - 3 * 3600 }), now)).toBe("Last checked 3 hours ago");
    // No completed pass yet, Shielded off, or not read: no line.
    expect(shieldedSyncText(status({ syncedIndex: null, lastSyncAt: null }), now)).toBeNull();
    expect(shieldedSyncText(status({ active: false, syncing: true }), now)).toBeNull();
    expect(shieldedSyncText(null, now)).toBeNull();
  });

  it("re-reads the status every 5 s while a pass runs, and stops once it has ended", () => {
    expect(SHIELDED_SCAN_POLL_MS).toBe(5_000);
    expect(shieldedStatusRefetchMs(status({ syncing: true }))).toBe(5_000);
    expect(shieldedStatusRefetchMs(status({ syncing: false }))).toBe(false);
    expect(shieldedStatusRefetchMs(null)).toBe(false);
    expect(shieldedStatusRefetchMs(undefined)).toBe(false);
  });

  it("re-reads it while the account is not established and only time holds it, not an unlock", () => {
    expect(shieldedStatusRefetchMs(status({ ready: false, account: "bound" }))).toBe(5_000);
    expect(shieldedStatusRefetchMs(status({ ready: false, account: "binding" }))).toBe(15_000);
    expect(shieldedStatusRefetchMs(status({ ready: false, syncing: true, account: "binding" }))).toBe(15_000);
    expect(shieldedStatusRefetchMs(status({ ready: false, account: "locked" }))).toBe(false);
    expect(shieldedStatusRefetchMs(status({ ready: false, account: "mixingOnly" }))).toBe(false);
    expect(shieldedStatusRefetchMs(status({ ready: false, account: "watchOnly" }))).toBe(false);
    expect(shieldedStatusRefetchMs(status({ active: false, ready: false, account: null }))).toBe(false);
  });

  it("lets the full read bind any unbound account, as a key saved earlier binds with no unlock", () => {
    const info = (over: Partial<ShieldedSyncInfo>) => ({ active: true, account: "binding", established: false, syncing: false, scan: null, lastPassFailed: false, ...over }) as ShieldedSyncInfo;
    for (const account of ["binding", "locked", "mixingOnly", "watchOnly"] as const) expect(shieldedBindable(info({ account }))).toBe(true);
    expect(shieldedBindable(info({ account: "bound" }))).toBe(false);
    expect(shieldedBindable(info({ active: false, account: null }))).toBe(false);
    expect(shieldedBindable(undefined)).toBe(false);
  });

  it("re-reads the sync while it binds, runs, failed or is unread, and not while an unlock holds it", () => {
    const info = (over: Partial<ShieldedSyncInfo>) => ({ active: true, account: "bound", established: true, syncing: false, scan: null, lastPassFailed: false, ...over }) as ShieldedSyncInfo;
    expect(shieldedSyncInfoRefetchMs(info({}), false)).toBe(false);
    expect(shieldedSyncInfoRefetchMs(info({ syncing: true }), false)).toBe(5_000);
    expect(shieldedSyncInfoRefetchMs(info({ lastPassFailed: true }), false)).toBe(5_000);
    expect(shieldedSyncInfoRefetchMs(info({ established: false }), false)).toBe(5_000);
    expect(shieldedSyncInfoRefetchMs(info({ account: "binding", established: false }), false)).toBe(5_000);
    expect(shieldedSyncInfoRefetchMs(info({ account: "locked", established: false }), false)).toBe(false);
    expect(shieldedSyncInfoRefetchMs(info({ active: false, account: null }), false)).toBe(false);
    expect(shieldedSyncInfoRefetchMs(undefined, true)).toBe(5_000);
  });

  it("shows the address once the key is bound, a wait while it binds, and why there is none", () => {
    expect(shieldedReceiveGate(status({ ready: false, account: "bound" }))).toBe("address");
    expect(shieldedReceiveGate(status({ account: "bound" }))).toBe("address");
    expect(shieldedReceiveGate(status({ ready: false, account: "binding" }))).toBe("binding");
    expect(shieldedReceiveGate(status({ ready: false, account: "locked" }))).toBe("unlock");
    expect(shieldedReceiveGate(status({ ready: false, account: "mixingOnly" }))).toBe("unlock");
    expect(shieldedReceiveGate(status({ ready: false, account: "watchOnly" }))).toBe("watchOnly");
  });

  it("gives a pass's share of the pool, never 100%", () => {
    expect(scanShare({ checked: 25, total: 100 })).toBe(25);
    expect(scanShare({ checked: 100, total: 100 })).toBe(99.9);
    expect(scanShare(null)).toBeNull();
    expect(scanShare({ checked: 0, total: 0 })).toBeNull();
  });

  // MG: Send, Add and Transfer name the cause when the vault's lock or a watch-only wallet holds the
  // account; a real catch-up keeps "still syncing".
  it("names the cause of the wait: the lock, a mixing-only unlock, a watch-only wallet, or the sync", () => {
    const cases: [ShieldedStatus["account"], string][] = [
      ["locked", "Unlock the wallet to sync Shielded, then try again."],
      ["mixingOnly", "Unlock the wallet fully to sync Shielded, then try again."],
      ["watchOnly", "Shielded isn't available in a watch-only wallet."],
      ["bound", "Shielded is still syncing. Try again when it finishes."],
      ["binding", "Shielded is still syncing. Try again when it finishes."],
      [null, "Shielded is still syncing. Try again when it finishes."],
    ];
    for (const [account, line] of cases) {
      const s = status({ ready: false, account });
      expect(shieldedWaitText(s), String(account)).toBe(line);
      expect(shieldedErrorText({ code: "shielded.not_synced", message: "", data: null }, String, String, "send", shieldedWait(s)), String(account)).toBe(line);
    }
    // Established, or not active: nothing waits.
    expect(shieldedWait(status({ ready: true, account: "bound" }))).toBeNull();
    expect(shieldedWait(status({ active: false, ready: false, account: null }))).toBeNull();
  });
});
