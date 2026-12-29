// Settings ▸ About ▸ Updates (PK-03) over the fixture backend: off by default, the unavailable
// states, and a found update's install and restart, each on the user's click.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UpdatePhase } from "../api/generated/types";
import { IpcBackend } from "../api/tauri";
import { DEFAULT_PREFS } from "../app/ui";
import { installFixture, type FixtureHandle } from "../fixture";
import { compareVersions, isOffered, isOfferedOn, runningVersion } from "../fixture/updates";
import { AUTO_CHECK_EVERY_MS, automaticCheck, channelLocked, installClosesApp, unavailableText, updateFailureText, UpdatesModel, updatesView } from "./updates";

let fixture: FixtureHandle;
let b: IpcBackend;
type Options = Parameters<typeof installFixture>[0];
function install(updates?: Options["updates"], updateServes?: string, more: Partial<Options> = {}) {
  fixture = installFixture({ scenario: "funded", updates, updateServes, ...more });
  b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
}
const feedReads = () => fixture.world.updates.requests;
const updateCalls = () => fixture.calls.filter((c) => /update/.test(c));
const ON = { checkUpdatesAutomatically: true };
const HOUR = 60 * 60 * 1000;
const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36";
const LINUX = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15";

beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  install();
});
afterEach(() => {
  clearMocks();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("off by default", () => {
  it("starts with the automatic check off, in the app and in dw-app's settings", async () => {
    expect(DEFAULT_PREFS.checkUpdatesAutomatically).toBe(false);
    expect((await b.uiSettings()).checkUpdatesAutomatically).toBe(false);
  });

  it("makes no call and reads no feed while the automatic check is off", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    expect(await automaticCheck(model, DEFAULT_PREFS)).toBeNull();
    expect(updateCalls()).toEqual([]);
    expect(feedReads()).toBe(0);
  });

  it("keeps the choice once turned on", async () => {
    const saved = await b.setUiSettings({ ...(await b.uiSettings()), ...ON });
    expect(saved.checkUpdatesAutomatically).toBe(true);
    expect((await b.uiSettings()).checkUpdatesAutomatically).toBe(true);
  });
});

describe("unavailable", () => {
  it("a build without the updater key says so and reads no feed, even when turned on", async () => {
    const model = new UpdatesModel(b);
    await model.load();
    expect(model.view).toEqual({ kind: "unavailable", reason: "notInThisBuild" });
    expect(unavailableText("notInThisBuild")).toMatch(/doesn't update itself/);
    expect(await automaticCheck(model, ON)).toBeNull();
    expect(feedReads()).toBe(0);
    await expect(b.checkForUpdate()).rejects.toMatchObject({ code: "app.updates_unavailable" });
    expect(feedReads()).toBe(0);
  });

  it("a Flatpak bundle points at the releases page and reads no feed", async () => {
    install("flatpak", "0.3.0");
    const model = new UpdatesModel(b);
    await model.load();
    expect(model.view).toEqual({ kind: "unavailable", reason: "flatpak" });
    expect(unavailableText("flatpak")).toMatch(/does not update itself.*releases page/);
    expect(unavailableText("flatpak")).not.toMatch(/flatpak update/);
    expect(await automaticCheck(model, ON)).toBeNull();
    expect(feedReads()).toBe(0);
  });

  it("a package install points at the releases page", async () => {
    install("packageManager", "0.3.0");
    const model = new UpdatesModel(b);
    await model.load();
    expect(model.view).toEqual({ kind: "unavailable", reason: "packageManager" });
    expect(unavailableText("packageManager")).toMatch(/releases page/);
  });

  it("a Mac app on the disk image asks to be moved to Applications", async () => {
    install("moveToApplications", "0.3.0");
    const model = new UpdatesModel(b);
    await model.load();
    expect(model.view).toEqual({ kind: "unavailable", reason: "moveToApplications" });
    expect(unavailableText("moveToApplications")).toMatch(/Applications folder/);
    expect(await automaticCheck(model, ON)).toBeNull();
    expect(feedReads()).toBe(0);
  });
});

describe("available", () => {
  it("turned on, checks and says a newer version is news once", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    expect(await automaticCheck(model, ON)).toBe("0.3.0");
    expect(model.view).toEqual({ kind: "found", version: "0.3.0" });
    expect(feedReads()).toBe(1);
    model.checkedAt! -= AUTO_CHECK_EVERY_MS.stable;
    expect(await automaticCheck(model, ON)).toBeNull();
    expect(feedReads()).toBe(2);
    // Shown only: nothing installed, nothing restarted.
    expect(fixture.world.updates.phase).toEqual({ kind: "found", version: "0.3.0" });
    expect(fixture.calls).not.toContain("install_update");
    expect(fixture.calls).not.toContain("restart_to_update");
  });

  it("checks once a day, counted from the last check, the user's own too", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    await model.check();
    const start = Date.now();
    vi.setSystemTime(start + 24 * HOUR - 1);
    await automaticCheck(model, ON);
    expect(feedReads()).toBe(1);
    vi.setSystemTime(start + 24 * HOUR);
    await automaticCheck(model, ON);
    expect(feedReads()).toBe(2);
  });

  it("a clock set back does not put the next check off", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    await automaticCheck(model, ON);
    vi.setSystemTime(Date.now() - 48 * HOUR);
    await automaticCheck(model, ON);
    expect(feedReads()).toBe(2);
  });

  it("a failed check waits as long as any other", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    install("available", "0.3.0");
    fixture.world.updates.fault = "offline";
    const model = new UpdatesModel(b);
    await automaticCheck(model, ON);
    await automaticCheck(model, ON);
    expect(feedReads()).toBe(1);
  });

  it("off, checks only when the user presses Check for updates", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    await model.load();
    expect(model.view).toEqual({ kind: "idle" });
    expect(feedReads()).toBe(0);
    expect(await model.check()).toBe("0.3.0");
    expect(feedReads()).toBe(1);
  });

  it("installs on Install and restarts on Restart", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    await model.check();
    await model.openNotes();
    expect(fixture.world.updates.notesOpened).toEqual(["0.3.0"]);
    await model.restart();
    expect(fixture.calls).not.toContain("restart_to_update");
    await model.install();
    expect(model.problem).toBeNull();
    expect(model.view).toEqual({ kind: "installed", version: "0.3.0" });
    expect(fixture.world.updates.restarts).toBe(0);
    // Installed: Check for updates reads nothing more.
    await model.check();
    expect(feedReads()).toBe(1);
    await model.restart();
    expect(fixture.world.updates.restarts).toBe(1);
  });

  it("a refused signature installs nothing and keeps the offer", async () => {
    install("available", "0.3.0");
    fixture.world.updates.fault = "signature";
    const model = new UpdatesModel(b);
    await model.check();
    await model.install();
    expect(model.problem).toMatch(/signature check/);
    expect(model.view).toEqual({ kind: "found", version: "0.3.0" });
  });

  it("an unreachable feed says so and keeps what was known", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    await model.check();
    fixture.world.updates.fault = "offline";
    expect(await model.check()).toBeNull();
    expect(model.problem).toMatch(/Couldn't reach the update server/);
    expect(model.view).toEqual({ kind: "found", version: "0.3.0" });
  });

  it("overlapping sidebar and About reads still load the current status", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    const sidebar = model.load();
    const release = fixture.hold("update_status");
    const about = model.load();
    await sidebar;
    release();
    await about;
    expect(model.view.kind).toBe("idle");
    expect(feedReads()).toBe(0);
  });

  it("a late sidebar status read cannot overwrite a newer check", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    const release = fixture.hold("update_status");
    const pending = model.load();
    await model.check();
    release();
    await pending;
    expect(model.view).toEqual({ kind: "found", version: "0.3.0" });
  });

  it("opening About during a failed recheck keeps the offer and the check error", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    await model.check();
    const updates = fixture.world.updates;
    const offer = updates.phase;
    updates.fault = "offline";
    const release = fixture.hold("check_for_update");
    const pending = model.check();
    await vi.waitFor(() => expect(feedReads()).toBe(2));
    updates.phase = { kind: "checking" };
    await model.load();
    updates.phase = offer;
    release();
    expect(await pending).toBeNull();
    expect(model.problem).toMatch(/Couldn't reach the update server/);
    expect(model.view).toEqual(offer);
    expect(feedReads()).toBe(2);
  });

  it("a Latest release without a feed says no update information is published", async () => {
    install("available", "0.3.0");
    fixture.world.updates.fault = "unpublished";
    const model = new UpdatesModel(b);
    await model.load();
    expect(await model.check()).toBeNull();
    expect(model.problem).toMatch(/No update information has been published/);
    expect(model.view).toEqual({ kind: "idle" });
  });

  it("on Windows, Install and Restart wait while a payment, mixing, a Platform action or start-up runs", async () => {
    vi.stubGlobal("navigator", { userAgent: WINDOWS });
    for (const reason of ["startup", "payment", "mixing", "platform"] as const) {
      install("available", "0.3.0");
      const model = new UpdatesModel(b);
      await model.check();
      fixture.world.updates.fault = reason;
      await model.install();
      expect(model.problem).toBe(updateFailureText({ code: "app.update_busy", message: "", data: { kind: "updateBusy", reason } }));
      expect(model.view).toEqual({ kind: "found", version: "0.3.0" });
    }
    expect(updateFailureText({ code: "app.update_busy", message: "", data: { kind: "updateBusy", reason: "mixing" } })).toMatch(/Stop mixing/);
  });

  it("a busy refusal without a reason says only that DashPay Desktop is busy", () => {
    expect(updateFailureText({ code: "app.update_busy", message: "", data: null })).toBe("DashPay Desktop is busy. Try again when it has finished.");
  });

  it("on macOS and Linux, Install runs while mixing, and only Restart waits", async () => {
    vi.stubGlobal("navigator", { userAgent: LINUX });
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    await model.check();
    fixture.world.updates.fault = "mixing";
    await model.install();
    expect(model.problem).toBeNull();
    expect(model.view).toEqual({ kind: "installed", version: "0.3.0" });
    await model.restart();
    expect(model.problem).toMatch(/Stop mixing/);
    expect(fixture.world.updates.restarts).toBe(0);
  });

  it("a download kept while something ran installs without downloading again", async () => {
    vi.stubGlobal("navigator", { userAgent: WINDOWS });
    fixture = installFixture({ scenario: "funded", updates: "available", updateServes: "0.3.0", updatePhase: "downloaded", updateFault: "payment" });
    b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
    const model = new UpdatesModel(b);
    await model.load();
    expect(model.view).toEqual({ kind: "downloaded", version: "0.3.0" });
    await model.install();
    expect(model.problem).toMatch(/payment is being sent/);
    expect(model.view).toEqual({ kind: "downloaded", version: "0.3.0" });
    fixture.world.updates.fault = null;
    await model.install();
    expect(model.view).toEqual({ kind: "installed", version: "0.3.0" });
    expect(feedReads()).toBe(0);
  });

  it("a failed install after the app closed the wallet asks for a restart, which works", async () => {
    install("available", "0.3.0");
    const model = new UpdatesModel(b);
    await model.check();
    fixture.world.updates.fault = "closed";
    await model.install();
    expect(model.problem).toBeNull();
    expect(model.view).toEqual({ kind: "restartRequired", version: "0.3.0" });
    fixture.world.updates.fault = "payment";
    await model.restart();
    expect(fixture.world.updates.restarts).toBe(1);
  });

  it("nothing newer, or only a pre-release, is up to date", async () => {
    for (const serves of [null, "0.1.0", "0.0.9", "0.3.0-rc.1"]) {
      install("available", serves ?? undefined);
      fixture.world.launch.buildVersion = "0.1.0";
      const model = new UpdatesModel(b);
      expect(await model.check()).toBeNull();
      expect(model.view).toEqual({ kind: "upToDate" });
    }
  });
});

describe("the card's states", () => {
  it("shows the phase once this copy can update itself", () => {
    const phase: UpdatePhase = { kind: "downloading", version: "0.3.0", received: 512, total: 1024 };
    const track = { channel: "stable", candidates: false } as const;
    expect(updatesView({ availability: "available", phase, ...track })).toEqual(phase);
    expect(updatesView({ availability: "flatpak", phase, ...track })).toEqual({ kind: "unavailable", reason: "flatpak" });
    expect(updatesView({ availability: "noStableFeed", phase, ...track })).toEqual({ kind: "unavailable", reason: "noStableFeed" });
    expect(updatesView(null)).toEqual({ kind: "loading" });
  });

  it("on Windows, Install says it closes the app", () => {
    expect(installClosesApp("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")).toBe(true);
    expect(installClosesApp("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15")).toBe(false);
    expect(installClosesApp("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15")).toBe(false);
  });

  it("the fixture offers what dw-app offers", () => {
    expect(isOffered("0.2.0", "0.2.1")).toBe(true);
    expect(isOffered("0.2.0", "0.2.0")).toBe(false);
    expect(isOffered("0.2.0", "0.1.9")).toBe(false);
    expect(isOffered("0.2.0", "0.3.0-rc.1")).toBe(false);
    expect(isOffered("0.2.0", "0.2.1+meta")).toBe(false);
    expect(isOfferedOn("candidate", "0.2.0-rc.1", "0.2.0-rc.2")).toBe(true);
    expect(isOfferedOn("candidate", "0.2.0-rc.2", "0.2.0-rc.10")).toBe(true);
    expect(isOfferedOn("candidate", "0.2.0-rc.1", "0.2.0")).toBe(false);
    expect(isOfferedOn("candidate", "0.2.0-rc.1", "0.3.0-rc.1")).toBe(true);
    expect(isOfferedOn("candidate", "0.2.0-rc.2", "0.2.0-rc.1")).toBe(false);
    expect(isOfferedOn("candidate", "0.2.0", "0.2.0-rc.3")).toBe(false);
    expect(isOfferedOn("candidate", "0.2.0-rc.1", "0.2.0-beta.2")).toBe(false);
    expect(isOfferedOn("candidate", "0.2.0-rc.1", "0.2.0-signcheck.1")).toBe(false);
    expect(isOfferedOn("stable", "0.2.0-rc.1", "0.2.0-rc.2")).toBe(false);
    expect(isOfferedOn("stable", "0.2.0-rc.1", "0.2.0")).toBe(true);
    expect(compareVersions("1.0.0-rc.2", "1.0.0-rc.10")).toBeLessThan(0);
    expect(compareVersions("1.0.0-alpha", "1.0.0-alpha.1")).toBeLessThan(0);
    expect(runningVersion("1.0.0", "1.0.0-rc.6")).toBe("1.0.0-rc.6");
    expect(runningVersion("1.0.0", "1.0.1-rc.1")).toBe("1.0.0");
    expect(runningVersion("1.0.0", "not a version")).toBe("1.0.0");
  });
});

describe("the release-candidate track", () => {
  const candidateBuild = (serves: string, more: Partial<Options> = {}) => install("available", undefined, { updateCandidate: serves, ...more });
  const choose = async (channel: "stable" | "candidate") => b.setUiSettings({ ...(await b.uiSettings()), updateChannel: channel });

  it("starts off, and a stable build offers no candidate track", async () => {
    expect(DEFAULT_PREFS.updateChannel).toBe("stable");
    expect((await b.uiSettings()).updateChannel).toBe("stable");
    install("available", "0.3.0");
    await choose("candidate");
    fixture.world.updates.servesCandidate = "0.4.0-rc.1";
    const model = new UpdatesModel(b);
    await model.check();
    expect(model.status).toMatchObject({ channel: "stable", candidates: false });
    expect(model.view).toEqual({ kind: "found", version: "0.3.0" });
  });

  it("a release candidate that is not on the track is offered the stable release, never a candidate", async () => {
    for (const [serves, view] of [
      [null, { kind: "upToDate" }],
      ["0.1.0", { kind: "found", version: "0.1.0" }],
    ] as const) {
      candidateBuild("0.2.0-rc.1");
      fixture.world.updates.serves = serves;
      const model = new UpdatesModel(b);
      await model.check();
      expect(model.status).toMatchObject({ availability: "available", channel: "stable", candidates: true });
      expect(model.view).toEqual(view);
      expect(feedReads()).toBe(1);
    }
  });

  it("on the track, the newer of the stable release and the candidate is offered", async () => {
    for (const [serves, candidate, version] of [
      ["0.1.0", "0.1.0-rc.1", "0.1.0"],
      ["0.1.0", "0.1.0-rc.9", "0.1.0"],
      ["0.1.0", "0.1.1-rc.1", "0.1.1-rc.1"],
    ]) {
      candidateBuild(candidate, { updateTrack: "candidate" });
      fixture.world.updates.serves = serves;
      const model = new UpdatesModel(b);
      await model.check();
      expect(model.view).toEqual({ kind: "found", version });
      expect(feedReads()).toBe(2);
      await model.install();
      expect(model.view).toEqual({ kind: "installed", version });
    }
  });

  it("a release candidate without the stable feed checks nothing off the track and says why", async () => {
    candidateBuild("0.1.0-rc.2");
    fixture.world.updates.feeds.stable = false;
    const model = new UpdatesModel(b);
    await model.load();
    expect(model.status).toMatchObject({ channel: "stable", candidates: true });
    expect(model.view).toEqual({ kind: "unavailable", reason: "noStableFeed" });
    expect(unavailableText("noStableFeed")).toMatch(/release candidate/i);
    expect(await automaticCheck(model, ON)).toBeNull();
    await model.check();
    expect(model.problem).not.toBeNull();
    expect(feedReads()).toBe(0);
  });

  it("the candidate feed offers only a newer candidate: no stable release, nothing older", async () => {
    for (const [serves, view] of [
      ["0.1.0-rc.2", { kind: "found", version: "0.1.0-rc.2" }],
      ["0.2.0-rc.1", { kind: "found", version: "0.2.0-rc.1" }],
      ["0.1.0", { kind: "upToDate" }],
      ["0.2.0", { kind: "upToDate" }],
      ["0.1.0-rc.1", { kind: "upToDate" }],
      ["0.0.9", { kind: "upToDate" }],
      ["0.1.0-beta.9", { kind: "upToDate" }],
    ] as const) {
      candidateBuild(serves, { updateTrack: "candidate" });
      const model = new UpdatesModel(b);
      await model.check();
      expect(model.status).toMatchObject({ availability: "available", channel: "candidate" });
      expect(model.view).toEqual(view);
    }
  });

  it("turning it off drops the found candidate and checks nothing older", async () => {
    candidateBuild("0.1.0-rc.2", { updateTrack: "candidate" });
    const model = new UpdatesModel(b);
    await model.check();
    expect(model.view).toEqual({ kind: "found", version: "0.1.0-rc.2" });
    await choose("stable");
    await model.load();
    expect(model.view).toEqual({ kind: "idle" });
    await model.check();
    expect(model.view).toEqual({ kind: "upToDate" });
    await expect(b.installUpdate("0.1.0-rc.2")).rejects.toMatchObject({ code: "app.update_state" });
  });

  it("checks every 6 hours on the track, and once a day again off it", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    candidateBuild("0.1.0-rc.2");
    const model = new UpdatesModel(b);
    const reads = async () => {
      const before = feedReads();
      await automaticCheck(model, ON);
      return feedReads() > before;
    };
    expect(await reads()).toBe(true);
    const start = Date.now();
    vi.setSystemTime(start + 6 * HOUR);
    expect(await reads()).toBe(false);
    await choose("candidate");
    await model.load();
    vi.setSystemTime(start + 6 * HOUR - 1);
    expect(await reads()).toBe(false);
    vi.setSystemTime(start + 6 * HOUR);
    expect(await reads()).toBe(true);
    await choose("stable");
    await model.load();
    vi.setSystemTime(start + 12 * HOUR);
    expect(await reads()).toBe(false);
    vi.setSystemTime(start + 30 * HOUR);
    expect(await reads()).toBe(true);
  });

  it("a found update belongs to its track", async () => {
    install("available", "0.3.0");
    fixture.world.updates.feeds = { stable: true, candidate: true };
    fixture.world.updates.servesCandidate = "0.4.0-rc.1";
    const model = new UpdatesModel(b);
    await model.check();
    expect(model.view).toEqual({ kind: "found", version: "0.3.0" });
    await choose("candidate");
    await model.load();
    expect(model.view).toEqual({ kind: "idle" });
    expect(model.status!.channel).toBe("candidate");
    await model.check();
    expect(model.view).toEqual({ kind: "found", version: "0.4.0-rc.1" });
    await model.install();
    expect(model.view).toEqual({ kind: "installed", version: "0.4.0-rc.1" });
  });

  it("the track stays put while an update is put in place", () => {
    expect(channelLocked({ kind: "found", version: "0.3.0" }, false)).toBe(false);
    expect(channelLocked({ kind: "found", version: "0.3.0" }, true)).toBe(true);
    expect(channelLocked({ kind: "installing", version: "0.3.0" }, false)).toBe(true);
    expect(channelLocked({ kind: "restartRequired", version: "0.3.0" }, false)).toBe(true);
  });
});
