// The status bar waits on every sync the user waits on: the network, Platform and Shielded. It says
// Synced only when none is syncing, unfinished or unread, and a sync it does not wait on (an unlock,
// a watch-only wallet) says why in Sync progress.

import { describe, expect, it } from "vitest";
import type { DashPaySyncStatus, QuorumSource, ShieldedSyncInfo, SyncStatus } from "../api/generated/types";
import { barSync, besideNetwork, coreItem, itemText, platformItem, shieldedItem, type SyncItem } from "./syncItems";
import { percentText } from "./sync";

const caughtUp: SyncStatus = {
  running: true,
  phases: [{ phase: "headers", currentHeight: 100, targetHeight: 100, done: true }],
  checking: null,
  scan: null,
  activePhase: null,
  tipHeight: 100,
  tipTime: null,
  chainlockHeight: null,
  connectedPeers: 8,
  caughtUp: true,
  secondsSinceProgress: null, stuck: false,
};

const shielded = (over: Partial<ShieldedSyncInfo> = {}): ShieldedSyncInfo => ({
  active: true,
  account: "bound",
  established: true,
  used: true,
  syncing: false,
  scan: null,
  lastPassFailed: false,
  spendsAvailable: true,
  ...over,
});

const platform = (over: Partial<DashPaySyncStatus> = {}): DashPaySyncStatus => ({
  startup: "ready",
  lastPass: null,
  pendingContactCrypto: 0,
  contactsPaused: false,
  loops: [{ syncLoop: "platformAddressSync", running: true, lastRunAt: 10, nextRunAt: 70 }],
  quorumSource: "spv",
  platformEnabled: true,
  addresses: "done",
  ...over,
});

const bar = (p: DashPaySyncStatus | null, s: ShieldedSyncInfo | null, sync: SyncStatus = caughtUp) => barSync(sync, [coreItem(sync), platformItem(p), shieldedItem(s)]);
const row = (i: SyncItem | null) => itemText(i!, (p) => percentText(p, "en-US"));

describe("the status bar", () => {
  it("says Synced when the network, Platform and Shielded are done", () => {
    expect(bar(platform(), shielded())).toEqual({ text: "Up to date", percent: null, button: "synced" });
  });

  it("says Syncing Shielded with the first scan's share while the account is not established", () => {
    const s = shielded({ established: false, syncing: true, scan: { checked: 42_000, total: 100_000 } });
    expect(bar(platform(), s)).toEqual({ text: "Syncing Shielded…", percent: 42, button: "syncing" });
    expect(row(shieldedItem(s))).toBe("42.0% scanned");
    // Before the pass knows the pool's size: no share.
    expect(bar(platform(), shielded({ established: false, scan: null }))).toEqual({ text: "Syncing Shielded…", percent: null, button: "syncing" });
  });

  it("never reads 100% before the first scan ends", () => {
    const s = shielded({ established: false, syncing: true, scan: { checked: 100_000, total: 100_000 } });
    expect(bar(platform(), s).percent).toBe(99.9);
  });

  // Review: a running pass shows, ahead of the last pass's outcome.
  it("says Syncing Shielded while an established account's pass runs, ahead of a failed last pass", () => {
    const retry = shielded({ syncing: true, lastPassFailed: true, scan: { checked: 99_000, total: 100_000 } });
    expect(bar(platform(), retry)).toEqual({ text: "Syncing Shielded…", percent: 99, button: "syncing" });
    expect(bar(platform(), shielded({ syncing: true })).button).toBe("syncing");
    const passes = [shielded({ lastPassFailed: true }), retry, shielded()];
    expect(passes.map((s) => bar(platform(), s).button)).toEqual(["incomplete", "syncing", "synced"]);
  });

  it("says Syncing Platform while the bring-up runs or the wallet's first address pass has not run", () => {
    expect(bar(platform({ startup: "starting" }), shielded())).toEqual({ text: "Syncing Platform…", percent: null, button: "syncing" });
    expect(bar(platform({ addresses: "pending" }), shielded())).toEqual({ text: "Syncing Platform…", percent: null, button: "syncing" });
    expect(row(platformItem(platform({ addresses: "pending" })))).toBe("Syncing…");
  });

  // Review: Platform is done only once the wallet's own address pass succeeded, not after any pass.
  it("never says Platform is done while the wallet's address pass failed, until one succeeds", () => {
    const failed = platform({ addresses: "failed" });
    expect(bar(failed, shielded())).toEqual({ text: "Platform isn't synced yet", percent: null, button: "incomplete" });
    expect(row(platformItem(failed))).toBe("Not synced yet. It tries again shortly.");
    expect(["pending", "failed", "done"].map((addresses) => bar(platform({ addresses: addresses as DashPaySyncStatus["addresses"] }), shielded()).button)).toEqual(["syncing", "incomplete", "synced"]);
  });

  it("lists Platform before Shielded, and the network before both", () => {
    const s = shielded({ established: false });
    for (const startup of ["starting", "waitingForNetwork"] as const) expect(bar(platform({ startup }), s)).toEqual({ text: "Syncing Platform…", percent: null, button: "syncing" });
    const behind = { ...caughtUp, caughtUp: false, phases: [{ phase: "headers" as const, currentHeight: 50, targetHeight: 100, done: false }] };
    expect(bar(platform({ startup: "starting" }), s, behind)).toEqual({ text: "Synchronizing with network…", percent: 50, button: "syncing" });
    expect(bar(platform(), s, { ...caughtUp, running: false })).toEqual({ text: "Not syncing", percent: null, button: "offline" });
  });

  it("never says Synced while a Platform bring-up stopped short", () => {
    for (const startup of ["discoveryFailed", "identityScanIncomplete", "partialNoIdentity", "seedBindingUnverified"] as const) {
      const p = platform({ startup });
      expect(bar(p, shielded())).toEqual({ text: "Platform isn't synced yet", percent: null, button: "incomplete" });
    }
  });

  it("sends nobody to a restart while the app tries again by itself", () => {
    for (const startup of ["discoveryFailed", "identityScanIncomplete", "partialNoIdentity"] as const) {
      expect(row(platformItem(platform({ startup })))).toBe("Not synced yet. It tries again shortly.");
    }
    expect(row(platformItem(platform({ startup: "seedBindingUnverified" })))).toBe("Not synced yet. It tries again the next time you start DashPay Desktop.");
  });

  // The session goes on building the contacts' accounts: a restart only begins that again.
  it("counts down the contacts still to set up, and never asks for a restart", () => {
    const contacts = (pendingContactCrypto: number, contactsPaused = false) => platform({ startup: "partialAccountsPending", pendingContactCrypto, contactsPaused });
    expect(bar(contacts(56), shielded())).toEqual({ text: "Syncing Platform…", percent: null, button: "syncing" });
    expect(row(platformItem(contacts(56)))).toBe("Setting up contacts (56 left)");
    expect(bar(contacts(2, true), shielded())).toEqual({ text: "Platform isn't synced yet", percent: null, button: "incomplete" });
    expect(row(platformItem(contacts(2, true)))).toBe("2 contacts aren't set up yet. It tries again in a few minutes.");
    expect(row(platformItem(contacts(1, true)))).toBe("1 contact isn't set up yet. It tries again in a few minutes.");
    // All built, and the pass that says so runs, or failed.
    expect(row(platformItem(contacts(0)))).toBe("Syncing…");
    expect(row(platformItem(contacts(0, true)))).toBe("Not synced yet. It tries again shortly.");
    expect(platformItem(contacts(56), false, "locked")?.state).toBe("unlock");
    expect(platformItem(contacts(56), false, "unlockedMixingOnly")?.state).toBe("unlockFully");
  });

  // The bar reads an item that waits for an unlock as synced.
  it("never hides the address pass behind contacts that wait for an unlock", () => {
    for (const lock of ["locked", "unlockedMixingOnly"] as const) {
      const at = (addresses: DashPaySyncStatus["addresses"]) => platformItem(platform({ startup: "partialAccountsPending", pendingContactCrypto: 3, addresses }), false, lock);
      const button = (addresses: DashPaySyncStatus["addresses"]) => barSync(caughtUp, [coreItem(caughtUp), at(addresses), shieldedItem(shielded())]);
      expect(button("failed")).toEqual({ text: "Platform isn't synced yet", percent: null, button: "incomplete" });
      expect(row(at("failed"))).toBe("Not synced yet. It tries again shortly.");
      expect(button("pending").button).toBe("syncing");
      expect(row(at("done"))).toBe(lock === "locked" ? "Unlock to sync" : "Unlock fully to sync");
    }
    // While the contacts are counted down, or their try is paused, the bar is not Synced either.
    const contacts = (contactsPaused: boolean) => bar(platform({ startup: "partialAccountsPending", pendingContactCrypto: 3, contactsPaused, addresses: "failed" }), shielded()).button;
    expect([contacts(false), contacts(true)]).toEqual(["syncing", "incomplete"]);
  });

  it("goes on with the contacts when the seed's check only ran out of time", () => {
    const unverified = (pendingContactCrypto: number, contactsPaused: boolean) => platformItem(platform({ startup: "seedBindingUnverified", pendingContactCrypto, contactsPaused }))!;
    expect(row(unverified(74, false))).toBe("Setting up contacts (74 left)");
    for (const lock of ["locked", "unlockedMixingOnly"] as const) {
      const locked = platformItem(platform({ startup: "seedBindingUnverified", pendingContactCrypto: 74 }), false, lock);
      expect(locked?.state).toBe("incomplete");
    }
    expect(row(unverified(74, true))).toBe("Not synced yet. It tries again the next time you start DashPay Desktop.");
  });

  it("never says Synced after an established account's last pass failed, until one succeeds", () => {
    expect(bar(platform(), shielded({ lastPassFailed: true }))).toEqual({ text: "Shielded isn't synced yet", percent: null, button: "incomplete" });
    expect(row(shieldedItem(shielded({ lastPassFailed: true })))).toBe("Not synced yet. It tries again shortly.");
    expect(bar(platform(), shielded({ lastPassFailed: false })).button).toBe("synced");
  });

  // MG: after a successful retry the bar leaves Incomplete on its own, from the next reading.
  it("leaves Incomplete once the retry succeeds, for Platform and for Shielded", () => {
    const readings: [DashPaySyncStatus, ShieldedSyncInfo][] = [
      [platform({ startup: "discoveryFailed" }), shielded()],
      [platform({ startup: "starting" }), shielded()],
      [platform(), shielded()],
    ];
    expect(readings.map(([p, s]) => bar(p, s).button)).toEqual(["incomplete", "syncing", "synced"]);
    const passes = [shielded({ lastPassFailed: true }), shielded({ lastPassFailed: false })];
    expect(passes.map((s) => bar(platform(), s).button)).toEqual(["incomplete", "synced"]);
    expect(row(shieldedItem(passes[1]))).toBe("Done");
  });

  it("still says Syncing Shielded when a pass fails before the account is established", () => {
    expect(bar(platform(), shielded({ established: false, lastPassFailed: true })).text).toBe("Syncing Shielded…");
  });

  it("shows why a Shielded pass was held, even before the account is established", () => {
    const reason = "Shielded sync is paused because imported spend history could not be read or saved.";
    const held = shielded({ established: false, lastPassFailed: true, lastPassFailureReason: reason });
    expect(bar(platform(), held)).toEqual({ text: "Shielded isn't synced yet", percent: null, button: "incomplete" });
    expect(row(shieldedItem(held))).toBe(reason);
    expect(bar(platform(), { ...held, syncing: true }).button).toBe("syncing");
  });

  it("puts a syncing item before one that did not finish", () => {
    expect(bar(platform({ startup: "discoveryFailed" }), shielded({ established: false })).text).toBe("Syncing Shielded…");
  });
});

// Review: a status not read yet, or whose read failed, is never Synced.
describe("a sync whose status is not read", () => {
  const items = (p: SyncItem | null, s: SyncItem | null) => barSync(caughtUp, [coreItem(caughtUp), p, s]);

  it("is syncing until its first reading arrives", () => {
    expect(items(platformItem(undefined), shieldedItem(shielded()))).toEqual({ text: "Syncing Platform…", percent: null, button: "syncing" });
    expect(items(platformItem(platform()), shieldedItem(undefined))).toEqual({ text: "Syncing Shielded…", percent: null, button: "syncing" });
  });

  it("is unread, never Synced, when its read failed with no reading", () => {
    expect(items(platformItem(undefined, true), shieldedItem(shielded()))).toEqual({ text: "Couldn't check Platform's sync", percent: null, button: "incomplete" });
    expect(items(platformItem(platform()), shieldedItem(undefined, true))).toEqual({ text: "Couldn't check Shielded's sync", percent: null, button: "incomplete" });
    expect(row(shieldedItem(undefined, true))).toBe("Couldn't check this sync. It tries again shortly.");
  });

  it("keeps the last reading when a later read fails", () => {
    expect(items(platformItem(platform(), true), shieldedItem(shielded(), true)).button).toBe("synced");
  });
});

describe("a sync the bar does not wait on", () => {
  // MG: Synced with a locked or watch-only Shielded only while Sync progress says why.
  it("is Synced in the bar and Unlock to sync in Sync progress while the first bind needs an unlock", () => {
    const s = shielded({ established: false, account: "locked" });
    expect(bar(platform(), s).button).toBe("synced");
    expect(row(shieldedItem(s))).toBe("Unlock to sync");
    const p = platform({ startup: "identityUnsettled" });
    expect(bar(p, shielded()).button).toBe("synced");
    expect(row(platformItem(p))).toBe("Unlock to sync");
    expect(row(platformItem(p, false, "locked"))).toBe("Unlock to sync");
  });

  // MG: a wallet unlocked for mixing only needs the full unlock, and both rows say so.
  it("says Unlock fully to sync on both rows while the wallet is unlocked for mixing only", () => {
    const s = shielded({ established: false, account: "mixingOnly" });
    expect(bar(platform(), s).button).toBe("synced");
    expect(row(shieldedItem(s))).toBe("Unlock fully to sync");
    const p = platform({ startup: "identityUnsettled" });
    expect(row(platformItem(p, false, "unlockedMixingOnly"))).toBe("Unlock fully to sync");
    expect(barSync(caughtUp, [coreItem(caughtUp), platformItem(p, false, "unlockedMixingOnly"), shieldedItem(s)]).button).toBe("synced");
  });

  // Review: the address pass runs without the full unlock; its outcome outranks the identity wait.
  it("waits on a pending or failed Platform-address pass while DashPay waits for an unlock", () => {
    for (const lock of ["locked", "unlockedMixingOnly"] as const) {
      const pending = platform({ startup: "identityUnsettled", addresses: "pending" });
      expect(row(platformItem(pending, false, lock))).toBe("Syncing…");
      expect(bar(pending, shielded()).button).toBe("syncing");
      const failed = platform({ startup: "identityUnsettled", addresses: "failed" });
      expect(row(platformItem(failed, false, lock))).toBe("Not synced yet. It tries again shortly.");
      expect(bar(failed, shielded())).toEqual({ text: "Platform isn't synced yet", percent: null, button: "incomplete" });
    }
    const done = platform({ startup: "identityUnsettled", addresses: "done" });
    expect(row(platformItem(done, false, "unlockedMixingOnly"))).toBe("Unlock fully to sync");
    expect(bar(done, shielded()).button).toBe("synced");
  });

  it("is Synced in the bar and the watch-only line in Sync progress for a watch-only wallet", () => {
    const s = shielded({ established: false, account: "watchOnly" });
    expect(bar(platform(), s).button).toBe("synced");
    expect(row(shieldedItem(s))).toBe("Not available in a watch-only wallet");
  });

  it("is not listed where Shielded or Platform is not on the network or the session", () => {
    expect(shieldedItem(shielded({ active: false, account: null }))).toBeNull();
    expect(shieldedItem(null)).toBeNull();
    expect(platformItem(null)).toBeNull();
    expect(bar(null, null).button).toBe("synced");
  });

  // Review: with --no-platform no pass runs; neither sync is waited on or shown as done.
  it("is not listed in a session without Platform", () => {
    const p = platform({ platformEnabled: false, startup: "notRun", addresses: "pending" });
    expect(platformItem(p)).toBeNull();
    expect(bar(p, shielded({ active: false, account: null }))).toEqual({ text: "Up to date", percent: null, button: "synced" });
  });
});

// Owner, 12-23: "didn't finish" beside a network at 82% reads as a fault, though Platform only waits for it.
describe("a sync while the Dash network still syncs", () => {
  const at = (headers: boolean, masternodes: boolean): SyncStatus => ({
    ...caughtUp,
    caughtUp: false,
    phases: [
      { phase: "headers", currentHeight: 100, targetHeight: 100, done: headers },
      { phase: "masternodes", currentHeight: 100, targetHeight: 100, done: masternodes },
      { phase: "filters", currentHeight: 50, targetHeight: 100, done: false },
    ],
  });
  const beside = (i: SyncItem | null, sync: SyncStatus = at(true, false), source: QuorumSource = "spv") => besideNetwork(sync, i, source);
  const short = [
    ...(["discoveryFailed", "identityScanIncomplete", "partialNoIdentity", "seedBindingUnverified"] as const).map((startup) => platformItem(platform({ startup }))),
    platformItem(platform({ addresses: "failed" })),
    shieldedItem(shielded({ lastPassFailed: true })),
  ];

  it("waits for the network's headers and masternode list", () => {
    for (const i of short) {
      for (const sync of [at(true, false), at(false, true), { ...caughtUp, running: false }]) expect(row(beside(i, sync))).toBe("Waiting for the Dash network");
      expect(row(besideNetwork(undefined, i))).toBe("Waiting for the Dash network");
    }
  });

  // What the engine reports for the whole of a normal first sync (`dashpay_startup`).
  it("waits where the engine says that Platform does", () => {
    const i = platformItem(platform({ startup: "waitingForNetwork" }));
    expect(row(i)).toBe("Waiting for the Dash network");
    for (const sync of [at(true, false), caughtUp]) expect(beside(i, sync)).toBe(i);
  });

  it("waits while the wallet's first Platform-address pass has not ended", () => {
    const i = platformItem(platform({ addresses: "pending" }));
    expect(row(beside(i))).toBe("Waiting for the Dash network");
    expect(row(beside(i, at(true, true)))).toBe("Syncing…");
  });

  // Quorum keys from the trusted service only (developer setting): nothing waits for the list.
  it("does not wait for the masternode list where it is not asked", () => {
    for (const i of [...short, platformItem(platform({ addresses: "pending" }))]) {
      expect(beside(i, at(false, false), "trusted")).toBe(i);
      expect(row(beside(i, { ...caughtUp, running: false }, "trusted"))).toBe("Waiting for the Dash network");
    }
  });

  // The look through the wallet's blocks can take hours, and Platform is tried again meanwhile. The
  // phases of a synced wallet are short for a moment at each new block.
  it("says that it tries again once those are in, while the wallet's blocks are looked through and after", () => {
    for (const i of short) for (const sync of [at(true, true), caughtUp, { ...at(false, false), caughtUp: true }]) {
      expect(beside(i, sync)).toBe(i);
      expect(row(beside(i, sync))).toMatch(/^Not synced yet\. It tries again/);
    }
  });

  it("leaves a sync that is done, runs, waits for an unlock or could not be read as it is", () => {
    for (const i of [platformItem(platform()), platformItem(platform({ startup: "starting" })), platformItem(platform({ startup: "identityUnsettled" })), platformItem(undefined, true), null]) expect(beside(i)).toBe(i);
  });

  it("keeps the contacts left to set up, and a reason of Shielded's own", () => {
    const contacts = platformItem(platform({ startup: "partialAccountsPending", pendingContactCrypto: 2, contactsPaused: true }));
    const held = shieldedItem(shielded({ lastPassFailed: true, lastPassFailureReason: "Shielded sync is paused." }));
    expect(beside(contacts)).toBe(contacts);
    expect(beside(held)).toBe(held);
  });
});

describe("the network's row", () => {
  it("is done, syncing, not syncing or waiting", () => {
    expect(row(coreItem(caughtUp))).toBe("Done");
    expect(row(coreItem({ ...caughtUp, caughtUp: false }))).toBe("Syncing…");
    expect(row(coreItem({ ...caughtUp, running: false }))).toBe("Not syncing");
    expect(row(coreItem(undefined))).toBe("Waiting");
  });
});

describe("a start that reads through the stored blocks first", () => {
  const checking = (percent: number | null): SyncStatus => ({ ...caughtUp, running: false, caughtUp: false, checking: { percent } });
  it("says so with how far it is, not that nothing syncs", () => {
    expect(bar(null, null, checking(43))).toEqual({ text: "Checking stored blocks…", percent: 43, button: "syncing" });
    expect(coreItem(checking(43)).state).toBe("syncing");
    expect(bar(null, null, checking(null))).toEqual({ text: "Checking stored blocks…", percent: null, button: "syncing" });
  });
  it("is over once the sync runs or is stopped", () => {
    expect(bar(null, null, { ...caughtUp, running: false, caughtUp: false })).toEqual({ text: "Not syncing", percent: null, button: "offline" });
  });
});
