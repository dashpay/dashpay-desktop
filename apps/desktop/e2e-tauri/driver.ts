// What the tauri-driver runs share (smoke.ts, regtest-send.ts, onboarding.ts): settings from the environment,
// polling, a W3C WebDriver client over fetch, tauri-driver itself and dwcli. Node 24 runs these
// files as they are (type stripping); no other dependency.

import { spawn, spawnSync, type ChildProcess } from "node:child_process";
import { closeSync, copyFileSync, existsSync, openSync, readdirSync, readFileSync, readlinkSync, realpathSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { assertCaptureAllowed } from "./flow-secrets.ts";

export const env = (name: string, fallback?: string): string => {
  const v = process.env[name] ?? fallback;
  if (!v) throw new Error(`set ${name}`);
  return v;
};

export const APP = resolve(env("DW_APP"));
export const DWCLI = resolve(env("DWCLI"));
export const DRIVER = env("TAURI_DRIVER", "tauri-driver");
export const TIMEOUT_MS = Number(env("DW_E2E_TIMEOUT_MS", "120000"));
/** Regtest needs a DAPI address; with --no-platform nothing connects to it. */
export const CHAIN = ["--network", "regtest", "--no-platform", "--dapi", "https://127.0.0.1:1"];

/** Calls `probe` every 250 ms until it returns a value, for at most `ms`. */
export async function poll<T>(ms: number, what: string, probe: () => Promise<T | undefined>): Promise<T> {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    const v = await probe();
    if (v !== undefined) return v;
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`timed out after ${ms} ms waiting for ${what}`);
}

export const tid = (id: string) => `[data-testid="${id}"]`;

/** Which of `buttons` reads `text` and is still free, or -1. A recovery phrase can have the same word twice; the button
 * already used stays, switched off. Runs in the page (serialised), so it uses nothing from outside itself. */
export function freeButton(buttons: any[], text: string): number {
  return buttons.findIndex((b) => !b.disabled && b.textContent.trim() === text);
}

/** Copies the app's own log to `out`, once the app has ended and before the flow looks for secrets there. */
export function keepAppLog(root: string, out: string): void {
  const log = join(root, "logs", "app.log");
  if (existsSync(log)) copyFileSync(log, join(out, "app.log"));
}

/** `APP`'s processes on this run's session bus, or on any when this run has none of its own. */
function appProcesses(): string[] {
  const app = realpathSync(APP);
  const bus = process.env.DBUS_SESSION_BUS_ADDRESS;
  return readdirSync("/proc").filter((pid) => {
    if (!/^\d+$/.test(pid)) return false;
    try {
      // A binary rebuilt since the app started reads as deleted.
      if (readlinkSync(`/proc/${pid}/exe`).replace(/ \(deleted\)$/, "") !== app) return false;
      return !bus || readFileSync(`/proc/${pid}/environ`, "utf8").split("\0").includes(`DBUS_SESSION_BUS_ADDRESS=${bus}`);
    } catch {
      return false; // another user's, or gone
    }
  });
}

/** Whether `pid` may still hold its files and its place on the bus. Of a killed process the first thread is a zombie as
 * soon as it is done, up to a second or more before the last one closes them. */
function running(pid: string): boolean {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    const zombie = stat.slice(stat.lastIndexOf(")") + 2).startsWith("Z");
    return !zombie || readdirSync(`/proc/${pid}/task`).length > 1;
  } catch {
    return false;
  }
}

// ------------------------------------------------------------------ W3C WebDriver client

// The W3C web element identifier.
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";

export class WebDriver {
  base: string;
  out: string;
  session = "";

  constructor(base: string, out: string) {
    this.base = base;
    this.out = out;
  }

  async call<T>(method: string, path: string, body?: unknown): Promise<T> {
    const res = await fetch(`${this.base}${path}`, {
      method,
      headers: { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const json = (await res.json()) as { value: T & { error?: string; message?: string } };
    if (!res.ok || (json.value && typeof json.value === "object" && "error" in json.value && json.value.error))
      throw new Error(`${method} ${path}: ${json.value?.error}: ${json.value?.message}`);
    return json.value;
  }

  async start(capabilities: unknown) {
    const v = await this.call<{ sessionId: string }>("POST", "/session", { capabilities });
    this.session = v.sessionId;
  }

  s = (path: string) => `/session/${this.session}${path}`;

  async find(css: string): Promise<string | null> {
    return (await this.findAll(css))[0] ?? null;
  }

  /** The first match of `css` once WebKitWebDriver calls it displayed. That check calls an element
   * with `overflow: hidden` and only text in it hidden (the row ellipsis style), however it looks:
   * wait for its container and read the text with a script (BL-164). */
  waitFor(css: string, what = css, ms = TIMEOUT_MS): Promise<string> {
    return poll(ms, what, async () => {
      const el = await this.find(css);
      return el && (await this.call<boolean>("GET", this.s(`/element/${el}/displayed`))) ? el : undefined;
    });
  }

  /** Asks again when the page redrew a match while WebKitWebDriver took it, which it calls stale. */
  async findAll(css: string): Promise<string[]> {
    const found = await poll(TIMEOUT_MS, `${css} to hold still`, () =>
      this.call<Record<string, string>[]>("POST", this.s("/elements"), { using: "css selector", value: css }).catch((e: unknown) => {
        if (String(e).includes("stale element reference")) return undefined;
        throw e;
      }),
    );
    return found.map((f) => f[ELEMENT]!);
  }

  async waitGone(css: string, what = css) {
    await poll(TIMEOUT_MS, `${what} to go`, async () => ((await this.find(css)) ? undefined : true));
  }

  text = (el: string) => this.call<string>("GET", this.s(`/element/${el}/text`));
  click = (el: string) => this.call<null>("POST", this.s(`/element/${el}/click`), {});

  /** Presses the first match of `css` that reads `text` and is free. Without one it stops at once, and names `what` only:
   * the text may be a word of a recovery phrase. */
  async pressFree(css: string, text: string, what: string): Promise<void> {
    const at = await this.script<number>(`return (${freeButton.toString()})([...document.querySelectorAll(arguments[0])], arguments[1])`, [css, text]);
    const el = at < 0 ? undefined : (await this.findAll(css))[at];
    if (!el) throw new Error(`no free button for ${what}`);
    await this.click(el);
  }

  type = (el: string, text: string) => this.call<null>("POST", this.s(`/element/${el}/value`), { text });
  clear = (el: string) => this.call<null>("POST", this.s(`/element/${el}/clear`), {});
  /** Clicks the first match of `css` once it shows and has armed: a confirming action
   * (`DashButton`'s `arm`, QT-059) ignores a click for its first moments (`data-arming`). */
  press = async (css: string) => {
    const el = await this.waitFor(css);
    await poll(TIMEOUT_MS, `${css} to arm`, async () => ((await this.call<string | null>("GET", this.s(`/element/${el}/attribute/data-arming`))) === null ? true : undefined));
    await this.click(el);
  };
  /** Types into the first match of `css` once it takes text: a lock field is off while the app checks a passphrase. */
  fill = async (css: string, text: string) => {
    const el = await poll(TIMEOUT_MS, `${css} to take text`, async () => {
      const shown = await this.waitFor(css);
      return (await this.call<boolean>("GET", this.s(`/element/${shown}/enabled`))) ? shown : undefined;
    });
    await this.type(el, text);
  };
  script = <T>(script: string, args: unknown[] = []) => this.call<T>("POST", this.s("/execute/sync"), { script, args });
  /** `script` gets a callback as its last argument and answers through it. */
  scriptAsync = <T>(script: string, args: unknown[] = []) => this.call<T>("POST", this.s("/execute/async"), { script, args });

  async screenshot(name: string) {
    assertCaptureAllowed();
    const png = await this.call<string>("GET", this.s("/screenshot"));
    writeFileSync(join(this.out, `${name}.png`), Buffer.from(png, "base64"));
  }

  /** Ends the session and waits for the app's process to end. WebKitWebDriver kills the app and answers without waiting,
   * and a launch that meets the dying one hands its arguments to it and exits too ("could not start"). */
  async end(): Promise<void> {
    const apps = appProcesses();
    await this.call<null>("DELETE", this.s(""));
    await poll(TIMEOUT_MS, "the app's process to end", async () => (apps.some(running) ? undefined : true));
  }
}

// ------------------------------------------------------------------ secrets into the app

/** Why `e` may not take a secret, or null: it must be an <input type="password"> with no reveal
 * toggle in its form or dialog (a control naming it in aria-controls, marked data-reveal, or whose
 * label, title or text says show, reveal, hide or unmask). Runs in the page (serialised), so it uses nothing from outside itself. */
export function maskedFieldProblem(e: any): string | null {
  if (!e) return "no such field";
  if (String(e.tagName).toUpperCase() !== "INPUT" || e.type !== "password") return `not a masked field (${String(e.tagName).toLowerCase()}${e.type ? ` type=${e.type}` : ""})`;
  const scopes = [e.form, e.closest && e.closest("[role=dialog], [role=alertdialog]"), e.parentElement].filter(Boolean);
  const controls: any[] = scopes.flatMap((s: any) => Array.from(s.querySelectorAll("button, [role=button], [role=switch], input[type=checkbox]")));
  const said = (c: any) => [c.getAttribute("aria-label"), c.getAttribute("title"), c.textContent, ...Array.from(c.labels || []).map((l: any) => l.textContent)].join(" ");
  const reveals = (c: any) => c.hasAttribute("data-reveal") || (e.id && c.getAttribute("aria-controls") === e.id) || /\b(show|reveal|hide|unmask)\b/i.test(said(c));
  return controls.some(reveals) ? "a reveal toggle beside it" : null;
}

/** The one way a flow types a secret (H-04 O4a): only into a masked field, checked first, so no
 * screenshot can show it whatever OCR makes of it. `prefix` (keys such as select-all and delete)
 * goes before it. Throws, typing nothing, when the field is not masked. */
export async function fillSecret(wd: WebDriver, css: string, value: string, prefix = ""): Promise<void> {
  const el = await wd.waitFor(css);
  const problem = await wd.script<string | null>(`return (${maskedFieldProblem.toString()})(document.querySelector(arguments[0]))`, [css]);
  if (problem) throw new Error(`refusing to type a secret into ${css}: ${problem}`);
  await wd.type(el, `${prefix}${value}`);
}

// ------------------------------------------------------------------ tauri-driver and dwcli

/** Starts tauri-driver on `port` (and `nativePort`, by default `port + 1`, for WebKitWebDriver),
 * logging to `out`, in its own process group so `stopDriver` ends the driver, WebKitWebDriver and
 * the app, and waits until it listens; `spawned` gets the child at once, so a signal while it
 * starts can still stop it. */
export function spawnDriver(port: number, out: string, nativePort = port + 1): ChildProcess {
  // A file, not a pipe: the app logs through the driver, and `spawnSync` (dwcli) blocks the event
  // loop that would drain a pipe, so a full one would stop the app.
  const log = openSync(join(out, "tauri-driver.log"), "w");
  const driver = spawn(DRIVER, ["--port", String(port), "--native-port", String(nativePort)], { stdio: ["ignore", log, log], detached: true });
  closeSync(log);
  return driver;
}

/** Waits until tauri-driver on `port` answers `GET /status`. */
export async function driverReady(port: number): Promise<string> {
  const base = `http://127.0.0.1:${port}`;
  const until = Date.now() + 30_000;
  await poll(30_000, "tauri-driver to answer", () =>
    fetch(`${base}/status`, { signal: AbortSignal.timeout(Math.max(1, until - Date.now())) }).then(
      (r) => (r.ok ? true : undefined),
      () => undefined,
    ),
  );
  return base;
}

export async function startDriver(
  port: number,
  out: string,
  spawned?: (driver: ChildProcess) => void,
  nativePort = port + 1,
): Promise<{ driver: ChildProcess; base: string }> {
  const driver = spawnDriver(port, out, nativePort);
  spawned?.(driver);
  return { driver, base: await driverReady(port) };
}

/** Ends the driver's process group: tauri-driver, WebKitWebDriver and the app. Gone already is fine. */
export function stopDriver(driver: ChildProcess | undefined) {
  try {
    if (driver?.pid) process.kill(-driver.pid, "SIGTERM");
  } catch {
    // ESRCH
  }
}

/** Settles once every process of the driver's group has exited, so the log they write is
 * complete (or after `ms`): a leak scan of OUT must not race the app's last lines. */
export async function driverGone(driver: ChildProcess | undefined, ms = 30_000) {
  const pid = driver?.pid;
  if (!pid) return;
  await poll(ms, "the driver's processes to exit", async () => {
    try {
      process.kill(-pid, 0);
      return undefined;
    } catch {
      return true;
    }
  }).catch(() => undefined);
}

export function dwcli(dataRoot: string, passFile: string, ...args: string[]): string {
  const r = spawnSync(DWCLI, ["--datadir", dataRoot, ...CHAIN, "--passphrase-file", passFile, ...args], { encoding: "utf8" });
  if (r.status !== 0) throw new Error(`dwcli ${args.join(" ")} failed (${r.status}): ${r.stderr}`);
  return r.stdout;
}

/** The leak scan: it skips symlinks (BL-162). */
export { leaks } from "./scratch.ts";
