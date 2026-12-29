// Scan with Camera: a live preview of the computer's camera whose frames go to the same decoder as a
// dropped or pasted image (`scan_qr_image`, dw-desktop's rqrr + rxing fallback). The camera runs only while the sheet
// is open: closing it, an error and the first frame with a QR code all stop every track. The codes go
// back to the screen that opened the sheet, which checks them as it checks an image's: nothing is sent.

import { bytesToBase64 } from "../app/files";
import { Model } from "../onboarding/model";

/** The decoder gets a frame scaled to at most this many pixels on its longer side. */
export const FRAME_MAX_SIDE = 1600;
/** The pause between one frame's decode and the next frame. */
export const FRAME_INTERVAL_MS = 150;

export type CameraOption = { deviceId: string; label: string };

export type CameraState =
  | { kind: "starting" }
  | { kind: "live"; cameras: CameraOption[]; deviceId: string | null }
  /** No `getUserMedia` in this web view (a WebKitGTK built without media streams). */
  | { kind: "unsupported" }
  | { kind: "denied" }
  | { kind: "noCamera" }
  /** The camera exists but would not start (another app holds it) or stopped while in use. */
  | { kind: "unavailable" }
  /** The window was hidden or minimized: the camera stopped until the user starts it again. */
  | { kind: "paused" }
  | { kind: "closed" };

export type CameraMedia = Pick<MediaDevices, "getUserMedia" | "enumerateDevices"> & Partial<Pick<MediaDevices, "addEventListener" | "removeEventListener">>;

/** Whether this web view can open a camera at all: where it cannot, no camera button shows. */
export const cameraSupported = (media: Partial<CameraMedia> | undefined = typeof navigator === "undefined" ? undefined : navigator.mediaDevices) =>
  typeof media?.getUserMedia === "function";

export interface CameraEnv {
  /** `navigator.mediaDevices`; missing where the web view has no camera support. */
  media: CameraMedia | undefined;
  /** A frame (a PNG or JPEG, base64) to its QR codes' texts; throws when there are none. */
  decode: (image: string) => Promise<string[]>;
  /** Start on the camera facing away from the user (a phone's). */
  rear?: boolean;
  wait?: (ms: number) => Promise<void>;
}

/** What a `getUserMedia` refusal means to the user. */
export function cameraFailure(e: unknown): "denied" | "noCamera" | "unavailable" | "unsupported" {
  const name = typeof e === "object" && e !== null && "name" in e ? String(e.name) : "";
  switch (name) {
    case "NotAllowedError":
    case "PermissionDeniedError":
    case "SecurityError":
      return "denied";
    case "NotFoundError":
    case "DevicesNotFoundError":
    case "OverconstrainedError":
    case "ConstraintNotSatisfiedError":
      return "noCamera";
    case "TypeError":
    case "NotSupportedError":
      return "unsupported";
    default:
      return "unavailable";
  }
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** One open camera sheet. `grab` (the view's) returns the frame on screen now, or `null` before the
 * video has one. `onCodes` gets the first frame's texts that has a QR code, once. */
export class CameraScanModel extends Model {
  state: CameraState = { kind: "starting" };
  /** The camera stream, held from `getUserMedia` until it stops; `null` while none runs. */
  stream: MediaStream | null = null;
  #seq = 0;
  #grab: (() => Promise<string | null>) | null = null;
  readonly #wait: (ms: number) => Promise<void>;
  /** The camera stopped on its own once: the start that followed it says why if it fails. */
  #rechecked = false;
  /** The camera last running: a restart the user did not ask for (resume, recheck) keeps it. */
  #device: string | null = null;
  #watching = false;
  readonly #devicesChanged = () => void this.#refreshCameras();

  constructor(
    private readonly env: CameraEnv,
    private readonly onCodes: (texts: string[]) => void,
  ) {
    super();
    this.#wait = env.wait ?? sleep;
  }

  /** Starts the default camera, or `deviceId`. */
  start(deviceId: string | null = null): Promise<void> {
    this.#rechecked = false;
    return this.#start(deviceId);
  }

  /** `fallback`: a `deviceId` no longer there falls back to the default camera. */
  async #start(deviceId: string | null, fallback = false): Promise<void> {
    const seq = this.#release();
    const media = this.env.media;
    if (!media?.getUserMedia) return this.#go({ kind: "unsupported" });
    this.#go({ kind: "starting" });
    let stream: MediaStream;
    try {
      const video: MediaTrackConstraints = { width: { ideal: 1920 }, height: { ideal: 1080 } };
      if (deviceId) video.deviceId = { exact: deviceId };
      // A phone points its back camera at a code, not its selfie camera.
      else if (this.env.rear) video.facingMode = { ideal: "environment" };
      stream = await media.getUserMedia({ video, audio: false });
    } catch (e) {
      if (seq !== this.#seq) return;
      const failure = cameraFailure(e);
      if (fallback && deviceId && failure === "noCamera") return this.#start(null);
      this.#go({ kind: failure });
      return;
    }
    if (seq !== this.#seq) return stopTracks(stream);
    const track = stream.getVideoTracks()[0];
    if (!track) {
      stopTracks(stream);
      return this.#go({ kind: "noCamera" });
    }
    // Held from here on, so a close, pause or restart during the camera list stops it at once.
    this.stream = stream;
    // Unplugged, taken by another app or its permission revoked: asking again once says which (or
    // goes on with another camera). A camera that keeps stopping is unavailable.
    track.addEventListener("ended", () => {
      if (seq !== this.#seq) return;
      if (this.#rechecked) {
        this.#release();
        return this.#go({ kind: "unavailable" });
      }
      this.#rechecked = true;
      void this.#start(this.#device, true);
    });
    let cameras: CameraOption[] = [];
    try {
      cameras = listCameras(await media.enumerateDevices());
    } catch {
      // The picker needs the list; one camera works without it.
    }
    if (seq !== this.#seq) return;
    const live = track.getSettings?.().deviceId ?? deviceId;
    this.#device = live;
    this.#go({ kind: "live", cameras, deviceId: live });
    if (!this.#watching && media.addEventListener) {
      media.addEventListener("devicechange", this.#devicesChanged);
      this.#watching = true;
    }
    void this.#scan(seq);
  }

  /** A camera plugged in or out while the sheet is open: the picker lists what is there now. */
  async #refreshCameras() {
    const seq = this.#seq;
    if (this.state.kind !== "live" || !this.env.media) return;
    let cameras: CameraOption[];
    try {
      cameras = listCameras(await this.env.media.enumerateDevices());
    } catch {
      return;
    }
    if (seq !== this.#seq || this.state.kind !== "live") return;
    this.#go({ ...this.state, cameras });
  }

  /** The view's frame source, set once the preview is mounted. */
  attach(grab: (() => Promise<string | null>) | null) {
    this.#grab = grab;
  }

  /** Another camera from the picker. */
  pick(deviceId: string): Promise<void> {
    if (this.state.kind === "live" && this.state.deviceId === deviceId) return Promise.resolve();
    return this.start(deviceId);
  }

  /** The window went out of view: the camera stops until it is back (`resume`) or Try Again. */
  pause() {
    if (this.state.kind !== "starting" && this.state.kind !== "live") return;
    this.#release();
    this.#go({ kind: "paused" });
  }

  /** The window is in view again: a camera paused for it starts again. */
  resume(): Promise<void> {
    if (this.state.kind !== "paused") return Promise.resolve();
    this.#rechecked = false;
    return this.#start(this.#device, true);
  }

  /** The live preview never showed a frame (showStream): the camera stops and counts as not starting. */
  stalled() {
    if (this.state.kind !== "live") return;
    this.#release();
    this.#go({ kind: "unavailable" });
  }

  /** The sheet closed: the camera stops now and nothing more is decoded. */
  close() {
    this.#release();
    if (this.#watching) {
      this.env.media?.removeEventListener?.("devicechange", this.#devicesChanged);
      this.#watching = false;
    }
    if (this.state.kind !== "closed") this.#go({ kind: "closed" });
  }

  async #scan(seq: number) {
    while (seq === this.#seq) {
      const grab = this.#grab;
      const frame = grab ? await grab().catch(() => null) : null;
      if (seq !== this.#seq) return;
      if (frame) {
        let texts: string[] = [];
        try {
          texts = (await this.env.decode(frame)).filter((text) => text.trim() !== "");
        } catch {
          // No QR code in this frame (or one rqrr could not read): try the next.
        }
        if (seq !== this.#seq) return;
        if (texts.length > 0) {
          this.close();
          this.onCodes(texts);
          return;
        }
      }
      await this.#wait(FRAME_INTERVAL_MS);
    }
  }

  /** Stops the stream and anything waiting on it. */
  #release(): number {
    if (this.stream) stopTracks(this.stream);
    this.stream = null;
    return ++this.#seq;
  }

  #go(state: CameraState) {
    this.state = state;
    this.changed();
  }
}

const listCameras = (devices: MediaDeviceInfo[]): CameraOption[] =>
  devices.filter((d) => d.kind === "videoinput" && d.deviceId).map((d) => ({ deviceId: d.deviceId, label: d.label }));

function stopTracks(stream: MediaStream) {
  for (const track of stream.getTracks()) track.stop();
}

/** `HTMLMediaElement.HAVE_CURRENT_DATA`: the video has a frame to show. */
const HAVE_CURRENT_DATA = 2;
/** How long a preview may show no frame before it is given its stream again. */
export const PREVIEW_STALL_MS = 1500;
/** How many times a preview with no frame is given its stream again. */
export const PREVIEW_REATTACHES = 3;
/** How long a preview may show no frame, the window in view, before the camera counts as not
 * starting: long enough for a slow real camera's first frame. */
export const PREVIEW_GIVE_UP_MS = 15_000;

export interface PreviewEnv {
  /** Whether the window is out of view, where a preview shows no frame and nothing is counted. */
  hidden?: () => boolean;
  setTimer?: (run: () => void, ms: number) => unknown;
  clearTimer?: (timer: unknown) => void;
}

const windowHidden = () => typeof document !== "undefined" && document.visibilityState === "hidden";

/** Shows `stream` in `video`. WebKit sometimes never starts a stream it was given (no frame, and
 * `play()` never settles) until it is given the stream again: a preview with no frame after
 * `PREVIEW_STALL_MS` gets it again, up to `PREVIEW_REATTACHES` times, and `onStalled` runs once it
 * has shown none for `PREVIEW_GIVE_UP_MS`. The watch ends at the first frame, when the camera's track ends or is muted, or
 * with the returned stop. */
export function showStream(video: HTMLVideoElement, stream: MediaStream | null, onStalled: () => void, env: PreviewEnv = {}): () => void {
  video.srcObject = stream;
  if (!stream) return () => undefined;
  void video.play().catch(() => undefined);
  const hidden = env.hidden ?? windowHidden;
  const setTimer = env.setTimer ?? ((run, ms) => setTimeout(run, ms));
  const clearTimer = env.clearTimer ?? ((timer) => clearTimeout(timer as ReturnType<typeof setTimeout>));
  let reattached = 0;
  let waited = 0;
  let timer: unknown = null;
  const check = () => {
    timer = null;
    if (video.readyState >= HAVE_CURRENT_DATA) return;
    const track = stream.getVideoTracks()[0];
    if (!track || track.readyState !== "live" || track.muted) return;
    if (hidden()) {
      timer = setTimer(check, PREVIEW_STALL_MS);
      return;
    }
    waited += PREVIEW_STALL_MS;
    if (waited >= PREVIEW_GIVE_UP_MS) return onStalled();
    if (reattached < PREVIEW_REATTACHES) {
      reattached += 1;
      video.srcObject = null;
      video.srcObject = stream;
      void video.play().catch(() => undefined);
    }
    timer = setTimer(check, PREVIEW_STALL_MS);
  };
  timer = setTimer(check, PREVIEW_STALL_MS);
  return () => {
    if (timer !== null) clearTimer(timer);
    timer = null;
  };
}

/** The frame `video` shows, scaled to `FRAME_MAX_SIDE`, as a base64 JPEG; `null` before it has one. */
export async function grabFrame(video: HTMLVideoElement, canvas: HTMLCanvasElement): Promise<string | null> {
  const { videoWidth: w, videoHeight: h } = video;
  if (!w || !h || video.readyState < 2) return null;
  const scale = Math.min(1, FRAME_MAX_SIDE / Math.max(w, h));
  canvas.width = Math.round(w * scale);
  canvas.height = Math.round(h * scale);
  const ctx = canvas.getContext("2d");
  if (!ctx) return null;
  ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.92));
  if (!blob) return null;
  return bytesToBase64(new Uint8Array(await blob.arrayBuffer()));
}
