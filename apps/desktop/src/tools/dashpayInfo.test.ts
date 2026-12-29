// Tools ▸ Information's DashPay card (DP6-03, F23): each state, its precedence, and each row's
// format. Test names lead with the design note's D-row or the parity row they cover.

import { describe, expect, it } from "vitest";
import type { DashPayStatus, DashPaySyncStatus, StartupStatus, SyncLoopStatus } from "../api/generated/types";
import { COPY } from "../dashpay/status";
import { clockText, dashpayInfo, INFO_COPY, lastPassRow, loopRow, quorumRow, STARTUP_TEXT, type DashPayInfoInputs } from "./dashpayInfo";
import { NONE } from "./information";

const TZ = "UTC";
/** 2026-10-06 12:00:00 UTC. */
const NOW = Date.UTC(2026, 9, 6, 12) / 1000;

const loop = (syncLoop: SyncLoopStatus["syncLoop"], running = true, lastRunAt: number | null = NOW - 5, nextRunAt: number | null = NOW + 10): SyncLoopStatus => ({
  syncLoop,
  running,
  lastRunAt,
  nextRunAt: running ? nextRunAt : null,
});

const LOOPS = [loop("identitySync"), loop("dashPaySync"), loop("dpnsSync")];

const sync = (over: Partial<DashPaySyncStatus> = {}): DashPaySyncStatus => ({
  startup: "ready",
  lastPass: null,
  pendingContactCrypto: 0,
  contactsPaused: false,
  loops: LOOPS,
  quorumSource: "spv",
  platformEnabled: true,
  addresses: "done",
  ...over,
});

const READY: DashPayStatus = { kind: "ready", main: "AliceId" };

const inputs = (over: Partial<DashPayInfoInputs> = {}): DashPayInfoInputs => ({
  noWallet: false,
  watchOnly: false,
  status: READY,
  sync: sync(),
  networkStopped: false,
  syncError: null,
  quorumSource: undefined,
  trustedOnly: false,
  now: NOW,
  timeZone: TZ,
  ...over,
});

const stateOf = (over: Partial<DashPayInfoInputs>) => dashpayInfo(inputs(over)).state;

describe("the card's state (D2)", () => {
  it("F23: SPV quorum keys and an identity are Running, with Sync now", () => {
    const c = dashpayInfo(inputs());
    expect(c).toMatchObject({ state: "running", tone: "success", chip: "Running", headline: INFO_COPY.running, syncNow: { disabled: false, note: null } });
    expect(c.rows.map((r) => r.title)).toEqual([
      "Identity scan",
      "Last pass",
      "Contact accounts waiting to be built",
      "Identities loop",
      "Contacts and payments loop",
      "Username contests loop",
      "Quorum keys",
    ]);
  });

  it("D5: quorum keys not from SPV are degraded, never Running", () => {
    const degraded = dashpayInfo(inputs({ sync: sync({ quorumSource: "trusted" }) }));
    // The quorum row's note explains it; the headline says no more.
    expect(degraded).toMatchObject({ state: "degraded", tone: "warning", chip: "Degraded", headline: INFO_COPY.degraded.trusted, line: null });
    expect(degraded.rows.at(-1)).toEqual(quorumRow("trusted", false));
    expect(dashpayInfo(inputs({ sync: sync({ quorumSource: "trustedFallback" }) }))).toMatchObject({ state: "degraded", headline: INFO_COPY.degraded.trustedFallback });
    expect(dashpayInfo(inputs({ sync: sync({ quorumSource: "trusted" }), trustedOnly: true }))).toMatchObject({ state: "degraded", headline: INFO_COPY.degraded.trustedOnly });
    // The toggle unread reads as the degraded mode, the default (DEC-168).
    expect(dashpayInfo(inputs({ sync: sync({ quorumSource: "trusted" }), trustedOnly: undefined })).headline).toBe(INFO_COPY.degraded.trusted);
    // Every kind of registered identity.
    for (const status of [READY, { kind: "registering", draft: "d1" }, { kind: "contestPending", identity: "A", label: "alice", endsAt: null, votePollMs: null, others: [] }] as DashPayStatus[])
      expect(stateOf({ status, sync: sync({ quorumSource: "trusted" }) })).toBe("degraded");
  });

  it("D2: no identity is Not set up, whatever the quorum source", () => {
    const c = dashpayInfo(inputs({ status: { kind: "noIdentity", reason: null }, sync: sync({ startup: "noIdentity", quorumSource: "trusted" }) }));
    expect(c).toMatchObject({ state: "notSetUp", tone: "neutral", headline: INFO_COPY.notSetUp.title, line: INFO_COPY.notSetUp.message, syncNow: { disabled: true, note: INFO_COPY.heldNotSetUp } });
    expect(dashpayInfo(inputs({ status: { kind: "noIdentity", reason: "waitingForSync" }, sync: sync({ startup: "noIdentity" }) })).line).toBe(INFO_COPY.notSetUpWaiting);
    // Within the 7-day proof of no identity the bring-up does not run (bringup.rs): still Not set up.
    expect(stateOf({ status: { kind: "noIdentity", reason: null }, sync: sync({ startup: "notRun" }) })).toBe("notSetUp");
  });

  it("D2: a watch-only wallet is Watch-only, its Sync now held with the reason", () => {
    const c = dashpayInfo(inputs({ status: { kind: "noIdentity", reason: "watchOnly" }, sync: sync({ startup: "notRun", quorumSource: "trusted" }) }));
    expect(c).toMatchObject({ state: "watchOnly", tone: "neutral", headline: COPY.watchOnly.title, line: null, syncNow: { disabled: true, note: INFO_COPY.watchOnly } });
    // A watch-only wallet with an identity on file: its summary says so.
    expect(stateOf({ watchOnly: true, status: READY })).toBe("watchOnly");
  });

  it("D2: a failed last pass comes after Watch-only and before Not set up", () => {
    const lastPass = { startedAt: NOW - 8, finishedAt: NOW - 5, newRequests: 0, newContacts: 0, newPayments: 0, failureCode: "platform.unavailable" };
    expect(stateOf({ watchOnly: true, sync: sync({ lastPass }) })).toBe("watchOnly");
    expect(stateOf({ status: { kind: "noIdentity", reason: "watchOnly" }, sync: sync({ lastPass, startup: "notRun" }) })).toBe("watchOnly");
    const absent = dashpayInfo(inputs({ status: { kind: "noIdentity", reason: null }, sync: sync({ lastPass, startup: "noIdentity" }) }));
    expect(absent).toMatchObject({ state: "failed", syncNow: { disabled: true, note: INFO_COPY.heldNotSetUp } });
    // n7: no identity known, nothing for a retry to sync.
    const unknown = dashpayInfo(inputs({ status: { kind: "startupIncomplete", startup: "starting" }, sync: sync({ lastPass, startup: "starting" }) }));
    expect(unknown).toMatchObject({ state: "failed", syncNow: { disabled: true, note: INFO_COPY.heldNoIdentityYet } });
  });

  it("D2: a failed bring-up is Failed while no identity is known", () => {
    const failed: StartupStatus[] = ["discoveryFailed", "identityScanIncomplete", "partialNoIdentity", "partialAccountsPending"];
    for (const startup of failed) {
      const c = dashpayInfo(inputs({ sync: sync({ startup }), status: { kind: "startupIncomplete", startup } }));
      expect(c, startup).toMatchObject({
        state: "failed",
        tone: "danger",
        headline: COPY.lookFailed.title,
        line: startup === "partialAccountsPending" ? COPY.lookFailed.message : "DashPay Desktop looks again shortly.",
        // n7: a pass does not look for the identity again.
        syncNow: { disabled: true, note: INFO_COPY.heldNoIdentityYet },
      });
      // DashPay looks again only while the network runs, so it waits for that.
      const waits = dashpayInfo(inputs({ sync: sync({ startup }), status: { kind: "startupIncomplete", startup }, networkStopped: true }));
      if (startup === "partialAccountsPending") expect(waits.state).toBe("failed");
      else {
        expect(waits, startup).toMatchObject({ state: "starting", tone: "neutral", headline: COPY.looking.title, line: "Waiting for the Dash network", syncNow: { disabled: true } });
        expect(waits.rows[0]).toEqual({ title: "Identity scan", value: "Waiting for the Dash network" });
        expect(c.rows[0]!.note).toBe("It looks again shortly.");
      }
      // The status unread: the bring-up's outcome decides (D7).
      expect(stateOf({ sync: sync({ startup }), status: undefined }), startup).toBe("failed");
    }
    expect(dashpayInfo(inputs({ sync: sync({ startup: "seedBindingUnverified" }), status: undefined }))).toMatchObject({ state: "failed", headline: COPY.unverified.title });
    // An identity on file settles the outcome (BL-153 D2), as the Home card reads it: the scan row says it.
    const settled = dashpayInfo(inputs({ status: READY, sync: sync({ startup: "partialAccountsPending" }) }));
    expect(settled.state).toBe("running");
    expect(settled.rows[0]).toEqual({ title: "Identity scan", ...STARTUP_TEXT.partialAccountsPending });
  });

  it("D4: a failed last pass is Failed, with its code", () => {
    const lastPass = { startedAt: NOW - 8, finishedAt: NOW - 5, newRequests: 0, newContacts: 0, newPayments: 0, failureCode: "platform.unavailable" };
    const c = dashpayInfo(inputs({ sync: sync({ lastPass }) }));
    expect(c).toMatchObject({ state: "failed", headline: INFO_COPY.passFailed.title, line: "It stopped with platform.unavailable.", syncNow: { disabled: false } });
  });

  it("D2: no bring-up is Not started, a running one or an unsettled status Starting", () => {
    expect(dashpayInfo(inputs({ sync: sync({ startup: "notRun" }), status: { kind: "startupIncomplete", startup: "notRun" } }))).toMatchObject({
      state: "notStarted",
      headline: COPY.notStarted.title,
    });
    expect(dashpayInfo(inputs({ sync: sync({ startup: "starting" }), status: { kind: "startupIncomplete", startup: "starting" } }))).toMatchObject({
      state: "starting",
      headline: COPY.looking.title,
      busy: true,
      syncNow: { disabled: true, note: INFO_COPY.heldNoIdentityYet },
    });
    expect(dashpayInfo(inputs({ sync: sync({ startup: "identityUnsettled" }), status: { kind: "startupIncomplete", startup: "identityUnsettled" } }))).toMatchObject({
      state: "starting",
      headline: COPY.unlockToLook.title,
      busy: false,
    });
    // The engine's own word that it waits for the masternode list, whatever is read of the network.
    const waiting = dashpayInfo(inputs({ sync: sync({ startup: "waitingForNetwork" }), status: { kind: "startupIncomplete", startup: "waitingForNetwork" } }));
    expect(waiting).toMatchObject({ state: "starting", tone: "neutral", headline: COPY.looking.title, line: "Waiting for the Dash network", busy: false, syncNow: { disabled: true } });
    expect(waiting.rows[0]).toEqual({ title: "Identity scan", value: "Waiting for the Dash network" });
    // BL-153 D16: an outcome read from a snapshot, no identity known yet.
    expect(stateOf({ sync: sync({ startup: "noIdentity" }), status: { kind: "startupIncomplete", startup: "noIdentity" } })).toBe("starting");
  });

  it("D7: the status unread leaves the decision to the bring-up's outcome", () => {
    expect(stateOf({ status: undefined })).toBe("running");
    expect(stateOf({ status: undefined, sync: sync({ quorumSource: "trusted" }) })).toBe("degraded");
    // No identity is never healthy, and the outcome alone proves no absence (BL-153 D16): still looking.
    expect(stateOf({ status: undefined, sync: sync({ startup: "noIdentity" }) })).toBe("starting");
    expect(stateOf({ status: { kind: "startupIncomplete", startup: "noIdentity" }, sync: sync({ startup: "noIdentity" }) })).toBe("starting");
    expect(stateOf({ status: undefined, sync: sync({ startup: "notRun" }) })).toBe("notStarted");
    expect(stateOf({ status: undefined, sync: sync({ startup: "starting" }) })).toBe("starting");
  });

  it("D19: an identity whose bring-up runs before the loops start is Starting, not Stopped", () => {
    const stopped = LOOPS.map((l) => ({ ...l, running: false, nextRunAt: null }));
    expect(dashpayInfo(inputs({ sync: sync({ startup: "starting", loops: stopped }) }))).toMatchObject({
      state: "starting",
      tone: "neutral",
      headline: INFO_COPY.startingUp,
      busy: true,
      syncNow: { disabled: true, note: INFO_COPY.heldStartingUp },
    });
    expect(dashpayInfo(inputs({ sync: sync({ startup: "waitingForNetwork", loops: stopped }) }))).toMatchObject({
      state: "starting",
      tone: "neutral",
      headline: INFO_COPY.startingUp,
      line: "Waiting for the Dash network",
      busy: false,
      syncNow: { disabled: true, note: INFO_COPY.heldStartingUp },
    });
    // Once its loops run, the card says what they verify.
    expect(stateOf({ sync: sync({ startup: "starting" }) })).toBe("running");
    // A finished bring-up whose loops are not running yet is Stopped (D16).
    expect(stateOf({ sync: sync({ startup: "ready", loops: stopped }) })).toBe("stopped");
  });

  it("D2: the DashPay loop stopped is Stopped, never Running or Degraded", () => {
    const stopped = LOOPS.map((l) => ({ ...l, running: false, nextRunAt: null }));
    for (const quorumSource of ["spv", "trusted"] as const)
      expect(dashpayInfo(inputs({ sync: sync({ loops: stopped, quorumSource }) }))).toMatchObject({
        state: "stopped",
        tone: "neutral",
        headline: INFO_COPY.stopped,
        syncNow: { disabled: true, note: INFO_COPY.loopsStopped },
      });
    // Only the DashPay loop counts.
    const onlyDashPay = LOOPS.map((l) => (l.syncLoop === "dashPaySync" ? l : { ...l, running: false }));
    expect(stateOf({ sync: sync({ loops: onlyDashPay }) })).toBe("running");
  });

  it("D2: no wallet shows the session's quorum source alone, with no Sync now", () => {
    const c = dashpayInfo(inputs({ noWallet: true, sync: undefined, status: undefined, quorumSource: "trusted" }));
    expect(c).toMatchObject({ state: "noWallet", headline: INFO_COPY.noWallet, syncNow: null });
    expect(c.rows).toEqual([quorumRow("trusted", false)]);
  });

  it("D7: unread is Reading, a failed read Unread with the reason and no rows", () => {
    expect(dashpayInfo(inputs({ sync: undefined }))).toMatchObject({ state: "loading", busy: true, rows: [], syncNow: null });
    expect(dashpayInfo(inputs({ sync: undefined, syncError: "boom" }))).toMatchObject({ state: "error", tone: "danger", headline: INFO_COPY.error, line: "boom", rows: [], syncNow: null });
  });

  it("D3: Sync now is held while the DashPay loop does not run", () => {
    const stopped = LOOPS.map((l) => ({ ...l, running: false, nextRunAt: null }));
    expect(dashpayInfo(inputs({ sync: sync({ loops: stopped }) })).syncNow).toEqual({ disabled: true, note: INFO_COPY.loopsStopped });
    // The other loops running do not make a pass possible.
    const onlyDashPayStopped = LOOPS.map((l) => (l.syncLoop === "dashPaySync" ? { ...l, running: false } : l));
    expect(dashpayInfo(inputs({ sync: sync({ loops: onlyDashPayStopped }) })).syncNow?.disabled).toBe(true);
    expect(dashpayInfo(inputs({ sync: sync({ loops: [] }) })).syncNow?.disabled).toBe(true);
  });
});

describe("the rows (D4, D5)", () => {
  it("F23: the scan verdict names every bring-up outcome", () => {
    for (const startup of Object.keys(STARTUP_TEXT) as StartupStatus[]) {
      const row = dashpayInfo(inputs({ status: undefined, sync: sync({ startup }) })).rows[0];
      expect(row).toEqual({ title: "Identity scan", ...STARTUP_TEXT[startup] });
    }
    expect(STARTUP_TEXT.ready.value).toBe("Complete: identity found");
  });

  it("#1705: a scan that found no identity reads as found once the status names one", () => {
    const row = (startup: StartupStatus, status: DashPayInfoInputs["status"]) => dashpayInfo(inputs({ status, sync: sync({ startup }) })).rows[0];
    const contest: DashPayStatus = { kind: "contestPending", identity: "A", label: "alice", endsAt: null, votePollMs: null, others: [] };
    for (const startup of ["noIdentity", "partialNoIdentity"] as const) {
      expect(row(startup, READY).value).toBe("Complete: identity found");
      expect(row(startup, contest).value).toBe("Complete: identity found");
      expect(row(startup, { kind: "noIdentity", reason: null })).toEqual({ title: "Identity scan", ...STARTUP_TEXT[startup] });
    }
    expect(row("discoveryFailed", READY)).toEqual({ title: "Identity scan", ...STARTUP_TEXT.discoveryFailed });
  });

  it("D4: the last pass is a dash until one reports, then its end and its findings", () => {
    expect(lastPassRow(null, TZ)).toEqual({ title: "Last pass", value: NONE, note: "No pass has reported yet." });
    const pass = { startedAt: NOW - 8, finishedAt: NOW - 5, newRequests: 2, newContacts: 1, newPayments: 0, failureCode: null };
    expect(lastPassRow(pass, TZ)).toEqual({ title: "Last pass", value: "Tue Oct 6 11:59:55 2026", note: "2 new requests, 1 new contact" });
    expect(lastPassRow({ ...pass, newRequests: 0, newContacts: 0, newPayments: 1 }, TZ).note).toBe("1 new payment");
    expect(lastPassRow({ ...pass, newRequests: 0, newContacts: 0 }, TZ).note).toBe("Nothing new");
    expect(lastPassRow({ ...pass, failureCode: "platform.timeout" }, TZ).note).toBe("Failed: platform.timeout");
  });

  it("F23: contact accounts waiting to be built (an unlock or the DIP-15 rescan), None at zero", () => {
    const pending = (n: number) => dashpayInfo(inputs({ sync: sync({ pendingContactCrypto: n }) })).rows[2];
    expect(pending(0)).toEqual({ title: "Contact accounts waiting to be built", value: "None" });
    expect(pending(3)).toEqual({ title: "Contact accounts waiting to be built", value: "3", note: INFO_COPY.pendingContactsNote });
  });

  it("F23: a loop says whether it runs, its last run and its next", () => {
    expect(loopRow(loop("dashPaySync"), NOW, TZ)).toEqual({ title: "Contacts and payments loop", value: "Running · last run 11:59:55 · next 12:00:10" });
    expect(loopRow(loop("identitySync", true, null, null), NOW, TZ).value).toBe("Running · no run yet");
    expect(loopRow(loop("dpnsSync", true, NOW - 5, null), NOW, TZ).value).toBe("Running · last run 11:59:55");
    expect(loopRow(loop("dpnsSync", false, NOW - 120), NOW, TZ)).toEqual({ title: "Username contests loop", value: "Stopped · last run 11:58:00" });
    expect(loopRow(loop("platformAddressSync", false, null), NOW, TZ)).toEqual({ title: "Platform addresses loop", value: "Stopped" });
  });

  it("F23: a run on another day shows its date", () => {
    expect(clockText(NOW - 86_400, NOW, TZ)).toBe("Mon Oct 5 12:00:00 2026");
    expect(clockText(NOW - 60, NOW, TZ)).toBe("11:59:00");
  });

  it("D5: the quorum source and the toggle", () => {
    expect(quorumRow("spv", false)).toEqual({ title: "Quorum keys", value: "SPV (verified masternode list)" });
    expect(quorumRow("trustedFallback", false).value).toBe("Trusted service until masternode sync finishes");
    expect(quorumRow("trusted", false).value).toBe("Trusted service (degraded mode)");
    expect(quorumRow("trusted", true)).toEqual({
      title: "Quorum keys",
      value: "Trusted service only (developer setting)",
      note: "Own checks are off: contact payments rely on the Platform service's data.",
    });
    // The toggle unread is the default degraded mode, not the developer setting.
    expect(quorumRow("trusted", undefined).value).toBe("Trusted service (degraded mode)");
    // n8: the toggle's read failed: neither the degraded mode nor the developer setting is claimed.
    expect(quorumRow("trusted", "failed")).toEqual({ title: "Quorum keys", value: "Trusted service", note: "Could not read whether SPV checks of quorum keys are off." });
    expect(dashpayInfo(inputs({ sync: sync({ quorumSource: "trusted" }), trustedOnly: "failed" })).headline).toBe(INFO_COPY.degraded.trusted);
    // A failed toggle read says nothing of the other sources.
    expect(quorumRow("trustedFallback", "failed")).toEqual(quorumRow("trustedFallback", false));
    expect(quorumRow(undefined, false)).toEqual({ title: "Quorum keys", value: NONE });
    // The card's row is the sync status's source, not the session read.
    expect(dashpayInfo(inputs({ quorumSource: "trusted" })).rows.at(-1)!.value).toBe("SPV (verified masternode list)");
  });
});
