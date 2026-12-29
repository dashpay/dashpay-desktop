// Lock screen ▸ Scan to pay (app/lockScan.ts): the camera opens while the wallet stays locked; a
// payment request it reads waits, alone, for the unlock, which lands on Pay filled in. On a phone
// (a native scanner, else the web camera).

import { useState } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { useBackend } from "../api/queries";
import { device } from "../app/device";
import { paymentOf } from "../app/lockScan";
import { navigate, openPayForm, openPaymentRequest, ui, type Route } from "../app/ui";
import { CameraScanSheet } from "../components/CameraScanSheet";
import { cameraSupported } from "../components/cameraScan";
import { ScanScreen } from "../components/ScanScreen";
import { DashButton } from "../components/basics";
import { VectorIcon } from "../components/icons/vector";
import { useT } from "../i18n";
import "./everyday.css";

/** Where Scan to pay is: the lock screen's prompt line says `ready` and `notPayment` in place. */
export type ScanToPayState = "idle" | "reading" | "ready" | "notPayment";

/** The lock prompt's text and test id for `state`; `null` keeps the lock's own prompt. */
export function scanPrompt(state: ScanToPayState): { key: "lock.scanPay.ready" | "lock.scanPay.notPayment"; testId: string } | null {
  if (state === "ready") return { key: "lock.scanPay.ready", testId: "lock-scan-ready" };
  if (state === "notPayment") return { key: "lock.scanPay.notPayment", testId: "lock-scan-not-payment" };
  return null;
}

/** `before` is the page the window showed before the scan put Pay there, for Discard: the lock screen
 * keeps it with `state`, so a Scan to pay drawn again (a phone turned across the layouts) still knows it. */
export function ScanToPay({ network, state, setState, before, tile }: { network: NetworkInfo; state: ScanToPayState; setState: (s: ScanToPayState) => void; before: { current: Route | null }; tile: boolean }) {
  const t = useT();
  const b = useBackend();
  const native = device.info.capabilities.nativeScan;
  const [camera, setCamera] = useState(false);
  // A phone's action, as Quick Receive's companion; a computer's lock screen stays as it was.
  if (!device.info.mobile || (!native && !cameraSupported())) return null;

  const applyPayment = async (texts: string[]): Promise<string | null> => {
    setState("reading");
    const found = await paymentOf(b, network.dirName, texts);
    if (found.kind === "none") {
      setState("notPayment");
      return t("lock.scanPay.notPayment");
    }
    before.current ??= ui.get().route;
    if (found.kind === "pay") openPayForm({ payPrefill: found.prefill });
    else openPaymentRequest(found.request);
    setState("ready");
    return null;
  };
  const read = async (texts: string[] | null) => {
    if (texts === null) return;
    const why = await applyPayment(texts);
    device.haptic(why === null ? "success" : "error");
  };
  const scan = () => {
    setState("idle");
    setCamera(true);
  };
  const discard = () => {
    navigate(before.current ?? "home", { payPrefill: null, payRequest: null });
    before.current = null;
    setState("idle");
  };

  // In place of each other, so the lock screen never moves: Scan to pay, and Discard once a payment waits.
  const ready = state === "ready";
  const action = {
    "data-testid": ready ? "lock-scan-discard" : "lock-scan-pay",
    disabled: state === "reading",
    onClick: ready ? discard : scan,
  };
  const label = t(ready ? "lock.scanPay.discard" : "lock.scanPay.button");
  return (
    <>
      {tile ? (
        <button type="button" className="lock-tile" {...action}>
          <VectorIcon name={ready ? "close" : "scan"} size={28} />
          <span>{label}</span>
        </button>
      ) : (
        <DashButton variant="tintedWhite" {...action}>
          {label}
        </DashButton>
      )}
      {camera &&
        (native ? (
          <ScanScreen testId="lock-scan-screen" actions={false} onClose={() => setCamera(false)} onCodes={applyPayment} />
        ) : (
          <CameraScanSheet testId="lock-scan-camera-sheet" onClose={() => setCamera(false)} onCodes={(texts) => void read(texts)} />
        ))}
    </>
  );
}
