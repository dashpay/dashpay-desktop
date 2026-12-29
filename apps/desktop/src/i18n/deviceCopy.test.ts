import { afterEach, describe, expect, it } from "vitest";
import { installDeviceBridge, webDeviceInfo, type DeviceOs } from "../app/device";
import { DEFAULT_PREFS, ui } from "../app/ui";
import { flatten, tokenize, type Message } from "./core";
import { productName, variantBase, variantKeys } from "./deviceCopy";
import { en } from "./en";
import { byTag, loadLanguage, t } from "./index";
import { TRANSLATED } from "./testing";

const AGENTS: Record<"macos" | "ios" | "android", string> = {
  macos: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)",
  ios: "Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148",
  android: "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36",
};
const onDevice = (os: keyof typeof AGENTS) => installDeviceBridge({ info: webDeviceInfo(AGENTS[os], "") });

const english = flatten(en);
const variants = [...english.keys()].filter((k) => variantBase(k) !== null);
const texts = (m: Message) => (typeof m === "string" ? [m] : Object.values(m).filter((v): v is string => typeof v === "string"));
const shape = (m: Message) => {
  const all = texts(m).flatMap(tokenize).filter((x) => x.kind !== "text");
  return [...new Set(all.map((x) => (x.kind === "param" ? `{${x.name}}` : `<${x.kind === "close" ? "/" : ""}${x.tag}>`)))].sort();
};

afterEach(() => {
  onDevice("macos");
  ui.set({ prefs: DEFAULT_PREFS });
});

describe("device variant keys", () => {
  it("asks for the OS's wording, then a phone's, and none on a computer", () => {
    expect(variantKeys("a.b", { os: "ios", mobile: true })).toEqual(["a.b@ios", "a.b@mobile"]);
    expect(variantKeys("a.b", { os: "android", mobile: true })).toEqual(["a.b@android", "a.b@mobile"]);
    for (const os of ["macos", "windows", "linux", "web"] as DeviceOs[]) expect(variantKeys("a.b", { os, mobile: false })).toEqual([]);
    expect(variantBase("home.backupReminder.text@mobile")).toBe("home.backupReminder.text");
    expect(variantBase("home.backupReminder.text")).toBeNull();
    expect(variantBase("x.y@desktop")).toBeNull();
  });

  it("each stands beside its message, with its placeholders (or fewer), its tags and its plural forms", () => {
    expect(variants.length).toBeGreaterThan(40);
    for (const key of variants) {
      const base = english.get(variantBase(key)!);
      expect(base, key).toBeDefined();
      const variant = english.get(key)!;
      // A device may leave out what it has no use for (a shortcut), never add or change one.
      expect(shape(base!), key).toEqual(expect.arrayContaining(shape(variant)));
      expect(shape(variant).filter((x) => x.startsWith("<")), key).toEqual(shape(base!).filter((x) => x.startsWith("<")));
      expect(typeof variant, key).toBe(typeof base);
      if (typeof base !== "string") expect(Object.keys(variant).sort(), key).toEqual(Object.keys(base!).sort());
    }
  });
});

describe("t on each device", () => {
  it("reads every message as written on a computer", () => {
    onDevice("macos");
    expect(t("settings.security.turnOffText")).toBe(en.settings.security.turnOffText);
    expect(t("onboarding.welcome.title")).toBe("Welcome to DashPay Desktop");
    expect(t("settings.security.protectedBy.screenLock")).toBe(en.settings.security.protectedBy.screenLock);
  });

  it("takes the phone's wording and name on a phone, and the OS's own where it has one", () => {
    onDevice("android");
    expect(t("settings.security.turnOffText")).toBe(en.settings.security["turnOffText@mobile"]);
    expect(t("onboarding.welcome.title")).toBe("Welcome to DashPay");
    expect(t("settings.security.protectedBy.screenLock")).toBe(en.settings.security.protectedBy.screenLock);
    expect(t("settings.security.encrypt")).toBe("Encrypt wallet");
    // A payment held until a restart names the app as a phone calls it, in the result and in the form.
    expect(t("pay.result.notSent.heldUntilRestart")).toBe("Its coins stay reserved until you restart DashPay. Then abandon it in Activity to get them back.");
    expect(t("pay.error.heldUntilRestart")).toBe("Not sent, but its coins stay reserved until you restart DashPay. Then abandon it in Activity to get them back.");
    onDevice("ios");
    expect(t("settings.security.protectedBy.screenLock")).toBe(en.settings.security.protectedBy["screenLock@ios"]);
    expect(t("masternodes.myMasternodes.untrack.keys", { count: 2 })).toBe("The 2 keys you added for it are deleted from DashPay on this device, in every wallet. Keep your own copy if you'll need them again.");
  });

  it("keeps a language's own words on a phone where it translated the message", async () => {
    await loadLanguage(byTag("de"));
    onDevice("ios");
    ui.set({ prefs: { ...DEFAULT_PREFS, language: "de" } });
    expect(t("settings.general.language")).toBe("Sprache");
  });
});

describe("the catalogs", () => {
  it("translate a message's device wording wherever they translate the message", () => {
    for (const l of TRANSLATED) {
      const own = new Set(Object.keys(l.overrides));
      for (const key of variants) if (own.has(variantBase(key)!)) expect(own.has(key), `${l.tag} ${key}`).toBe(true);
      for (const key of own) if (variantBase(key) !== null) expect(own.has(variantBase(key)!), `${l.tag} ${key}`).toBe(true);
    }
  });

  // The sweep: English that speaks of a computer or a window says it another way on a phone. A
  // message only a computer shows is listed with why.
  const DESKTOP_ONLY: Record<string, string> = {
    "shell.sidebar.collapse": "the sidebar is the regular layout's",
    "shell.sidebar.expand": "the sidebar is the regular layout's",
    "settings.backups.showFolderFailed": "Show Folder needs capabilities.fileManager",
    "settings.backups.showFolder": "Show Folder needs capabilities.fileManager",
    "settings.backups.noFolderYet": "Show Folder needs capabilities.fileManager",
    "settings.backups.folder": "Folder row needs capabilities.fileManager",
    "settings.backups.copyFolder": "Folder copy button needs capabilities.fileManager",
    "settings.about.logs.hint": "Open logs folder needs capabilities.fileManager",
    "settings.about.logs.open": "Open logs folder needs capabilities.fileManager",
    "settings.about.logs.failed": "Open logs folder needs capabilities.fileManager",
    "settings.about.logs.failedPath": "Open logs folder needs capabilities.fileManager",
    "settings.about.logs.copyPath": "Open logs folder needs capabilities.fileManager",
    "settings.about.backups": "About lists the folders only with capabilities.fileManager",
    "settings.about.copyBackups": "About lists the folders only with capabilities.fileManager",
    "lock.biometric.touchId": "named only on an iPhone whose biometrics are Touch ID (LockScreen picks by os and kind)",
    "lock.method.touchId": "named only on an iPhone whose biometrics are Touch ID (unlockMethod picks by os and kind)",
    "lock.methodTitle.touchId": "named only on an iPhone whose biometrics are Touch ID (biometricMethod picks by os and kind)",
    "lock.device.system.touchId.biometricText": "named only on an iPhone whose biometrics are Touch ID (devicePrompt picks by biometricMethod)",
    "lock.device.system.touchId.enrollText": "named only on an iPhone whose biometrics are Touch ID (devicePrompt picks by biometricMethod)",
    "lock.device.system.touchId.biometricConfirmText": "named only on an iPhone whose biometrics are Touch ID (devicePrompt picks by biometricMethod)",
    "lock.device.system.touchId.pinEnrollText": "named only on an iPhone whose biometrics are Touch ID (devicePrompt picks by biometricMethod)",
    "settings.updates.unavailable.moveToApplications": "macOS disk images only",
    "components.camera.deniedMac": "macOS only (CameraScanSheet picks by device.info.os)",
    "components.camera.deniedWindows": "Windows only (CameraScanSheet picks by device.info.os)",
    "components.camera.deniedLinux": "Linux only (CameraScanSheet picks by device.info.os)",
    "contacts.scan.screenUnavailable": "the Screen source is a computer's",
    "dex.buy.expired": "a deposit window is a time window",
    "masternodes.governance.numbersSheet.cycleValue": "a payout window is a block window",
    "settings.security.quickUnlockUnavailable": "Settings shows Touch ID and Windows Hello quick unlock only on a computer (Security hides DeviceUnlock on a phone)",
    "settings.security.helloSetup": "Settings shows Touch ID and Windows Hello quick unlock only on a computer (Security hides DeviceUnlock on a phone)",
    "settings.security.helloUnsupported": "Settings shows Touch ID and Windows Hello quick unlock only on a computer (Security hides DeviceUnlock on a phone)",
    "settings.security.helloRetry": "Settings shows Touch ID and Windows Hello quick unlock only on a computer (Security hides DeviceUnlock on a phone)",
    "onboarding.hardware.local": "a Trezor is added only on a computer (Onboarding offers it only off the phone)",
    "onboarding.hardware.recovery": "a Trezor is added only on a computer (Onboarding offers it only off the phone)",
    "onboarding.hardware.noPassphrase": "a Trezor is added only on a computer (Onboarding offers it only off the phone)",
    "onboarding.hardware.ready": "a Trezor is added only on a computer (Onboarding offers it only off the phone)",
    "onboarding.hardware.prompt.pinText": "a Trezor prompt shows only on a computer (dw-hw opens no USB device on a phone)",
    "onboarding.hardware.prompt.recovery": "a Trezor prompt shows only on a computer (dw-hw opens no USB device on a phone)",
    "onboarding.hardware.prompt.trust": "a Trezor prompt shows only on a computer (dw-hw opens no USB device on a phone)",
    "settings.wallets.removeTrezorQuestion": "a Trezor account is added only on a computer (Onboarding offers it only off the phone)",
    "dashpay.join.trezor": "a Trezor account is added only on a computer (Onboarding offers it only off the phone)",
  };
  it("give a phone its own words for a computer, a window, a click or a keyboard shortcut", () => {
    const desktopish = /\bthis computer\b|\byour computer\b|\bcomputer's\b|\bthis window\b|\bthe window\b|\bclick\b|\bkeyboard shortcut|\bscreenshot shortcut|\bdata folder\b|\bfile manager\b|Windows Hello|System Settings|\bsystem login\b|Touch ID|\bfolder\b|\bfile path\b|\bdisk\b/i;
    const missing = [...english.entries()]
      // The store-upgrade refusals are MG's copy, word for word with copy.rs: their phone wording
      // waits on that decision (their "data folder" is the app's sandbox on a phone).
      .filter(([key, m]) => variantBase(key) === null && !(key in DESKTOP_ONLY) && !key.startsWith("storeUpgrade.") && !key.startsWith("native.desktop.") && texts(m).some((x) => desktopish.test(x)))
      .filter(([key]) => !english.has(`${key}@mobile`) && !(english.has(`${key}@ios`) && english.has(`${key}@android`)))
      .map(([key]) => key);
    expect(missing).toEqual([]);
  });
});

describe("productName", () => {
  it("is DashPay on a phone and leaves a computer's text alone", () => {
    expect(productName("Welcome to DashPay Desktop", "en", false)).toBe("Welcome to DashPay Desktop");
    expect(productName("Welcome to DashPay Desktop", "en", true)).toBe("Welcome to DashPay");
  });

  it("gives Korean the particle that follows the shorter name's last sound", () => {
    expect(productName("DashPay Desktop을 닫았다면", "ko", true)).toBe("DashPay를 닫았다면");
    expect(productName("DashPay Desktop이 시작되면", "ko", true)).toBe("DashPay가 시작되면");
    expect(productName("DashPay Desktop은 지갑을", "ko", true)).toBe("DashPay는 지갑을");
    expect(productName("DashPay Desktop과 함께", "ko", true)).toBe("DashPay와 함께");
    expect(productName("DashPay Desktop으로 보내기", "ko", true)).toBe("DashPay로 보내기");
    expect(productName("DashPay Desktop 자체 화면", "ko", true)).toBe("DashPay 자체 화면");
    expect(productName("DashPay Desktop의 언어", "ko", true)).toBe("DashPay의 언어");
    expect(productName("DashPay Desktop을 닫았다면", "ko", false)).toBe("DashPay Desktop을 닫았다면");
  });

  it("names the app in Korean through t on a phone", async () => {
    await loadLanguage(byTag("ko"));
    onDevice("ios");
    ui.set({ prefs: { ...DEFAULT_PREFS, language: "ko" } });
    for (const [key, m] of Object.entries(TRANSLATED.find((l) => l.tag === "ko")!.overrides)) {
      if (typeof m !== "string" || !m.includes("DashPay Desktop") || /\{/.test(m)) continue;
      const shown = (t as unknown as (key: string) => string)(key);
      expect(shown, key).not.toContain("Desktop");
      expect(shown, key).not.toMatch(/DashPay(을|이 |은|과|으로)/);
    }
  });
});
