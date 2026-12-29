// The ways to read a QR code, as one group of equal buttons wherever a screen takes one (Pay to, Add
// Contact, Connect an app, Join's invitation): Camera, Screen and Image. Camera comes first, and is the
// screen's primary action where scanning is its task. It shows only where the web view can use a camera,
// and Screen only where the OS offers a region picker. `compact` draws each as its icon alone, named
// for a screen reader and in its tooltip: Send to's row, where they sit beside the named sources.
// On a phone the three are one Scan button: the full-screen scanner (ScanScreen) has the camera,
// Paste and Choose image in one place, and a phone has no screen to pick a region of.

import { useEffect, useState, type ReactNode } from "react";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { useT } from "../i18n";
import { DashButton, type ButtonSize } from "./basics";
import { CameraScanSheet } from "./CameraScanSheet";
import { cameraSupported } from "./cameraScan";
import { ScanScreen } from "./ScanScreen";

export type QrSourcesProps = {
  testIds: { camera: string; screen: string; screenCancel: string; image: string };
  /** Camera is the screen's primary action (when a camera is there). */
  primary?: boolean;
  size?: ButtonSize;
  /** Fills the width: three equal columns. */
  fill?: boolean;
  /** Icons alone, each named by its tooltip and accessible name. */
  compact?: boolean;
  disabled?: boolean;
  onCodes: (texts: string[]) => void;
  /** Runs as the camera sheet opens: the screen drops a popup under way. */
  onCameraOpen?: () => void;
  onImage: () => void;
  /** `null`: this OS has no region picker. */
  screen: { capturing: boolean; onScan: () => void; onCancel: () => void } | null;
  /** Whether this OS has a region picker is still being asked: the group keeps its room, unseen, until it knows. */
  screenPending?: boolean;
};

/** Whether the system lists a camera (asked only when `ask`); `null` until it answers, and `true`
 * when it cannot say. */
function useCameraPresent(ask: boolean): boolean | null {
  const asking = ask && !!navigator.mediaDevices?.enumerateDevices;
  const [present, setPresent] = useState<boolean | null>(null);
  useEffect(() => {
    if (!asking) return;
    let current = true;
    navigator.mediaDevices.enumerateDevices().then(
      (devices) => current && setPresent(devices.some((d) => d.kind === "videoinput")),
      () => current && setPresent(true),
    );
    return () => void (current = false);
  }, [asking]);
  return asking ? present : true;
}

/** How long the group waits, unseen, for its answers before it shows as it is. */
const SETTLE_MS = 3000;

export function QrSources(props: QrSourcesProps) {
  return useCompact() ? <PhoneScan {...props} /> : <WindowSources {...props} />;
}

/** The phone's one Scan button and the scanner it opens. */
function PhoneScan({ testIds, primary = false, disabled = false, onCodes, onCameraOpen }: QrSourcesProps) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <div className="qr-sources is-phone" role="group" aria-label={t("components.qrSources.group")}>
      <DashButton type="button" variant={primary ? "filledBlue" : "tintedBlue"} size="medium" data-testid={testIds.camera} disabled={disabled} onClick={() => {
        onCameraOpen?.();
        setOpen(true);
      }}>
        <CameraIcon />
        <span className="qr-source-label">{t("components.scanner.title")}</span>
      </DashButton>
      {open && (
        <ScanScreen
          testId={`${testIds.camera}-screen`}
          onClose={() => setOpen(false)}
          onCodes={(texts) => {
            onCodes(texts);
            return null;
          }}
        />
      )}
    </div>
  );
}

function WindowSources({ testIds, primary = false, size = "small", fill = false, compact = false, disabled = false, onCodes, onCameraOpen, onImage, screen: offered, screenPending = false }: QrSourcesProps) {
  const t = useT();
  const native = device.info.capabilities.nativeScan;
  const supported = native || cameraSupported();
  const [camera, setCamera] = useState(false);
  const present = useCameraPresent(primary && !native && supported);
  const screen = device.info.capabilities.screenCapture ? offered : null;
  // Camera's weight and Screen's place come from answers: the group shows once both are in, as it stays,
  // or after SETTLE_MS if one never comes.
  const answering = present === null || (screenPending && device.info.capabilities.screenCapture);
  const [waited, setWaited] = useState(false);
  useEffect(() => {
    if (!answering) return;
    const timer = setTimeout(() => setWaited(true), SETTLE_MS);
    return () => clearTimeout(timer);
  }, [answering]);
  const settling = answering && !waited;
  const source = (testId: string, icon: ReactNode, label: string, onClick: () => void, filled = false, enabled = !disabled) => (
    <DashButton type="button" variant={filled ? "filledBlue" : compact ? "tintedGray" : "tintedBlue"} size={size} data-testid={testId} disabled={!enabled} title={compact ? label : undefined} onClick={onClick}>
      {icon}
      <span className={compact ? "sr-only" : "qr-source-label"}>{label}</span>
    </DashButton>
  );
  return (
    <div className={`qr-sources${fill ? " is-fill" : ""}${compact ? " is-compact" : ""}${settling ? " is-settling" : ""}`} role="group" aria-label={t("components.qrSources.group")}>
      {supported &&
        source(testIds.camera, <CameraIcon />, t("components.qrSources.camera"), () => {
          onCameraOpen?.();
          setCamera(true);
        }, primary && present === true)}
      {screen &&
        (screen.capturing
          ? source(testIds.screenCancel, compact ? <CancelIcon /> : <ScreenIcon />, t("components.qrSources.cancelScreen"), screen.onCancel, false, true)
          : source(testIds.screen, <ScreenIcon />, t("components.qrSources.screen"), screen.onScan))}
      {source(testIds.image, <ImageIcon />, t("components.qrSources.image"), onImage)}
      {camera &&
        (native ? (
          <ScanScreen
            testId={`${testIds.camera}-screen`}
            onClose={() => setCamera(false)}
            onCodes={(texts) => {
              onCodes(texts);
              return null;
            }}
          />
        ) : (
          <CameraScanSheet testId={`${testIds.camera}-sheet`} onClose={() => setCamera(false)} onCodes={onCodes} />
        ))}
    </div>
  );
}

const icon = (paths: ReactNode) => (
  <svg className="qr-source-icon" viewBox="0 0 20 20" width="16" height="16" aria-hidden="true">
    {paths}
  </svg>
);

export function CameraIcon() {
  return icon(
    <>
      <path d="M3.5 6.5h2.5l1.25-1.75h5.5L14 6.5h2.5a1 1 0 0 1 1 1v7.75a1 1 0 0 1-1 1h-13a1 1 0 0 1-1-1V7.5a1 1 0 0 1 1-1Z" />
      <circle cx="10" cy="11" r="2.75" />
    </>,
  );
}

function ScreenIcon() {
  return icon(
    <>
      <rect x="2.5" y="3.5" width="15" height="10.5" rx="1.25" />
      <path d="M7 17h6M10 14v3" />
      <path d="M6.5 7V6h1M12.5 6h1v1M13.5 10.5v1h-1M7.5 11.5h-1v-1" />
    </>,
  );
}

function CancelIcon() {
  return icon(<path d="m5.5 5.5 9 9M14.5 5.5l-9 9" />);
}

function ImageIcon() {
  return icon(
    <>
      <rect x="2.75" y="3.75" width="14.5" height="12.5" rx="1.5" />
      <circle cx="7.25" cy="8" r="1.25" />
      <path d="m3.5 15 4.25-4.25 3 3 2.25-2.25 3.5 3.5" />
    </>,
  );
}
