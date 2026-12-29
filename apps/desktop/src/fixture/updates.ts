// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's updates (PK-03, dw-app's updates.rs): whether this copy can update itself, which feeds
// the build reads (the stable one, the candidate one), what each serves, the track the saved settings
// choose, and the check, install and restart. No request leaves the fixture; `requests` counts the
// feed reads dw-app would make, so a test can see that none happen while updates are off. The running
// version is the launch's stamped `buildVersion` when it is the app's X.Y.Z, its `appVersion`
// otherwise, as in dw-app (`running_version`).

import type { AppError } from "../api/generated/commands";
import type { UpdateAvailability, UpdateChannel, UpdateBusyReason, UpdatePhase, UpdateStatus } from "../api/generated/types";
import { installClosesApp } from "../settings/updates";
import type { Handlers } from "./handlers";
import type { World } from "./scenarios";

/** What goes wrong next: the feed is unreachable or unpublished, the download's signature does not
 * verify, the installer fails (`closed`: after the engine shut down for it, as on Windows), or
 * something runs that Install and Restart wait for. */
export type UpdateFault = "offline" | "unpublished" | "signature" | "install" | "closed" | UpdateBusyReason;

export const UPDATE_FAULTS: UpdateFault[] = ["offline", "unpublished", "signature", "install", "closed", "startup", "payment", "mixing", "platform"];

export interface UpdatesWorld {
  /** Whether this copy can update itself on any track the build reads. */
  availability: Exclude<UpdateAvailability, "noStableFeed">;
  /** The feeds the build reads: a stable release reads the stable one, a release candidate both. */
  feeds: { stable: boolean; candidate: boolean };
  /** The version the stable feed has; `null`: no release yet. */
  serves: string | null;
  /** The version the candidate feed has; `null`: none yet. */
  servesCandidate: string | null;
  /** The track of the phase's check. */
  phaseChannel: UpdateChannel;
  fault: UpdateFault | null;
  phase: UpdatePhase;
  /** Feed reads made: what would have gone to the network. */
  requests: number;
  restarts: number;
  /** The versions whose release page Release notes opened. */
  notesOpened: string[];
}

/** A build without the updater key, as every build is until the release key exists. */
export function newUpdatesWorld(): UpdatesWorld {
  return {
    availability: "notInThisBuild",
    feeds: { stable: true, candidate: false },
    serves: null,
    servesCandidate: null,
    phaseChannel: "stable",
    fault: null,
    phase: { kind: "idle" },
    requests: 0,
    restarts: 0,
    notesOpened: [],
  };
}

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });

const SEMVER = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+[0-9A-Za-z.-]+)?$/;

/** Semver precedence of `a` against `b` (negative, zero, positive); `null` when either is not semver. */
export function compareVersions(a: string, b: string): number | null {
  const [x, y] = [SEMVER.exec(a), SEMVER.exec(b)];
  if (!x || !y) return null;
  for (let i = 1; i <= 3; i++) if (Number(x[i]) !== Number(y[i])) return Number(x[i]) - Number(y[i]);
  if (!x[4] || !y[4]) return (x[4] ? -1 : 0) + (y[4] ? 1 : 0);
  const [p, q] = [x[4].split("."), y[4].split(".")];
  for (let i = 0; i < Math.min(p.length, q.length); i++) {
    if (p[i] === q[i]) continue;
    const [m, n] = [/^\d+$/.test(p[i]), /^\d+$/.test(q[i])];
    if (m && n) return Number(p[i]) - Number(q[i]);
    if (m !== n) return m ? -1 : 1;
    return p[i] < q[i] ? -1 : 1;
  }
  return p.length - q.length;
}

/** `updates::is_offered_on`: newer than the running version, without build metadata, and of the feed's kind: a
 * stable release from the stable feed, a release candidate `X.Y.Z-rc.N` from the candidate feed. */
export function isOfferedOn(channel: UpdateChannel, current: string, release: string): boolean {
  const m = SEMVER.exec(release);
  if (!m || release.includes("+")) return false;
  const onTrack = channel === "candidate" ? m[4] !== undefined && /^rc\.\d+$/.test(m[4]) : !m[4];
  return onTrack && (compareVersions(release, current) ?? 0) > 0;
}

/** `updates::is_offered`: stable, and newer. */
export function isOffered(current: string, release: string): boolean {
  return isOfferedOn("stable", current, release);
}

/** `updates::running_version`: the stamped version when it is the app's X.Y.Z. */
export function runningVersion(appVersion: string, buildVersion: string): string {
  const core = (v: string) => SEMVER.exec(v)?.slice(1, 4).join(".");
  return core(buildVersion) !== undefined && core(buildVersion) === core(appVersion) ? buildVersion : appVersion;
}

/** The track checks use: the candidate one only when the saved settings choose it and the build reads it. */
function activeChannel(world: World): UpdateChannel {
  return world.settings.ui.updateChannel === "candidate" && world.updates.feeds.candidate ? "candidate" : "stable";
}

function availabilityOf(world: World): UpdateAvailability {
  const u = world.updates;
  if (u.availability !== "available") return u.availability;
  return u.feeds[activeChannel(world)] ? "available" : "noStableFeed";
}

function status(world: World): UpdateStatus {
  const u = world.updates;
  const channel = activeChannel(world);
  const stale = (u.phase.kind === "found" || u.phase.kind === "upToDate" || u.phase.kind === "downloaded") && u.phaseChannel !== channel;
  return { availability: availabilityOf(world), phase: stale ? { kind: "idle" } : u.phase, channel, candidates: u.feeds.candidate && u.availability === "available" };
}

function available(world: World) {
  const a = availabilityOf(world);
  if (a !== "available") throw fail("app.updates_unavailable", a);
}

/** Install, Restart and Release notes need a copy that can update itself, whatever the track. */
function installable(u: UpdatesWorld) {
  if (u.availability !== "available") throw fail("app.updates_unavailable", u.availability);
}

function notBusy(u: UpdatesWorld) {
  const f = u.fault;
  if (f === "startup" || f === "payment" || f === "mixing" || f === "platform") throw fail("app.update_busy", f, { kind: "updateBusy", reason: f });
}

export function updatesHandlers(): Handlers {
  return {
    update_status: (_, { world }) => status(world),
    check_for_update: (_, { world }) => {
      const u = world.updates;
      available(world);
      const channel = activeChannel(world);
      const otherTrack = u.phase.kind === "downloaded" && u.phaseChannel !== channel;
      if (!["idle", "upToDate", "found"].includes(u.phase.kind) && !otherTrack) return status(world);
      const reads = (["stable", "candidate"] as const).filter((c) => u.feeds[c] && (c === "stable" || channel === "candidate"));
      u.requests += reads.length;
      if (u.fault === "offline") throw fail("app.update_check", "the feed could not be read");
      if (u.fault === "unpublished") throw fail("app.update_not_published", "404");
      const running = runningVersion(world.launch.appVersion, world.launch.buildVersion);
      const offered = reads.flatMap((c) => {
        const serves = c === "candidate" ? u.servesCandidate : u.serves;
        return serves !== null && isOfferedOn(c, running, serves) ? [serves] : [];
      });
      const newest = offered.sort((a, b) => compareVersions(b, a) ?? 0)[0];
      u.phase = newest !== undefined ? { kind: "found", version: newest } : { kind: "upToDate" };
      u.phaseChannel = channel;
      return status(world);
    },
    // Only where installing closes the engine (Windows) does it wait for what runs, as in dw-app.
    install_update: ({ version }, { world }) => {
      const u = world.updates;
      installable(u);
      if ((u.phase.kind !== "found" && u.phase.kind !== "downloaded") || u.phase.version !== version || u.phaseChannel !== activeChannel(world)) {
        throw fail("app.update_state", `install ${version} in ${u.phase.kind}`);
      }
      if (installClosesApp()) notBusy(u);
      if (u.fault === "signature") throw fail("app.update_signature", "the signature does not verify");
      if (u.fault === "install") throw fail("app.update_install", "the update could not be put in place");
      if (u.fault === "closed") {
        u.phase = { kind: "restartRequired", version };
        throw fail("app.update_install", "the installer did not start");
      }
      u.phase = { kind: "installed", version };
      return status(world);
    },
    restart_to_update: (_, { world: { updates: u } }) => {
      installable(u);
      if (u.phase.kind !== "restartRequired") notBusy(u);
      if (u.phase.kind !== "installed" && u.phase.kind !== "restartRequired") throw fail("app.update_state", `restart in ${u.phase.kind}`);
      u.restarts++;
      return null;
    },
    open_update_notes: (_, { world: { updates: u } }) => {
      installable(u);
      if (!("version" in u.phase)) throw fail("app.update_state", `release notes in ${u.phase.kind}`);
      u.notesOpened.push(u.phase.version);
      return null;
    },
  };
}

/** The phase a screenshot or a test starts in (`updatePhase=<kind>`), for the version the feed serves. */
export function startingPhase(kind: UpdatePhase["kind"], version: string): UpdatePhase {
  switch (kind) {
    case "idle":
    case "checking":
    case "upToDate":
      return { kind };
    case "downloading":
      return { kind, version, received: 47_185_920, total: 123_423_224 };
    default:
      return { kind, version };
  }
}
