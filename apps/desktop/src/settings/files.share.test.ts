// A phone's share sheet says whether a backup or a Core export went anywhere (`shared`), when it
// can tell: one that sent nothing neither completes the backup reminder nor shows the export done;
// one that can't tell (`null` on a phone: anything but iOS's Save to Files) keeps the reminder and shows the
// export with its cautious line; a computer (`null`) is as before.

import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { IpcBackend } from "../api/tauri";
import { device, installDeviceBridge, webDeviceInfo } from "../app/device";
import { installFixture, type FixtureHandle } from "../fixture";
import { FIXTURE_PASSPHRASE as PASS, FIXTURE_WALLET_ID as A } from "../fixture/scenarios";
import { BackupModel, ExportModel, FilesText } from "./files";

const completed = vi.hoisted(() => [] as string[]);
vi.mock("../app/backupReminder", () => ({ completeBackupReminder: (walletId: string) => void completed.push(walletId) }));

const AT = new Date(2026, 9, 6, 9, 5);
const ANDROID = "Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36";

/** Runs `body` as an Android phone. */
async function onAndroid(body: () => Promise<void>) {
  const desktop = device.info;
  installDeviceBridge({ info: webDeviceInfo(ANDROID, "") });
  try {
    expect(device.info.mobile).toBe(true);
    await body();
  } finally {
    installDeviceBridge({ info: desktop });
  }
}

let fixture: FixtureHandle;
let b: IpcBackend;
beforeEach(() => {
  vi.stubGlobal("window", globalThis);
  fixture = installFixture({ scenario: "funded" });
  b = new IpcBackend("fixture", () => fixture.now, fixture.locale);
  completed.length = 0;
});
afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
});

describe("a backup handed to the share sheet", () => {
  it("a backup that is no longer in the app: \"Save a copy\" says so, and what to do", async () => {
    const [listed] = await b.backups();
    fixture.world.tools.files.listedBackups = [];
    const model = new BackupModel(b, () => AT);
    await model.share(listed!);
    expect([model.working, model.done, model.error]).toEqual([false, null, "This backup is no longer in the app. Choose another one from the list."]);
    fixture.fail("share_backup", "rpc");
    await model.share(listed!);
    expect(model.error).not.toBe("This backup is no longer in the app. Choose another one from the list.");
  });

  it.each([
    [true, [A]],
    [null, [A]],
  ] as const)("shared %s: the reminder completes for %j", async (outcome, expected) => {
    fixture.world.settings.shareOutcome = outcome;
    const model = new BackupModel(b, () => AT);
    await model.backup(A, "Main", null, null);
    expect(model.error).toBeNull();
    expect(model.done?.shared).toBe(outcome);
    expect(completed).toEqual(expected);
  });

  it("one that sent it nowhere: nothing is said to be saved, and it can be tried again", async () => {
    fixture.world.settings.shareOutcome = false;
    const model = new BackupModel(b, () => AT);
    await model.backup(A, "Main", null, null);
    expect(model.done).toBeNull();
    expect(model.error).toBe("The backup wasn't saved outside the app. Try again and choose where to save it.");
    expect(completed).toEqual([]);
    fixture.world.settings.shareOutcome = true;
    // Within the same second: its own file.
    await model.backup(A, "Main", null, null);
    expect([model.error, model.done?.shared, model.done?.path.split("/").pop()]).toEqual([null, true, "Main-2026-10-06-09-05-01.dwbackup"]);
    expect(completed).toEqual([A]);
  });

  it("a phone that can't tell keeps the reminder until the user says it saved the file", async () => {
    fixture.world.settings.shareOutcome = null;
    await onAndroid(async () => {
      const model = new BackupModel(b, () => AT);
      await model.backup(A, "Main", null, null);
      expect(model.done?.shared).toBeNull();
      expect(model.unsure).toBe(true);
      expect(completed).toEqual([]);
      model.again();
      expect([model.done, model.unsure, completed]).toEqual([null, false, []]);
      await model.backup(A, "Main again", null, null);
      expect(model.unsure).toBe(true);
      model.savedIt();
      expect(completed).toEqual([A]);
    });
  });

  it("Save a copy of a listed backup says the same, and a refused one why", async () => {
    const [listed] = await b.automaticBackups(null);
    const model = new BackupModel(b, () => AT);
    fixture.world.settings.shareOutcome = false;
    await model.share(listed);
    expect([model.done, model.error]).toEqual([null, "The backup wasn't saved outside the app. Try again and choose where to save it."]);
    fixture.world.settings.shareOutcome = true;
    await model.share(listed);
    expect([model.error, model.done?.path, model.done?.shared]).toEqual([null, listed.path, true]);
    expect(completed).toEqual([listed.walletId]);
    await model.share({ ...listed, path: "/etc/passwd" });
    expect([model.done, model.error === null]).toEqual([null, false]);
  });

  it("a copy an earlier passphrase opens ends no reminder; another vault's does once the wallet came back from it", async () => {
    const [listed] = await b.backups();
    fixture.world.settings.shareOutcome = true;
    fixture.world.settings.files[listed.path] = { info: { kind: "dwBackup" } as never, passphrase: "an earlier one", wallets: [] };
    const model = new BackupModel(b, () => AT);
    await model.share(listed);
    expect([model.done?.shared, completed]).toEqual([true, []]);
    model.savedIt();
    expect(completed).toEqual([]);
    // Restored with today's passphrase by this phone's own key: that opens no copy elsewhere.
    await model.share(listed, true);
    expect(completed).toEqual([]);
    fixture.world.settings.foreign = [listed.path];
    await model.share(listed);
    expect(completed).toEqual([]);
    await model.share(listed, true);
    expect(completed).toEqual([listed.walletId]);
  });

  it("the list is read again for each file written, wherever it went, and for one that is gone", async () => {
    const model = new BackupModel(b, () => AT);
    const [listed] = await b.backups();
    for (const outcome of [true, false]) {
      const before = model.listStale;
      fixture.world.settings.shareOutcome = outcome;
      await model.backup(A, "Main", null, null);
      expect(model.listStale).toBe(before + 1);
    }
    const before = model.listStale;
    await model.share(listed);
    expect(model.listStale).toBe(before);
    fixture.world.tools.files.listedBackups = [];
    await model.share(listed);
    expect(model.listStale).toBe(before + 1);
  });

  it("a computer or a sheet that could tell asks nothing", async () => {
    for (const outcome of [null, true, false]) {
      fixture.world.settings.shareOutcome = outcome;
      const model = new BackupModel(b, () => AT);
      await model.backup(A, `Main${String(outcome)}`, null, null);
      expect(model.unsure).toBe(false);
    }
  });
});

describe("a Core export handed to the share sheet", () => {
  it.each([true, null])("shared %s: the export is done", async (outcome) => {
    fixture.world.settings.shareOutcome = outcome;
    const model = new ExportModel(b, () => AT, A, "Main");
    await model.load();
    await model.export("dumpWallet", PASS);
    expect(model.step).toBe("done");
    expect(model.done?.shared).toBe(outcome);
  });

  it("a phone that can't tell shows it done, with the line to keep any copy safe", async () => {
    fixture.world.settings.shareOutcome = null;
    await onAndroid(async () => {
      const model = new ExportModel(b, () => AT, A, "Main");
      await model.load();
      await model.export("dumpWallet", PASS);
      expect(model.step).toBe("done");
      expect(FilesText.exported(model.done!.keyCount, model.done!.path)).toContain("Keep any copy you made safe");
    });
  });

  it("sent nowhere (cancelled, or the sheet never showed): back to the choice, no error", async () => {
    fixture.world.settings.shareOutcome = false;
    const model = new ExportModel(b, () => AT, A, "Main");
    await model.load();
    await model.export("dumpWallet", PASS);
    expect(model.step).toBe("confirm");
    expect(model.done).toBeNull();
    expect(model.error).toBeNull();
    expect(fixture.calls).toContain("export_for_core");
  });
});
