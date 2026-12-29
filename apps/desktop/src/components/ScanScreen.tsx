// The phone's scanner: a full-screen page over whatever opened it, the camera's preview with a
// framed target, the torch where the camera has one, and Paste and Choose image for a code that is
// not in front of the camera. Where the OS shell offers a native live scanner (`nativeScan`), the
// native camera preview mounts directly behind the transparent web view while this same chrome sits
// on top; otherwise the web view's `getUserMedia` + `scanQrImage` loop drives the preview. Closing
// it (the X, system back, Escape) returns to the page under it, unchanged.
//
// `onCodes` gets every code read; it returns why none of them could be used, and the page then
// says so and keeps scanning, or `null` when one was taken (the page closes).

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useBackend } from "../api/queries";
import { ownSurfaceUntilReturn } from "../app/appPresence";
import { device } from "../app/device";
import { bytesToBase64 } from "../app/files";
import { useBackHandler } from "../app/navigation";
import { imageError, MAX_IMAGE_BYTES } from "../contacts/add";
import { useT } from "../i18n";
import { useModel } from "../onboarding/model";
import { CameraMessage } from "./CameraScanSheet";
import { CameraScanModel, cameraSupported, grabFrame, showStream, type CameraState } from "./cameraScan";
import { NativeScanModel } from "./nativeScan";
import { PasteButton } from "./PasteButton";
import { useHoldScan } from "./scanOpen";

export type ScanHandler = (texts: string[]) => Promise<string | null> | string | null;

/** A torch the running web camera can turn on; `null` where it has none. */
function useWebTorch(stream: MediaStream | null) {
  const [on, setOn] = useState(false);
  const track = stream?.getVideoTracks()[0] ?? null;
  const caps = track && typeof track.getCapabilities === "function" ? (track.getCapabilities() as { torch?: boolean }) : null;
  useEffect(() => setOn(false), [track]);
  if (!track || !caps?.torch) return null;
  return {
    on,
    toggle: () => {
      const next = !on;
      void track
        .applyConstraints({ advanced: [{ torch: next } as MediaTrackConstraintSet] })
        .then(() => setOn(next))
        .catch(() => undefined);
    },
  };
}

export function ScanScreen({
  onCodes,
  onClose,
  testId = "scan-screen",
  actions = true,
}: {
  onCodes: ScanHandler;
  onClose: () => void;
  testId?: string;
  /** Whether to show the Paste and Choose image actions at the bottom (off on the lock screen). */
  actions?: boolean;
}) {
  useHoldScan();
  const native = device.info.capabilities.nativeScan;
  return native ? (
    <NativeScan onCodes={onCodes} onClose={onClose} testId={testId} actions={actions} />
  ) : (
    <WebScan onCodes={onCodes} onClose={onClose} testId={testId} actions={actions} />
  );
}

/** Native live scanner (AVFoundation on iOS, CameraX + ZXing-C++ on Android): renders the preview
 * behind the transparent web view while sharing the exact same ScanScreen overlay chrome. */
function NativeScan({ onCodes, onClose, testId, actions }: { onCodes: ScanHandler; onClose: () => void; testId: string; actions: boolean }) {
  const b = useBackend();
  const [model] = useState(
    () =>
      new NativeScanModel({
        start: () => device.scannerStart(),
        stop: () => device.scannerStop(),
        torch: (on) => device.scannerTorch(on),
      }),
  );
  const scanner = useModel(model);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const mounted = useRef(true);
  const fromSettings = useRef(false);
  const taking = useRef(false);
  const take = useRef<(texts: string[], fromCamera: boolean) => void>(() => undefined);

  const setBusyState = (next: boolean) => {
    busyRef.current = next;
    setBusy(next);
  };

  take.current = async (texts, fromCamera) => {
    if (taking.current) return;
    if (fromCamera && (busyRef.current || !model.shouldTakeCameraCode(texts))) return;
    taking.current = true;
    setBusyState(true);
    setProblem(null);
    let why: string | null;
    try {
      why = await onCodes(texts);
    } catch (e) {
      why = imageError(e);
    }
    setBusyState(false);
    // One taken: the camera still runs until the page has closed, and no second code may follow it.
    if (why === null && mounted.current) {
      device.haptic("success");
      return onClose();
    }
    taking.current = false;
    if (!mounted.current || why === null) return;
    device.haptic("error");
    if (fromCamera) model.noteRejected(texts);
    setProblem(why);
  };

  const live = scanner.state.kind === "live";

  // The page is clear only while the native preview is live behind it, from the frame the scanner shows
  // it to the frame it closes: a layout effect, so neither frame shows the page through the scanner.
  useLayoutEffect(() => {
    if (!live) return;
    const root = document.documentElement;
    root.dataset.nativeScan = "true";
    return () => {
      delete root.dataset.nativeScan;
    };
  }, [live]);

  useEffect(() => {
    mounted.current = true;
    let active = true;
    const onResume = () => {
      void model.resume();
      // Back from the OS settings the camera was refused in: it may be allowed now.
      if (fromSettings.current && model.state.kind === "denied") {
        fromSettings.current = false;
        void model.start();
      }
    };
    const stopEvents = b.onShellEvent((event) => {
      if (!active) return;
      if (event.kind === "scanned") void take.current(event.texts, true);
      else if (event.kind === "scannerLost") model.lost();
      else if (event.kind === "presence") {
        if (event.state === "away") model.pause();
        else if (event.state === "front") onResume();
      }
    });
    void model.start();
    const hidden = () => {
      if (document.visibilityState === "hidden") model.pause();
      else onResume();
    };
    document.addEventListener("visibilitychange", hidden);
    return () => {
      active = false;
      mounted.current = false;
      document.removeEventListener("visibilitychange", hidden);
      void stopEvents.then((off) => off()).catch(() => undefined);
      model.close();
    };
  }, [b, model]);

  const torch =
    live && scanner.hasTorch
      ? {
          on: scanner.torchOn,
          toggle: () => void model.toggleTorch(),
        }
      : null;

  return (
    <ScanChrome
      testId={testId}
      native
      state={scanner.state}
      torch={torch}
      problem={problem}
      busy={busy}
      actions={actions}
      onClose={onClose}
      onRetry={() => void model.start()}
      onOpenSettings={() => {
        fromSettings.current = true;
        void device.openAppSettings();
      }}
      onProblem={setProblem}
      onBusy={setBusyState}
      onSubmit={(texts) => void take.current(texts, false)}
    />
  );
}

function WebScan({ onCodes, onClose, testId, actions }: { onCodes: ScanHandler; onClose: () => void; testId: string; actions: boolean }) {
  const b = useBackend();
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const take = useRef<(texts: string[]) => void>(() => undefined);
  const [model] = useState(
    () =>
      new CameraScanModel(
        { media: typeof navigator === "undefined" ? undefined : navigator.mediaDevices, decode: (image) => b.scanQrImage(image), rear: device.info.mobile },
        (texts) => take.current(texts),
      ),
  );
  const camera = useModel(model);
  const video = useRef<HTMLVideoElement>(null);
  const fromSettings = useRef(false);
  const supported = cameraSupported();

  // One code at a time: the camera, Paste and an image can each read one at once.
  const taking = useRef(false);
  take.current = async (texts) => {
    if (taking.current) return;
    taking.current = true;
    model.close();
    setBusy(true);
    setProblem(null);
    let why: string | null;
    try {
      why = await onCodes(texts);
    } catch (e) {
      why = imageError(e);
    }
    setBusy(false);
    taking.current = false;
    if (why === null) {
      device.haptic("success");
      return onClose();
    }
    device.haptic("error");
    setProblem(why);
    if (supported) void model.start();
  };

  useEffect(() => {
    if (!supported) return;
    const canvas = document.createElement("canvas");
    model.attach(() => (video.current ? grabFrame(video.current, canvas) : Promise.resolve(null)));
    void model.start();
    const hidden = () => {
      if (document.visibilityState === "hidden") model.pause();
      // Back from the OS settings the camera was refused in: it may be allowed now.
      else if (fromSettings.current && model.state.kind === "denied") {
        fromSettings.current = false;
        void model.start();
      } else model.resume();
    };
    document.addEventListener("visibilitychange", hidden);
    return () => {
      document.removeEventListener("visibilitychange", hidden);
      model.attach(null);
      model.close();
    };
  }, [model, supported]);
  const stream = camera.stream;
  useEffect(() => {
    const el = video.current;
    return el ? showStream(el, stream, () => model.stalled()) : undefined;
  }, [stream, model]);
  const torch = useWebTorch(stream);
  const state = supported ? camera.state : ({ kind: "unsupported" } as const);

  return (
    <ScanChrome
      testId={testId}
      native={false}
      state={state}
      torch={torch}
      videoRef={video}
      problem={problem}
      busy={busy}
      actions={actions}
      onClose={onClose}
      onRetry={() => void model.start()}
      onOpenSettings={() => {
        fromSettings.current = true;
        void device.openAppSettings();
      }}
      onProblem={setProblem}
      onBusy={setBusy}
      onSubmit={(texts) => void take.current(texts)}
    />
  );
}

function ScanChrome({
  testId,
  native,
  state,
  torch,
  videoRef,
  problem,
  busy,
  actions,
  onClose,
  onRetry,
  onOpenSettings,
  onProblem,
  onBusy,
  onSubmit,
}: {
  testId: string;
  native: boolean;
  state: CameraState;
  torch: { on: boolean; toggle: () => void } | null;
  videoRef?: React.RefObject<HTMLVideoElement | null>;
  problem: string | null;
  busy: boolean;
  actions: boolean;
  onClose: () => void;
  onRetry: () => void;
  onOpenSettings: () => void;
  onProblem: (problem: string | null) => void;
  onBusy: (busy: boolean) => void;
  onSubmit: (texts: string[]) => void;
}) {
  const t = useT();
  const b = useBackend();
  const file = useRef<HTMLInputElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const live = state.kind === "live";

  useBackHandler(true, onClose);
  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    closeButton.current?.focus();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  }, []);

  const paste = (text: string | null) => {
    onProblem(null);
    if (!text) return onProblem(t("components.scanner.nothingToPaste"));
    onSubmit([text]);
  };
  const image = async (picked: File | undefined) => {
    if (!picked) return;
    onProblem(null);
    if (picked.size > MAX_IMAGE_BYTES) return onProblem(t("contacts.scan.imageTooLarge"));
    onBusy(true);
    let texts: string[];
    try {
      texts = (await b.scanQrImage(bytesToBase64(new Uint8Array(await picked.arrayBuffer())))).filter((s) => s.trim() !== "");
    } catch (e) {
      return onProblem(imageError(e));
    } finally {
      onBusy(false);
    }
    if (texts.length === 0) return onProblem(t("components.scanner.noCode"));
    onSubmit(texts);
  };

  return createPortal(
    <div
      className="scan-screen"
      role="dialog"
      aria-modal="true"
      aria-labelledby={`${testId}-title`}
      data-testid={testId}
      data-state={state.kind}
      data-native={native ? "true" : undefined}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        e.stopPropagation();
        onClose();
      }}
    >
      {videoRef && <video ref={videoRef} className="scan-video" muted playsInline aria-label={t("components.camera.preview")} hidden={!live} />}
      <div className="scan-frame" aria-hidden="true">
        <span className="scan-frame-corner is-tl" />
        <span className="scan-frame-corner is-tr" />
        <span className="scan-frame-corner is-bl" />
        <span className="scan-frame-corner is-br" />
      </div>
      <header className="scan-top">
        <button ref={closeButton} type="button" className="scan-round" data-testid={`${testId}-close`} aria-label={t("components.sheet.close")} onClick={onClose}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M6 6l12 12M18 6 6 18" />
          </svg>
        </button>
        <h2 id={`${testId}-title`} className="scan-title">
          {t("components.scanner.title")}
        </h2>
        {torch ? (
          <button type="button" className="scan-round" data-testid={`${testId}-torch`} aria-pressed={torch.on} aria-label={t(torch.on ? "components.scanner.torchOff" : "components.scanner.torchOn")} onClick={torch.toggle}>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M8 3h8v4l-2 3v10a1 1 0 0 1-1 1h-2a1 1 0 0 1-1-1V10L8 7V3Z" />
              {torch.on && <path d="M12 13v2" />}
            </svg>
          </button>
        ) : (
          <span className="scan-round is-empty" />
        )}
      </header>
      <div className="scan-middle">
        {!live && <CameraMessage state={state} testId={testId} />}
        {/* A refused camera is turned back on in the OS settings: one button there, where the shell can open them. */}
        {state.kind === "denied" && device.info.capabilities.appSettings ? (
          <button type="button" className="scan-action scan-retry" data-testid={`${testId}-settings`} onClick={onOpenSettings}>
            {t("components.camera.openSettings")}
          </button>
        ) : (
          (state.kind === "denied" || state.kind === "noCamera" || state.kind === "unavailable" || state.kind === "paused") && (
            <button type="button" className="scan-action scan-retry" data-testid={`${testId}-retry`} onClick={onRetry}>
              {t("components.camera.tryAgain")}
            </button>
          )
        )}
      </div>
      <div className="scan-bottom">
        <p className={problem ? "scan-status is-problem" : "scan-status"} role={problem ? "alert" : "status"} data-testid={`${testId}-status`}>
          {problem ?? (busy ? t("pay.scan.reading") : "")}
        </p>
        {actions && (
          <div className="scan-actions">
            {(device.info.capabilities.pasteText || device.info.capabilities.pasteButton) && (
              <PasteButton className="scan-action is-paste" data-testid={`${testId}-paste`} disabled={busy} label={t("components.scanner.paste")} onText={paste} />
            )}
            <button type="button" className="scan-action" data-testid={`${testId}-image`} disabled={busy} onClick={() => file.current?.click()}>
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <rect x="3.5" y="4.5" width="17" height="15" rx="2" />
                <circle cx="9" cy="9.5" r="1.6" />
                <path d="m4.5 18 5-5 3.5 3.5 2.5-2.5 4 4" />
              </svg>
              {t("components.scanner.image")}
            </button>
            <input
              ref={file}
              type="file"
              onClick={ownSurfaceUntilReturn}
              accept="image/*"
              hidden
              data-testid={`${testId}-file`}
              onChange={(e) => {
                const picked = e.target.files?.[0];
                e.target.value = "";
                void image(picked);
              }}
            />
          </div>
        )}
      </div>
    </div>,
    document.body,
  );
}
