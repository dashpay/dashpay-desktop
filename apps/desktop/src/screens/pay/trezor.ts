import { isAppError, type Backend } from "../../api/backend";
import { refusedWhileLocked, subscribeWalletGate, walletGateClosed } from "../../api/lockGate";
import { isRescanFirst, RESCAN_HOLD_TEXT } from "../../app/rescanHold";
import { ui } from "../../app/ui";
import { t } from "../../i18n";
import { psbtErrorText, psbtSignErrorText, SESSION_BROADCASTS } from "../../tools/psbt";
import { psbtKeepsOutputs, unsignedKeepsPromise, type Confirmed, type Outcome, type Sending } from "./model";
import type { UnsignedPayment } from "./useDraft";

export type TrezorStage = "preparing" | "signing" | "checking";

export function watchPayment(account: string) {
  const controller = new AbortController();
  const cancel = () => controller.abort();
  const { walletId, payLinks } = ui.get();
  const check = () => {
    const now = ui.get();
    if (walletGateClosed() || now.route !== "pay" || now.walletId !== walletId || (walletId !== null && account !== walletId) || now.payLinks !== payLinks) cancel();
  };
  const stopUi = ui.subscribe(check);
  const stopLock = subscribeWalletGate(check);
  window.addEventListener("pagehide", cancel);
  check();
  return {
    cancel,
    signal: controller.signal,
    dispose() {
      stopUi();
      stopLock();
      window.removeEventListener("pagehide", cancel);
    },
  };
}

interface Payment {
  api: Pick<Backend, "analyzePsbt" | "trezorSignPsbt" | "revokeGrant">;
  walletId: string;
  grantId: string;
  confirmed: Confirmed;
  create: () => Promise<UnsignedPayment>;
  signal: AbortSignal;
  stage: (s: TrezorStage) => void;
  broadcasting: (sent: Sending) => void;
  /** What `e` says where an earlier payment stopped this one before it was handed over; else `null`. */
  stopped: (e: unknown) => Outcome | null;
}

function refusalText(error: unknown): string | null {
  if (isRescanFirst(error)) return RESCAN_HOLD_TEXT.text;
  if (refusedWhileLocked(error)) return psbtErrorText(error);
  if (!isAppError(error)) return null;
  switch (error.code) {
    case "send.cancelled":
    case "app.unknown_handle":
      return t("pay.error.cancelled");
    case "psbt.no_peers":
    case "psbt.broadcast_rejected":
    case "psbt.not_complete":
    case "send.held_until_restart":
      return psbtErrorText(error);
    default:
      if (error.data?.kind !== "notDispatched") return null;
      if (error.code === "storage") return t("pay.error.storage");
      if (error.code === "psbt.invalid" || error.code === "psbt.coin_held") return t("pay.error.outpointUnavailable");
      return psbtErrorText(error);
  }
}

/** A string keeps the review open for a fresh attempt. After handoff only a network outcome is possible. */
export async function sendOnTrezor({ api, walletId, grantId, confirmed, create, signal, stage, broadcasting, stopped }: Payment): Promise<Outcome | string> {
  let payment: UnsignedPayment;
  let signed: string;
  let tx: string;
  let finalized: string;
  try {
    signal.throwIfAborted();
    payment = await create();
    const { psbt } = payment;
    signal.throwIfAborted();
    const before = await api.analyzePsbt(walletId, psbt);
    signal.throwIfAborted();
    tx = before.unsignedTxid;
    if (!unsignedKeepsPromise(confirmed, before) || before.total === null || before.total > confirmed.total) return t("pay.error.changed");
    if (before.signability !== "trezor" || before.status !== "needsSignatures") return t("pay.confirm.trezor.unsupported");
    if (SESSION_BROADCASTS.get(tx)) return t("pay.confirm.trezor.earlier");
    stage("signing");
    signed = await api.trezorSignPsbt(walletId, psbt, grantId, signal);
    signal.throwIfAborted();
    stage("checking");
    const after = await api.analyzePsbt(walletId, signed);
    signal.throwIfAborted();
    if (after.unsignedTxid !== tx || after.total !== before.total || !psbtKeepsOutputs(confirmed, after)) return t("pay.error.changed");
    if (after.status !== "complete" || after.unsignedInputs !== 0 || !after.finalizedTxid) return t("pay.confirm.trezor.incomplete");
    finalized = after.finalizedTxid;
    if (SESSION_BROADCASTS.get(tx)) return t("pay.confirm.trezor.earlier");
  } catch (e) {
    return signal.aborted ? t("onboarding.hardware.errors.cancelled") : psbtSignErrorText(e);
  } finally {
    void api.revokeGrant(grantId).catch(() => null);
  }

  const sent = { amount: confirmed.estimate.totalSent, fee: confirmed.estimate.fee };
  SESSION_BROADCASTS.set(tx, { kind: "pending" });
  broadcasting(sent);
  try {
    const txid = await payment.broadcast(signed);
    if (txid === finalized) {
      SESSION_BROADCASTS.set(tx, { kind: "sent", txid });
      return { kind: "sent", ...sent, txid };
    }
  } catch (e) {
    const outcome = stopped(e);
    if (outcome) {
      SESSION_BROADCASTS.set(tx, null);
      return outcome;
    }
    const text = refusalText(e);
    if (text !== null) {
      SESSION_BROADCASTS.set(tx, null);
      return { kind: "failed", text };
    }
  }
  SESSION_BROADCASTS.set(tx, { kind: "unknown" });
  return { kind: "unknown", ...sent, txid: finalized, retry: false, text: t("pay.confirm.trezor.unknown") };
}
