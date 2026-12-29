// Native live QR scanner state machine (iOS AVFoundation, Android CameraX + ZXing-C++):
// mirrors CameraScanModel's states so ScanScreen renders the exact same chrome over the
// native camera preview mounted behind the transparent web view.

import type { ScannerStart } from "../api/generated/types";
import { Model } from "../onboarding/model";
import type { CameraState } from "./cameraScan";

/** How long a refused code must be out of view before it is tried again. */
export const REJECT_COOLDOWN_MS = 1200;

export interface NativeScanEnv {
  start: () => Promise<ScannerStart>;
  stop: () => Promise<void>;
  torch: (on: boolean) => Promise<boolean>;
  now?: () => number;
  /** Calls back once the page's next frame is on screen (or soon after, where none is drawn). */
  afterPaint?: (then: () => void) => void;
}

function nextPaint(then: () => void) {
  let called = false;
  const once = () => {
    if (called) return;
    called = true;
    then();
  };
  requestAnimationFrame(() => requestAnimationFrame(once));
  // A hidden page draws no frames, and the camera must still stop.
  setTimeout(once, 500);
}

/** Counts every scanner's starts: the native camera is one, so a stop held for a closing scanner is
 * dropped once another has started it. */
let starts = 0;

/** The last stop, which a start waits out: the shell runs each call on a thread of its own, and a stop
 * that landed after the start would take the new camera down. */
let stopping: Promise<void> = Promise.resolve();

export class NativeScanModel extends Model {
  state: CameraState = { kind: "starting" };
  hasTorch = false;
  torchOn = false;
  #seq = 0;
  #away = false;
  /** The app went away while the camera was starting: for the OS's own permission prompt, or for real. */
  #interrupted = false;
  /** The shell lost the camera before its answer to the start arrived. */
  #lostEarly = false;
  /** Codes the caller refused, and until when each is ignored. */
  readonly #refused = new Map<string, number>();
  readonly #now: () => number;

  constructor(private readonly env: NativeScanEnv) {
    super();
    this.#now = env.now ?? Date.now;
  }

  async start(): Promise<void> {
    const seq = ++this.#seq;
    starts += 1;
    this.#interrupted = false;
    this.hasTorch = false;
    this.torchOn = false;
    const started = starts;
    this.#go({ kind: "starting" });
    await stopping;
    if (seq !== this.#seq) return;
    this.#lostEarly = false;
    const result = await this.env.start().catch((): ScannerStart => ({ kind: "unavailable" }));
    if (seq !== this.#seq) {
      if (result.kind === "live" && starts === started) this.#stop();
      return;
    }
    if (result.kind === "live" && !this.#lostEarly) {
      this.hasTorch = result.torch;
      this.#go({ kind: "live", cameras: [], deviceId: null });
      if (this.#away) this.pause();
      return;
    }
    if (result.kind === "live") {
      this.#stop();
      this.#go({ kind: "unavailable" });
    } else this.#go({ kind: result.kind });
    if (!this.#away) await this.resume();
  }

  async toggleTorch(): Promise<void> {
    if (this.state.kind !== "live" || !this.hasTorch) return;
    const seq = this.#seq;
    const actual = await this.env.torch(!this.torchOn).catch(() => false);
    if (seq !== this.#seq || this.state.kind !== "live") return;
    this.torchOn = actual;
    this.changed();
  }

  /** Whether codes from the live camera should be tried now: not while every one of them was refused
   * and has stayed in view since, or its error would blink and buzz for as long as the phone points at it. */
  shouldTakeCameraCode(texts: readonly string[]): boolean {
    if (this.state.kind !== "live") return false;
    const now = this.#now();
    const held = texts.every((text) => now < (this.#refused.get(text) ?? 0));
    if (held) this.noteRejected(texts);
    return !held;
  }

  /** Records camera codes the caller refused, or that are still in view after it did. */
  noteRejected(texts: readonly string[]) {
    for (const text of texts) this.#refused.set(text, this.#now() + REJECT_COOLDOWN_MS);
  }

  /** The app went away. A start still runs to its answer: on Android the permission prompt is itself
   * an activity over the app, and starting again on return would ask a second time after a refusal. */
  pause() {
    this.#away = true;
    if (this.state.kind === "starting") this.#interrupted = true;
    if (this.state.kind !== "live") return;
    this.#seq += 1;
    this.hasTorch = false;
    this.torchOn = false;
    this.#stop();
    this.#go({ kind: "paused" });
  }

  /** The app is back: start again what leaving stopped (iOS drops a start it interrupts). */
  async resume(): Promise<void> {
    this.#away = false;
    if (this.state.kind === "paused" || (this.state.kind === "unavailable" && this.#interrupted)) await this.start();
  }

  /** The camera's preview goes after the page has painted over it, or the bare window would flash. */
  close() {
    this.#seq += 1;
    this.hasTorch = false;
    this.torchOn = false;
    const started = starts;
    (this.env.afterPaint ?? nextPaint)(() => {
      if (starts === started) this.#stop();
    });
    if (this.state.kind !== "closed") this.#go({ kind: "closed" });
  }

  /** The shell lost the camera and has taken the preview down. */
  lost() {
    if (this.state.kind === "starting") this.#lostEarly = true;
    if (this.state.kind !== "live") return;
    this.#seq += 1;
    this.hasTorch = false;
    this.torchOn = false;
    this.#go({ kind: "unavailable" });
  }

  #stop() {
    const landed = this.env.stop().catch(() => undefined);
    stopping = Promise.all([stopping, landed]).then(() => undefined);
  }

  #go(state: CameraState) {
    this.state = state;
    this.changed();
  }
}
