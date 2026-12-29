// What the device the renderer runs on can do, in one place: the OS, whether it is a phone, and
// its native capabilities (haptics, share sheet, camera scan, biometrics, system back). Screens and
// primitives ask here and never sniff the platform themselves; every call is a no-op where the
// device lacks it, so a desktop window needs no branch.
//
// Inside the app the native shell answers: `installNativeDevice` (at boot) reads dw-app's
// `device_info` and routes each call to its `device_*` command (rust/crates/dw-app/src/api/device.rs,
// backed on a phone by the official Tauri plugins and tauri-plugin-dw-device). Before that, and in a
// browser, the facts come from the web view itself, and the fixture build can pretend to be a phone
// with `?device=ios` or `?device=android`.
//
// Adding a call: a `device_*` command in dw-app, an optional method on `DeviceBridge`, its native
// wiring in `nativeBridge`, and a no-op-safe wrapper on `device`.

import * as cmd from "../api/generated/commands";
import type { DeviceInfo as NativeInfo, PastePlace, ScannerStart, ShareOutcome, ShellTexts } from "../api/generated/types";
import { overOwnSurface } from "./appPresence";

export type DeviceOs = "macos" | "windows" | "linux" | "ios" | "android" | "web";
export type HapticKind = "selection" | "light" | "success" | "warning" | "error";
/** The status bar's icons: `light` over a dark or coloured band (Home's blue header), `dark` over a light page. */
export type StatusBarStyle = "light" | "dark";

export interface DeviceCapabilities {
  /** The shell can give a tap, success or error feel. */
  haptics: boolean;
  /** The OS share sheet (text, a link, an image). */
  share: boolean;
  /** A live camera QR scanner the OS provides (otherwise the web camera sheet is used). */
  nativeScan: boolean;
  /** Face ID, Touch ID, or the Android biometric prompt can unlock the wallet (the vault's
   * biometric unlock, docs/design/MOBILE-UNLOCK.md; the key never reaches the renderer). */
  biometrics: boolean;
  /** A system back gesture or button (Android back, iOS edge swipe): the shell routes it to history. */
  systemBack: boolean;
  /** A desktop's screen to read a QR code from (the OS region picker); a phone has none. */
  screenCapture: boolean;
  /** Clipboard text can be read on request (Paste beside a field). */
  pasteText: boolean;
  /** A file manager the app can show a folder in, and folders the user browses (a computer). */
  fileManager: boolean;
  /** The OS's open dialog hands back a file the app can read. A computer's does; a phone's document
   * picker names a document, which the shell copies in, so a phone says so (`canPickFiles`). */
  filePicker?: boolean;
  /** The app can start with the user's session (a computer's login items). */
  launchAtLogin: boolean;
  /** The app downloads and installs its own updates (an app store updates a phone's). */
  selfUpdate: boolean;
  /** A shown secret is really kept out of screenshots, recordings and the app switcher. */
  screenProtection: boolean;
  /** The OS can show the app's notifications (`notifications`, `notify`). */
  notifications: boolean;
  /** `openMaps` opens the OS maps app. */
  maps: boolean;
  /** The shell sets full brightness and keeps the screen on (`screenBright`). */
  screenBright?: boolean;
  /** The shell asks the OS where the device is (`locate`). */
  locate?: boolean;
  /** `openAppSettings` opens the app's page in the OS settings (iOS app-settings:, Android
   * ACTION_APPLICATION_DETAILS_SETTINGS), where a refused permission is turned back on. */
  appSettings?: boolean;
  /** `openLocationSettings` opens the system's location switch (Android
   * ACTION_LOCATION_SOURCE_SETTINGS), where location turned off for the whole phone is turned on. */
  locationSettings?: boolean;
  /** `pasteButton` puts the system's one-tap Paste button (iOS 16+'s UIPasteControl) over the
   * renderer's own; its text arrives as the shell event `pasted`. */
  pasteButton?: boolean;
  /** Settings lists the experimental features: a computer, and a phone's test build. */
  experiments?: boolean;
  /** `share` takes `supportLog`: the shell keeps a log it can hand over. */
  supportLog?: boolean;
}

export type BiometricKind = "face" | "fingerprint";

export interface DeviceInfo {
  os: DeviceOs;
  /** What the biometric unlock reads, where `capabilities.biometrics` (Face ID, a fingerprint). */
  biometricKind?: BiometricKind;
  /** A phone or tablet build: touch first, the OS keyboard, no hover. */
  mobile: boolean;
  /** The OS's text size as a factor of its default (1.3 at 130 %), where the shell reads one. The
   * phone layout's type scales by it. */
  textScale?: number;
  /** The system's region (`DE`), where the shell reads it: WebKit names the page another one for a
   * language it ships no such locale of. Read through `regionLocale` (i18n). */
  region?: string;
  capabilities: DeviceCapabilities;
}

/** A point on the map, in degrees. */
export interface GeoPoint {
  lat: number;
  lon: number;
}

/** Where to give directions to: a point, and the name the maps app shows for it. */
export interface MapTarget extends GeoPoint {
  label: string;
}

/** A location fix, or why there is none. */
/** `recent`: the OS's last fix, answered at once; `locate(true)` brings a newer one. `dismissed`: no
 * this time, and the next request asks again; `denied`: only the app's Settings page can change it;
 * `off`: location is off for the whole phone, which no app setting turns on. */
export type Located = { kind: "found"; at: GeoPoint; recent?: boolean } | { kind: "denied" } | { kind: "dismissed" } | { kind: "off" } | { kind: "unavailable" };

export interface ShareContent {
  title?: string;
  text?: string;
  url?: string;
  /** A file (a CSV, a QR image); the native share sheet only. */
  file?: { name: string; mimeType: string; dataBase64: string };
  /** The text goes as a file with the app's log after it (`capabilities.supportLog`). */
  supportLog?: boolean;
}

export type NotificationPermission = "granted" | "denied" | "prompt";

/** What the native shell supplies. Every call may reject; callers treat that as "not done". */
export interface DeviceBridge {
  info: DeviceInfo;
  haptic?(kind: HapticKind): Promise<void>;
  share?(content: ShareContent): Promise<ShareOutcome>;
  /** Starts the native live QR scanner preview behind the transparent web view; decoded codes
   * arrive as the shell event `scanned`. */
  scannerStart?(): Promise<ScannerStart>;
  /** Stops the native live QR scanner and removes its preview view. */
  scannerStop?(): Promise<void>;
  /** Turns the active native scanner's torch on or off; answers the resulting state. */
  scannerTorch?(on: boolean): Promise<boolean>;
  /** The OS's location fix (it asks the user for permission itself). */
  locate?(fresh: boolean): Promise<Located>;
  /** The clipboard's text (a native clipboard plugin). */
  pasteText?(): Promise<string>;
  /** A secret onto the clipboard marked sensitive, cleared after a while if still there (Android). */
  copySecret?(text: string): Promise<void>;
  /** Sets the colour of the OS status bar's icons (clock, battery) over the page. */
  statusBar?(style: StatusBarStyle): Promise<void>;
  /** Opens the OS's maps app at an address or `lat,lon`. */
  openMaps?(query: string): Promise<void>;
  /** Opens the app's page in the OS settings. */
  openAppSettings?(): Promise<void>;
  /** Opens the system's location switch. */
  openLocationSettings?(): Promise<void>;
  /** The system Paste button over the box at `place`, or removed (`null`); `true` when it shows. */
  pasteButton?(place: PastePlace | null): Promise<boolean>;
  /** Whether the clipboard holds text, read without asking the user. */
  pasteHint?(): Promise<boolean>;
  /** Whether the connection may charge for data, or there is none. */
  metered?(): Promise<boolean>;
  notifications?(ask: boolean): Promise<NotificationPermission>;
  notify?(title: string, body: string): Promise<void>;
  /** The shell's words outside the web view (app/shellTexts.ts). */
  setShellTexts?(texts: ShellTexts): Promise<void>;
  /** `true`: the screen at full brightness and kept on (a code shown to a till's scanner);
   * `false`: the user's brightness and the OS's sleep back. A native `device_set_screen_bright`
   * command (spec: SPEND, fix wave 1); the native lane wires it in `nativeBridge`. */
  screenBright?(on: boolean): Promise<void>;
  /** The renderer drew the app's return: the shell takes away the cover it laid over the app as
   * it stopped (a phone, app/returnCover.ts). */
  uncover?(): Promise<void>;
  /** The page loaded and listens for the shell's events: a phone repeats a `front` a reloaded page
   * missed (dw-app `device_page_loaded`). */
  pageLoaded?(): Promise<void>;
}

function osFromAgent(agent: string, touchPoints: number): DeviceOs {
  if (/Android/i.test(agent)) return "android";
  if (/iPhone|iPad|iPod/i.test(agent)) return "ios";
  // iPadOS reports a Mac; only it has a touch screen.
  if (/Macintosh/i.test(agent) && touchPoints > 1) return "ios";
  if (/Mac/i.test(agent)) return "macos";
  if (/Windows/i.test(agent)) return "windows";
  if (/Linux|X11/i.test(agent)) return "linux";
  return "web";
}

/** The facts the web view itself can tell, before (or without) a native bridge. */
export function webDeviceInfo(agent: string, search: string, nav?: Partial<Pick<Navigator, "share" | "vibrate" | "maxTouchPoints" | "clipboard">>): DeviceInfo {
  const params = new URLSearchParams(search);
  const forced = params.get("device");
  const os = forced === "ios" || forced === "android" ? forced : osFromAgent(agent, nav?.maxTouchPoints ?? 0);
  const mobile = os === "ios" || os === "android";
  // The fixture build's phone has Face ID or a fingerprint unless `?phoneLock=passcode|none` says
  // it has only a passcode or no lock (fixture/phone.ts); `?biometrics=1` keeps them on.
  const phoneLock = params.get("phoneLock");
  const biometrics = mobile && forced !== null && (phoneLock === null || phoneLock === "biometric" || params.get("biometrics") === "1");
  // The fixture build can show OS notifications (`&notifications=1`, `=granted` already allowed,
  // `=refuse` refused when asked): `fixtureNotifications` records them.
  const notifications = mobile && ["1", "granted", "refuse"].includes(params.get("notifications") ?? "");
  // The fixture build can set the OS text size (`?textScale=1.3`).
  const textScale = Number(params.get("textScale"));
  // The fixture build can set the system's region (`&region=DE`); its first currency stays fixed.
  const region = params.get("region");
  return {
    os,
    mobile,
    ...(mobile && textScale > 0 ? { textScale } : {}),
    ...(region ? { region } : {}),
    ...(biometrics ? { biometricKind: os === "ios" ? ("face" as const) : ("fingerprint" as const) } : {}),
    capabilities: {
      haptics: mobile && typeof nav?.vibrate === "function",
      share: mobile && typeof nav?.share === "function",
      // The fixture build's phone has a native scanner (`&nativeScan=1`): `fixtureScanner` stands in for it.
      nativeScan: mobile && params.get("nativeScan") === "1",
      biometrics,
      systemBack: mobile,
      screenCapture: !mobile,
      pasteText: typeof nav?.clipboard?.readText === "function",
      fileManager: !mobile,
      // The fixture build's phone picks files as the shells do (`&filePicker=0`: one that cannot).
      ...(mobile && forced !== null && params.get("filePicker") !== "0" ? { filePicker: true } : {}),
      launchAtLogin: !mobile,
      selfUpdate: !mobile,
      screenProtection: false,
      notifications,
      maps: false,
      // The fixture build's phone can open its settings (`&appSettings=1`): `fixtureAppSettings` records it.
      appSettings: mobile && params.get("appSettings") === "1",
      // And its location switch (`&locationSettings=1`): `fixtureAppSettings` records it too.
      locationSettings: mobile && params.get("locationSettings") === "1",
      // And the system Paste button (`&pasteButton=1`): `fixturePasteButton` records it.
      pasteButton: mobile && params.get("pasteButton") === "1",
      // And it keeps a log, where it has a share sheet.
      // Its test build's Settings list the experimental features (`&experiments=1`).
      experiments: !mobile || params.get("experiments") === "1",
      supportLog: mobile && forced !== null && typeof nav?.share === "function",
    },
  };
}

/** dw-app's `device_info`, in the renderer's shape. The biometric facts are lane N1b's (off here). */
export function fromNative(info: NativeInfo, nav?: Partial<Pick<Navigator, "clipboard">>): DeviceInfo {
  // Paste is the shell's where it reports it (iOS), else the web view's.
  const pasteText = info.capabilities.pasteText ?? typeof nav?.clipboard?.readText === "function";
  const textScale = info.textScale ? { textScale: info.textScale } : {};
  const biometricKind = info.biometricKind ? { biometricKind: info.biometricKind } : {};
  const region = info.region ? { region: info.region } : {};
  return { os: info.os, mobile: info.mobile, ...textScale, ...biometricKind, ...region, capabilities: { biometrics: false, ...info.capabilities, pasteText } };
}

/** The calls dw-app's `device_*` commands make. */
export function nativeBridge(info: DeviceInfo): DeviceBridge {
  return {
    info,
    haptic: (kind) => cmd.deviceHaptic(kind).then(() => undefined),
    share: (content) => cmd.deviceShare(content),
    ...(info.capabilities.nativeScan
      ? {
          scannerStart: () => cmd.deviceScannerStart(),
          scannerStop: () => cmd.deviceScannerStop().then(() => undefined),
          scannerTorch: (on: boolean) => cmd.deviceScannerTorch(on),
        }
      : {}),
    statusBar: (style) => cmd.deviceSetStatusBar(style).then(() => undefined),
    openMaps: (query) => cmd.deviceOpenMaps(query).then(() => undefined),
    notifications: (ask) => cmd.deviceNotifications(ask),
    notify: (title, body) => cmd.deviceNotify(title, body).then(() => undefined),
    setShellTexts: (texts) => cmd.deviceSetTexts(texts).then(() => undefined),
    ...(info.capabilities.screenBright ? { screenBright: (on: boolean) => cmd.deviceSetScreenBright(on).then(() => undefined) } : {}),
    ...(info.mobile ? { metered: () => cmd.deviceMetered() } : {}),
    ...(info.capabilities.locate ? { locate: (fresh: boolean) => cmd.deviceLocate(fresh) } : {}),
    ...(info.capabilities.appSettings ? { openAppSettings: () => cmd.deviceOpenAppSettings().then(() => undefined) } : {}),
    ...(info.capabilities.locationSettings ? { openLocationSettings: () => cmd.deviceOpenLocationSettings().then(() => undefined) } : {}),
    ...(info.capabilities.pasteButton ? { pasteButton: (place: PastePlace | null) => cmd.devicePasteButton(place) } : {}),
    // A phone's plugin reads the clipboard: iOS where its system button could not be shown (before
    // iOS 16), and Android, whose web view refuses `navigator.clipboard`.
    ...(info.mobile && (info.capabilities.pasteButton || info.capabilities.pasteText)
      ? {
          pasteHint: () => cmd.devicePasteHint().then((h) => h.hasText),
          pasteText: () => cmd.devicePasteText().then((text) => text ?? ""),
        }
      : {}),
    ...(info.os === "android" || info.os === "ios"
      ? { uncover: () => cmd.deviceUncover().then(() => undefined), pageLoaded: () => cmd.devicePageLoaded().then(() => undefined) }
      : {}),
    ...(info.os === "android" || info.os === "ios" ? { copySecret: (text: string) => cmd.deviceCopySecret(text).then(() => undefined) } : {}),
    // Windows and macOS keep it out of clipboard history and other devices, and clear it at the lock;
    // if the shell cannot, the web view writes it as before.
    ...(info.os === "windows" || info.os === "macos"
      ? { copySecret: (text: string) => cmd.deviceCopySecret(text).then(() => undefined, () => nav!.clipboard!.writeText(text)) }
      : {}),
  };
}

const nav = typeof navigator === "undefined" ? undefined : navigator;
let pasteQueue: Promise<unknown> = Promise.resolve();
let pasteAsked = 0;
// Only the fixture build reads `?device=` (a release build is what its web view says it is).
const search = typeof location === "undefined" || import.meta.env.MODE !== "fixture" ? "" : location.search;
let bridge: DeviceBridge = fixtureMetered(fixtureLocate(fixtureCovers(fixturePasteButton(fixtureAppSettings(fixtureScanner(fixtureScreen(fixtureNotifications({ info: webDeviceInfo(nav?.userAgent ?? "", search, nav) }))))))));

/** The fixture build's phone on mobile data (`&metered=1`). */
function fixtureMetered(web: DeviceBridge): DeviceBridge {
  return web.info.mobile && search.includes("metered=1") ? { ...web, metered: async () => true } : web;
}

/** The fixture build's return cover (`&covers=1`): each `uncover` counts in `window.__dwUncovered`;
 * the e2e sends the presence events a shell would. */
function fixtureCovers(web: DeviceBridge): DeviceBridge {
  if (!web.info.mobile || !search.includes("covers=1") || typeof window === "undefined") return web;
  const w = window as { __dwUncovered?: number };
  w.__dwUncovered = 0;
  return { ...web, uncover: async () => void (w.__dwUncovered = (w.__dwUncovered ?? 0) + 1), pageLoaded: async () => undefined };
}

/** The fixture build's system Paste button (`&pasteButton=1`): each placement lands in
 * `window.__dwPastePlaces`; `window.__dwPasteHint = false` says the clipboard is empty. */
function fixturePasteButton(web: DeviceBridge): DeviceBridge {
  if (!web.info.capabilities.pasteButton || typeof window === "undefined") return web;
  const w = window as { __dwPastePlaces?: (PastePlace | null)[]; __dwPasteHint?: boolean };
  w.__dwPastePlaces = [];
  return {
    ...web,
    pasteButton: async (place) => (w.__dwPastePlaces!.push(place), true),
    pasteHint: async () => w.__dwPasteHint !== false,
  };
}

/** The fixture build's native scanner: live at once with a torch and no preview behind the page. Its
 * starts and stops are counted on `window.__dwScanner`, whose `denied` refuses the camera; codes are the
 * test's own `scanned` events. */
function fixtureScanner(web: DeviceBridge): DeviceBridge {
  if (!web.info.capabilities.nativeScan || typeof window === "undefined") return web;
  const seen = ((window as { __dwScanner?: { starts: number; stops: number; denied: boolean } }).__dwScanner = { starts: 0, stops: 0, denied: false });
  return {
    ...web,
    scannerStart: async () => ((seen.starts += 1), seen.denied ? { kind: "denied" } : { kind: "live", torch: true }),
    scannerStop: async () => void (seen.stops += 1),
    scannerTorch: async (on) => on,
  };
}

/** The fixture build's "Open Settings": counted on `window.__dwAppSettingsOpened`, and its location
 * switch on `window.__dwLocationSettingsOpened`. */
function fixtureAppSettings(web: DeviceBridge): DeviceBridge {
  if (typeof window === "undefined") return web;
  const w = window as { __dwAppSettingsOpened?: number; __dwLocationSettingsOpened?: number };
  const { appSettings, locationSettings } = web.info.capabilities;
  if (appSettings) w.__dwAppSettingsOpened = 0;
  if (locationSettings) w.__dwLocationSettingsOpened = 0;
  return {
    ...web,
    ...(appSettings ? { openAppSettings: async () => void (w.__dwAppSettingsOpened = (w.__dwAppSettingsOpened ?? 0) + 1) } : {}),
    ...(locationSettings ? { openLocationSettings: async () => void (w.__dwLocationSettingsOpened = (w.__dwLocationSettingsOpened ?? 0) + 1) } : {}),
  };
}

/** What the fixture build's OS asked on one `locate` (`window.__dwLocate`): its permission
 * prompt, the precise-location prompt, or nothing, and what it answered. */
export interface FixtureLocateCall {
  asked: "permission" | "precise" | null;
  kind: Located["kind"];
  /** Answered at once with the OS's last fix. */
  recent?: boolean;
  /** A request for a fix newer than the recent one. */
  fresh?: boolean;
}

/** The fixture build's phone location (`&locate=prompt|approximate|precise|denied|off|unavailable`): an OS that
 * answers each request as the shell's would (tauri-plugin-dw-device `locate`). Not asked yet, the
 * permission prompt (`&locateAnswer=approximate|precise|deny|close`, approximate by default; `close`
 * closes Android's dialog without a choice; `deny` is
 * final on iOS, and on Android "dismissed" the first time, final the second); allowed with Precise
 * off, the precise prompt (`&locateUpgrade=allow`: granted, for the session on iOS and for good on
 * Android; declined by default, the approximate fix); refused, "denied"; location off for the
 * whole phone, "off"; allowed but with no fix, "unavailable". `&locateRecent=1`: the OS has a recent
 * fix, answered at once (`recent`) where a request is not `fresh`. `&locateDelay=<ms>` holds each
 * answer that waits for a new fix; `window.__dwLocateHeld` counts the answers held now. Each request
 * lands in `window.__dwLocate`. */
function fixtureLocate(web: DeviceBridge): DeviceBridge {
  const params = new URLSearchParams(search);
  let state = params.get("locate");
  if (!web.info.mobile || typeof window === "undefined" || !["prompt", "approximate", "precise", "denied", "off", "unavailable"].includes(state ?? "")) return web;
  const calls: FixtureLocateCall[] = [];
  const w = window as { __dwLocate?: FixtureLocateCall[]; __dwLocateHeld?: number };
  w.__dwLocate = calls;
  w.__dwLocateHeld = 0;
  const delay = Number(params.get("locateDelay")) || 0;
  const hold = async () => {
    if (delay <= 0) return;
    w.__dwLocateHeld! += 1;
    await new Promise((done) => setTimeout(done, delay));
    w.__dwLocateHeld! -= 1;
  };
  const answer = params.get("locateAnswer") ?? "approximate";
  const upgrade = params.get("locateUpgrade") === "allow";
  const recent = params.get("locateRecent") === "1";
  let refusals = 0;
  // A fixture directory address in New York.
  const at = { lat: 40.7559, lon: -73.9886 };
  const os = web.info.os;
  return {
    ...web,
    info: { ...web.info, capabilities: { ...web.info.capabilities, locate: true } },
    locate: async (fresh) => {
      let asked: FixtureLocateCall["asked"] = null;
      let kind: Located["kind"] = "found";
      // The background request after a recent answer never prompts.
      if (fresh && (state === "prompt" || state === "approximate")) {
        kind = state === "prompt" ? "unavailable" : "found";
        calls.push({ asked, kind, fresh: true });
        await hold();
        return kind === "found" ? { kind, at } : { kind };
      }
      if (state === "off" || state === "unavailable") kind = state;
      else if (state === "denied") kind = "denied";
      else if (state === "prompt") {
        asked = "permission";
        if (answer === "close") {
          // Android: the dialog closed without a choice. No refusal: the next request asks again.
          kind = "dismissed";
        } else if (answer === "deny") {
          // Android asks again until the second refusal.
          refusals += 1;
          kind = os === "android" && refusals < 2 ? "dismissed" : "denied";
          if (kind === "denied") state = "denied";
        } else state = answer === "precise" ? "precise" : "approximate";
      } else if (state === "approximate") {
        asked = "precise";
        // Granted: for the session on iOS, for good on Android; either way no more asking here.
        if (upgrade) state = "precise";
      }
      if (kind === "found" && recent && !fresh && asked === null) {
        // A recent fix the OS already has: at once, a little off the new one.
        calls.push({ asked, kind, recent: true });
        return { kind, at: { lat: at.lat + 0.01, lon: at.lon }, recent: true };
      }
      calls.push({ asked, kind, ...(fresh ? { fresh: true } : {}) });
      await hold();
      return kind === "found" ? { kind, at } : { kind };
    },
  };
}

/** The fixture build's phone (`?device=`) takes the screen brightness calls and lists them in
 * `window.__dwScreenBright` for the e2e to read; `on` ends the signing window, as dw-app's
 * `device_set_screen_bright` does. */
function fixtureScreen(web: DeviceBridge): DeviceBridge {
  if (!web.info.mobile || !search.includes("device=") || typeof window === "undefined") return web;
  const calls: boolean[] = [];
  (window as { __dwScreenBright?: boolean[] }).__dwScreenBright = calls;
  return {
    ...web,
    screenBright: async (on) => {
      calls.push(on);
      if (on && window.__dwFixture) window.__dwFixture.world.signingUntil = null;
    },
  };
}

/** The fixture build's notifications (`&notifications=1`): the first ask is granted (`=granted`:
 * already; `=refuse`: refused), each one shown lands in `window.__dwNotified` and each time the OS
 * would ask counts in `window.__dwNotifyAsked`, for the e2e to read. */
function fixtureNotifications(web: DeviceBridge): DeviceBridge {
  if (!web.info.capabilities.notifications || typeof window === "undefined") return web;
  const shown: { title: string; body: string }[] = [];
  const w = window as { __dwNotified?: typeof shown; __dwNotifyAsked?: number };
  w.__dwNotified = shown;
  w.__dwNotifyAsked = 0;
  let permission: NotificationPermission = search.includes("notifications=granted") ? "granted" : "prompt";
  return {
    ...web,
    notifications: async (ask) => {
      if (ask && permission === "prompt") {
        w.__dwNotifyAsked = (w.__dwNotifyAsked ?? 0) + 1;
        permission = search.includes("notifications=refuse") ? "denied" : "granted";
      }
      return permission;
    },
    notify: async (title, body) => {
      if (permission !== "granted") throw new Error("notifications are not allowed");
      shown.push({ title, body });
    },
  };
}

/** The native shell hands over its facts and calls (once, at start). */
export function installDeviceBridge(next: DeviceBridge) {
  bridge = next;
  markDocument(next.info);
}

/** The page's title, which VoiceOver and TalkBack read for the app's web view: the phone app is
 * DashPay; a desktop keeps index.html's. */
export function documentTitle(info: DeviceInfo): string | null {
  return info.mobile ? "DashPay" : null;
}

/** The largest OS text size the phone layout follows. iOS's accessibility sizes reach about 3× the
 * default; past 1.5× the fixed-height bars, sheets and keypads no longer fit a phone, so larger
 * settings get 1.5× (as native apps cap their chrome). */
export const MAX_TEXT_SCALE = 1.5;

/** The text scale the phone layout uses: the OS setting, capped at {@link MAX_TEXT_SCALE}. */
export function layoutTextScale(info: Pick<DeviceInfo, "textScale">): number {
  const scale = info.textScale ?? 1;
  return scale > 0 ? Math.min(scale, MAX_TEXT_SCALE) : 1;
}

/** The viewport a phone app lays out in: one fixed scale, as a native app has. A double tap or a
 * pinch zooms nothing; text size follows the OS setting instead ({@link layoutTextScale}). A window
 * keeps index.html's viewport. */
export function phoneViewport(content: string): string {
  const kept = content
    .split(",")
    .map((part) => part.trim())
    .filter((part) => part && !/^(maximum-scale|minimum-scale|user-scalable)\s*=/.test(part));
  return [...kept, "minimum-scale=1", "maximum-scale=1", "user-scalable=no"].join(", ");
}

/** The device's facts the stylesheets read: its OS, and the text size the phone layout scales by. */
function markDocument(info: DeviceInfo) {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  root.dataset.os = info.os;
  if (info.capabilities.share) root.dataset.share = "";
  else delete root.dataset.share;
  const viewport = info.mobile ? document.querySelector<HTMLMetaElement>('meta[name="viewport"]') : null;
  if (viewport) viewport.content = phoneViewport(viewport.content);
  const title = documentTitle(info);
  if (title) document.title = title;
  const scale = layoutTextScale(info);
  if (scale !== 1) root.style.setProperty("--compact-text-scale", String(scale));
  else root.style.removeProperty("--compact-text-scale");
}

/** Inside the app: asks dw-app what this device is and routes `device.*` to it. Outside (the
 * fixture build, a browser) the web view's facts stay. A shell that cannot answer leaves them too. */
export async function installNativeDevice(inApp: boolean): Promise<void> {
  if (!inApp) return;
  try {
    installDeviceBridge(nativeBridge(fromNative(await cmd.deviceInfo(), nav)));
  } catch (e) {
    console.warn("device_info failed; using the web view's facts", e);
    // Nobody can say what a phone's connection costs then.
    if (bridge.info.mobile) installDeviceBridge({ ...bridge, metered: async () => true });
  }
  window.addEventListener("dw-text-scale", (event) => setTextScale((event as CustomEvent<unknown>).detail));
}

/** Android's shell keeps its activity when the OS text size changes and sends the new size here. */
export function setTextScale(scale: unknown) {
  if (typeof scale !== "number" || !(scale > 0)) return;
  installDeviceBridge({ ...bridge, info: { ...bridge.info, textScale: scale } });
}

export const device = {
  get info(): DeviceInfo {
    return bridge.info;
  },
  /** The shell covers the app when it stops and waits for [uncover] after the return. */
  get coversReturns(): boolean {
    return bridge.uncover !== undefined;
  },
  /** The return is drawn: the shell's cover goes. */
  uncover() {
    void bridge.uncover?.().catch(() => undefined);
  },
  /** This page listens for the shell's events now: a `front` it missed comes again. */
  pageLoaded() {
    void bridge.pageLoaded?.().catch(() => undefined);
  },
  /** A short tap feel on the press that commits something; nothing where the device has none. */
  haptic(kind: HapticKind = "selection") {
    if (!bridge.info.capabilities.haptics) return;
    if (bridge.haptic) return void bridge.haptic(kind).catch(() => undefined);
    const ms = kind === "selection" ? 8 : kind === "light" ? 12 : kind === "success" ? [10, 40, 10] : [20, 60, 20];
    try {
      nav?.vibrate?.(ms);
    } catch {
      // A web view may refuse vibration: the feel is optional.
    }
  },
  /** The screen bright and awake for a till's scanner, or back as the user had it; `false` when the
   * shell cannot (the caller keeps the screen awake through the web view instead). */
  async screenBright(on: boolean): Promise<boolean> {
    if (!bridge.screenBright) return false;
    return bridge.screenBright(on).then(
      () => true,
      () => false,
    );
  },
  /** Whether the connection may charge for data: `null` without a connection; `false` on a computer,
   * where nothing charges. A phone that can't say may charge. */
  async metered(): Promise<boolean | null> {
    if (!bridge.metered) return false;
    if (nav?.onLine === false) return null;
    return bridge.metered().catch(() => true);
  },
  /** Feedback after a copy to the clipboard: a light tap (Android 13+ also shows its own notice). */
  copied() {
    device.haptic("light");
  },
  /** The OS share sheet; `false` when there is none, so the caller falls back to Copy. */
  async share(content: ShareContent): Promise<boolean> {
    if (!bridge.info.capabilities.share) return false;
    try {
      if (bridge.share) {
        const outcome = await overOwnSurface(() => bridge.share!(content));
        return outcome === "saved" || outcome === "shared";
      }
      await overOwnSurface(() => nav!.share!(content));
      return true;
    } catch {
      return false;
    }
  },
  /** Where the device is: the shell's location service, else the web view's geolocation where it
   * is permitted. Never throws; `denied` and `unavailable` lead to the manual place entry. */
  async locate(fresh = false): Promise<Located> {
    if (bridge.locate) return bridge.locate(fresh).catch((): Located => ({ kind: "unavailable" }));
    const geo = nav?.geolocation;
    if (!geo) return { kind: "unavailable" };
    // The timeout below does not count the wait for a permission answer, which a web view may
    // never give: the app's own limit keeps the sheet from waiting forever.
    return new Promise<Located>((done) => {
      const giveUp = setTimeout(() => done({ kind: "unavailable" }), 20_000);
      const finish = (l: Located) => {
        clearTimeout(giveUp);
        done(l);
      };
      try {
        geo.getCurrentPosition(
          (p) => finish({ kind: "found", at: { lat: p.coords.latitude, lon: p.coords.longitude } }),
          (e) => finish({ kind: e.code === 1 ? "denied" : "unavailable" }),
          { enableHighAccuracy: false, timeout: 10_000, maximumAge: 10 * 60_000 },
        );
      } catch {
        finish({ kind: "unavailable" });
      }
    });
  },
  /** Directions to `target` in the OS's maps app; where the shell has none, `fallback` (the app's
   * own command, which opens a maps website or the desktop's maps app). */
  async openMaps(target: MapTarget, fallback: () => Promise<unknown>): Promise<void> {
    if (bridge.info.capabilities.maps && bridge.openMaps) {
      const opened = await bridge.openMaps(`${target.lat},${target.lon}`).then(
        () => true,
        () => false,
      );
      if (opened) return;
    }
    await fallback();
  },
  /** Opens the app's page in the OS settings; `false` where the shell can't. */
  async openAppSettings(): Promise<boolean> {
    if (!bridge.info.capabilities.appSettings || !bridge.openAppSettings) return false;
    try {
      await bridge.openAppSettings();
      return true;
    } catch {
      return false;
    }
  },
  /** Opens the system's location switch; `false` where the shell can't. */
  async openLocationSettings(): Promise<boolean> {
    if (!bridge.info.capabilities.locationSettings || !bridge.openLocationSettings) return false;
    try {
      await bridge.openLocationSettings();
      return true;
    } catch {
      return false;
    }
  },
  /** Puts the system's one-tap Paste button over the box at `place`, or removes it (`null`);
   * `false` where it can't show (the renderer's own button then reads the clipboard). */
  async placePaste(place: PastePlace | null): Promise<boolean> {
    if (!bridge.info.capabilities.pasteButton || !bridge.pasteButton) return false;
    const show = bridge.pasteButton;
    // In the order asked: a removal never overtakes a placement, nor an old place a new one. A place a newer
    // call replaced before its turn is skipped (a slide asks once a frame).
    const asked = ++pasteAsked;
    const run = pasteQueue.then(() => (place !== null && asked !== pasteAsked ? true : show(place))).catch(() => false);
    pasteQueue = run;
    return run;
  },
  /** Whether the clipboard holds text, without reading it; `null` where the shell can't tell. */
  async pasteHint(): Promise<boolean | null> {
    if (!bridge.pasteHint) return null;
    return bridge.pasteHint().catch(() => null);
  },
  /** Copies a secret (a key, the recovery words): through the shell where it marks it sensitive and
   * clears it later (a phone, Windows, macOS), else through the web view's clipboard. */
  async copySecret(text: string): Promise<void> {
    if (bridge.copySecret) return bridge.copySecret(text);
    await nav!.clipboard!.writeText(text);
  },
  /** The clipboard's text, trimmed: `""` when it holds none, `null` when it may not be read. */
  async readClipboard(): Promise<string | null> {
    if (!bridge.info.capabilities.pasteText && !bridge.info.capabilities.pasteButton) return null;
    try {
      // iOS may ask "Allow Paste": a surface of ours, as the share sheet is.
      const text = bridge.pasteText ? await overOwnSurface(bridge.pasteText) : await nav!.clipboard!.readText();
      return text.trim();
    } catch {
      return null;
    }
  },
  /** The status bar's icon colour for the page under it; remembered in `<html data-status-bar>`. */
  statusBar(style: StatusBarStyle) {
    if (!bridge.info.mobile) return;
    if (typeof document !== "undefined") {
      if (document.documentElement.dataset.statusBar === style) return;
      document.documentElement.dataset.statusBar = style;
    }
    void bridge.statusBar?.(style).catch(() => undefined);
  },
  /** Starts the native live QR scanner preview behind the transparent web view; only where
   * `capabilities.nativeScan`. */
  async scannerStart(): Promise<ScannerStart> {
    if (!bridge.info.capabilities.nativeScan || !bridge.scannerStart) return { kind: "unavailable" };
    // The first call may show the OS camera permission dialog: a surface of ours.
    return overOwnSurface(() => bridge.scannerStart!()).catch((): ScannerStart => ({ kind: "unavailable" }));
  },
  /** Stops the native live QR scanner and removes its preview view. */
  async scannerStop(): Promise<void> {
    if (!bridge.scannerStop) return;
    await bridge.scannerStop().catch(() => undefined);
  },
  /** Toggles the active native scanner's torch; answers the resulting state. */
  async scannerTorch(on: boolean): Promise<boolean> {
    if (!bridge.scannerTorch) return false;
    return bridge.scannerTorch(on).catch(() => false);
  },
  /** Whether the OS shows notifications; with `ask`, asks the user once. "denied" where there are none. */
  async notifications(ask = false): Promise<NotificationPermission> {
    if (!bridge.info.capabilities.notifications || !bridge.notifications) return "denied";
    return overOwnSurface(() => bridge.notifications!(ask)).catch(() => "denied" as const);
  },
  /** Hands the shell its words (notifications, launcher shortcuts); `false` where it takes none. */
  async setShellTexts(texts: ShellTexts): Promise<boolean> {
    if (!bridge.setShellTexts) return false;
    return bridge.setShellTexts(texts).then(
      () => true,
      () => false,
    );
  },
  /** Shows an OS notification; nothing where there are none or they are not allowed. */
  async notify(title: string, body: string): Promise<boolean> {
    if (!bridge.info.capabilities.notifications || !bridge.notify) return false;
    return bridge.notify(title, body).then(
      () => true,
      () => false,
    );
  },
};

markDocument(bridge.info);
fixtureSafeAreas(search);

/** The fixture build's simulated safe areas, set the way the native shells set them:
 * `&safeTop=62&safeBottom=34` is a Face ID iPhone, `&safeBottom=16` Android's gesture bar,
 * `&safeBottom=48` its three buttons (also `safeLeft`, `safeRight`; px). */
export function fixtureSafeAreas(query: string, root: HTMLElement | undefined = typeof document === "undefined" ? undefined : document.documentElement) {
  if (!root || !query) return;
  const params = new URLSearchParams(query);
  for (const side of ["top", "bottom", "left", "right"] as const) {
    const px = Number(params.get(`safe${side[0].toUpperCase()}${side.slice(1)}`));
    if (px > 0) root.style.setProperty(`--native-safe-${side}`, `${px}px`);
  }
}

/** Whether a file can be picked to open: a phone only once its shell says its picker hands back a
 * readable file. */
export const canPickFiles = (info: DeviceInfo = device.info): boolean => info.capabilities.filePicker ?? info.capabilities.fileManager;
