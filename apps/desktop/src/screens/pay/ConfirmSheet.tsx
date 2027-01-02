// The confirm sheet (UX-SPEC §4.7 C23, iOS ConfirmPaymentSheet): what leaves the wallet, to
// whom, the fee and the coins used; the passphrase when the payment policy asks (U-03 D3).
// Send: a `payment` grant for this payment, capped at the confirmed total, the signature, the check that the signed
// transaction keeps the sheet's promise, then the broadcast (U-03 D2). Create Unsigned makes the
// draft a PSBT instead, copies it and opens Tools ▸ PSBT with it; a paired Trezor signs directly
// in this sheet. Advanced can still open an export-only review.
// To a DashPay contact (DP3-06 D9–D12): "Pay to" names the contact, there is no Create Unsigned,
// and "Accept and pay" accepts the contact's request and pays it under one credential and one
// lease, ended once the first broadcast returned.

import { useLiveError } from "../../app/useLiveError";
import { AddressLine } from "../../components/AddressLine";
import { saysKeyLost, useDeviceProtected, useDeviceProtectedUnknown, useDeviceUnlock, usePinRecheck, usePinWaitUntil, useUnlockMethodName } from "../../app/useDeviceUnlock";
import { BIOMETRIC_CREDENTIAL, DEVICE_CREDENTIAL } from "../../app/deviceUnlock";
import { isPinCredential, isPinWallet, pinCredential, pinLengthOf } from "../../app/pin";
import { device as host } from "../../app/device";
import { elementOnScreen, padOnScreen, PinPadView, usePinEntry } from "../../components/PinPad";
import { PinGone, useBiometricKey } from "../../components/passphrase";
import { useCompact } from "../../app/layout";
import { TipChanged, TipPending, tipName, verifyTip, type TipRecipient } from "../../dashpay/tips";
import { refusedForEarlier } from "../../shielded/flow";
import { SHIELDED_CODES } from "../../api/pending";
import { arrivedAfterAll } from "./ArrivalSeen";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { hasCode, isAppError } from "../../api/backend";
import { refusedWhileLocked } from "../../api/lockGate";
import type { AppError, AuthGrant, CredentialSpec, NetworkInfo, PaymentTarget } from "../../api/generated/types";
import { keys, useBackend, useDeviceApproval, useLockStatus, usePaymentAuthentication, useQuickUnlockPolicy, useUtxos, useWallets } from "../../api/queries";
import { shownSync } from "../../api/syncDisplay";
import { CaptureGuard, navigate, useUi } from "../../app/ui";
import { AmountText, Chip, DashButton, VisuallyHidden } from "../../components/basics";
import { DetailRow } from "../../components/detail";
import { LoadingState } from "../../components/history";
import { DetailsSheet } from "../../components/DetailsSheet";
import { PinnedFoot } from "../../components/pinnedFoot";
import { Sheet, SheetClose } from "../../components/sheet";
import { useArmed } from "../../components/arm";
import { FiatLine, useFiat } from "../../fiat/rates";
import { useDisplay } from "../../format/display";
import { feeWarningText, payFeeWarning } from "../../format/feeWarning";
import { messageTable, t as tr, useT } from "../../i18n";
import { exact } from "../../format/amount";
import { swapQuoteRefused } from "../../dex/expiry";
import { SendingSteps } from "../../components/SendingSteps";
import { DIRECT_STEPS, FUNDED_STEPS, reached, WAITING_STEPS, watchSendSteps, type SendProgress, type SendStep } from "../../payments/sendSteps";
import type { FundedEstimate } from "../giftCards/funding";
import { expiryText, paymentRequestRefused, requestErrorText, requestLive, requestUnconfirmed, type RequestFacts } from "./paymentRequest";
import { Avatar } from "../contacts/Avatar";
import { useActionToast } from "../contacts/afterAction";
import { targetTitle } from "./CoinControl";
import { KeepsRoom, reviewStands, type ReviewedPayee } from "./payeeName";
import { PublicRecipient } from "./PublicRecipient";
import { AcceptFailed, acceptFailedText, acceptUnderLease, acceptedText, reviewNames } from "./contact";
import { syncRefusalText } from "./paymentSync";
import { usePaymentSyncHold } from "./usePaymentSyncHold";
import { type WalletPayee } from "./wallet";
import { ReviewedWalletPayee } from "./WalletPayeeView";
import { identityShortfall } from "../../dashpay/topup";
import { IdentityTopUp } from "../dashpay/TopUpSheet";
import {
  acceptAndPayValue,
  authRefusal,
  broadcastFailure,
  confirmActions,
  contactConfirmActions,
  contactsUpdatingNotice,
  credentialPrompt,
  DEFAULT_TARGET_BLOCKS,
  failureText,
  foundKeyLost,
  fundedPromise,
  GRANT_LIFE_MS,
  GRANT_MARGIN_MS,
  movedNote,
  notSentOutcome,
  contactRefusal,
  orderNotSentOutcome,
  paysGiftOrder,
  PayFundingRefused,
  contactPrepareNotSent,
  isContact,
  keepsPromise,
  mixedSendNotes,
  paysWithUnmixed,
  receivesChanged,
  receivedAmounts,
  settleNotSent,
  subtractsFee,
  UNRECORDED,
  unsignedKeepsPromise,
  type Advanced,
  type Confirmed,
  type Outcome,
  type Sending,
} from "./model";
import { sendOnTrezor, watchPayment, type TrezorStage } from "./trezor";
import type { PayAttempt } from "./form";
import type { DraftApi, DraftSpec, UnsignedPayment } from "./useDraft";
import { psbtErrorText } from "../../tools/psbt";
import "./paymentRequest.css";
import { monotonicMs } from "../../app/monotonic";
import { useEmptied } from "../../app/emptiedField";

const USING: Readonly<Record<Advanced["coins"], string>> = messageTable("pay.confirm.using", ["any", "mixed", "selected"]);

/** The contact a payment pays (DP3-06): who it is, and whether Send accepts their request too. */
export interface ConfirmContact extends ReviewedPayee {
  identity: string;
  acceptsToo: boolean;
  /** The accept went through (D11): the form pays without it from now on. */
  onAccepted: () => void;
}

function coinsText(coins: Advanced): string {
  return coins.coins === "selected" ? tr("pay.confirm.selectedCoins", { count: coins.selected.length }) : USING[coins.coins];
}

/** The name beside a payee's address. One from a payment link (`linkLabel`) says so: the address is what the payment
 * goes to. */
function PayeeLabel({ label, linkLabel }: { label?: string | null; linkLabel: string }) {
  const t = useT();
  const name = linkLabel || label;
  if (!name) return null;
  return (
    <>
      <span className="confirm-label verbatim">{name}</span>
      {linkLabel !== "" && (
        <span className="confirm-label-source" data-testid="pay-confirm-label-source">
          {t("pay.confirm.linkLabel")}
        </span>
      )}
    </>
  );
}

export function ConfirmSheet({
  confirmed,
  spec,
  coins,
  walletId,
  network,
  draft,
  returnFocus,
  onCancel,
  onOutcome,
  onSend,
  contact,
  wallet,
  tip,
  linkLabel = "",
  buys,
  unsigned = false,
  trezor = false,
}: {
  tip?: TipRecipient;
  /** The name a payment link or a scanned code gave the first recipient; "" where the user or the address book gave it. */
  linkLabel?: string;
  /** What the payment buys, when its amount alone does not say it: a row of its own. */
  buys?: { label: string; value: string };
  contact?: ConfirmContact;
  /** Another open wallet in this app that the payment pays directly. */
  wallet?: WalletPayee;
  /** Advanced's Create unsigned transaction (P15): the sheet reviews a PSBT and sends nothing. */
  unsigned?: boolean;
  trezor?: boolean;
  confirmed: Confirmed;
  spec: DraftSpec;
  coins: Advanced;
  walletId: string;
  network: NetworkInfo;
  draft: DraftApi;
  returnFocus: () => HTMLElement | null;
  onCancel: () => void;
  /** A result that is no payment's (Create Unsigned's). */
  onOutcome: (o: Outcome) => void;
  /** Send was pressed: the payment's own handle for what follows, kept past the sheet. */
  onSend: (sending: Sending) => PayAttempt | null;
}) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const [shortfall, setShortfall] = useState<bigint | null>(null);
  const shown = useDisplay(network);
  const { chain, amountUnit } = shown;
  const lock = useLockStatus();
  const policy = usePaymentAuthentication();
  const quick = useQuickUnlockPolicy(policy.data === false);
  // `undefined` until the wallet list is read: neither the prompt nor Send shows before it is
  // known whether the wallet can sign.
  const wallets = useWallets();
  const watchOnlyKnown = wallets.data?.find((w) => w.walletId === walletId)?.watchOnly;
  // Read and not there, or not readable: Send stays hidden, and the sheet says why.
  const walletUnknown = watchOnlyKnown === undefined && (wallets.isError || wallets.isSuccess);
  const request = draft.paymentRequest;
  const giftOrder = paysGiftOrder(draft);
  const invoice = giftOrder || draft.dexSwap === true || request !== undefined;
  // A payment another balance funds first also spends what that move takes.
  const funding = useMemo(() => draft.funding?.(confirmed.estimate, spec) ?? null, [draft, confirmed.estimate, spec]);
  // An unsigned transaction is the Dash wallet's alone: none of a payment whose Dash is still to move.
  const canCreateUnsigned = !contact && !invoice && !funding;
  const watchOnlyNote = !canCreateUnsigned && watchOnlyKnown === true
    ? t(contact ? "pay.contact.watchOnly" : "pay.request.watchOnly")
    : null;
  // A payment request's expiry, counted down while the sheet is open.
  const [nowMs, setNowMs] = useState(() => Date.now());
  useEffect(() => {
    if (request?.expiresAt == null) return;
    const id = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [request?.expiresAt]);
  const requestExpired = request !== undefined && !requestLive(request.expiresAt, nowMs);
  const hardware = trezor && watchOnlyKnown === true && !unsigned && canCreateUnsigned && !isContact(confirmed.recipient);
  const actions = canCreateUnsigned ? confirmActions(unsigned, hardware ? false : watchOnlyKnown) : contactConfirmActions(watchOnlyKnown);
  const payment = useRef<ReturnType<typeof watchPayment> | null>(null);
  const [stage, setStage] = useState<TrezorStage | null>(null);
  const close = () => {
    payment.current?.cancel();
    onCancel();
  };
  const [askAnyway, setAskAnyway] = useState(false);
  const [passphrase, setPassphrase] = useState("");
  // A device-protected wallet (docs/design/MOBILE-UNLOCK.md): Send raises the phone's prompt.
  const deviceLock = useDeviceProtected();
  const deviceUnknown = useDeviceProtectedUnknown();
  const method = useUnlockMethodName();
  // A PIN wallet (briefs/pin-unlock.md): Send raises its biometric when that is on; a cancelled or
  // failed prompt, or a wallet without one, takes the PIN on the pad here, and the last digit sends.
  const unlockStatus = useDeviceUnlock();
  const pinWallet = isPinWallet(unlockStatus);
  const pinLength = pinLengthOf(unlockStatus);
  const pinBiometric = pinWallet && unlockStatus?.biometricUnlock === true && (host.info.capabilities.biometrics || unlockStatus.biometrics);
  const [padAsked, setPadAsked] = useState(false);
  /** The last attempt took the PIN: only the recovery phrase opens the wallet now. Or the phone lost
   * the key, a PIN's or its lock's, and a new PIN is due: nothing is asked before it is set. */
  const [pinLost, setPinLost] = useState(false);
  const pinGone = unlockStatus?.newPinDue === true || (pinWallet && (pinLost || unlockStatus?.keyLost === true));
  /** The PIN's credential marker, from the pad's last digit to the authorize call. */
  const pinSecret = useRef<string | null>(null);
  const pinRefused = useRef(false);
  const [error, setError] = useLiveError();
  const [busy, setBusy] = useState(false);
  /** Shielded makes this payment or funds it, which takes longer: how far it is. */
  const [sending, setSending] = useState<SendProgress | null>(null);
  /** The room, in px, the actions had, and all that asks for the approval, for what takes their place while it sends. */
  const room = useRef({ actions: 0, all: 0 });
  const actionsRow = useRef<HTMLDivElement>(null);
  // Send takes no press for a moment after the sheet opens (QT-059: a double click or a held Enter
  // that opened the review must not also send). It looks ready all along: no number, no other label.
  // The same again once Details closes: the second click of a double click beside it lands here.
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [detailsClosed, setDetailsClosed] = useState(0);
  const opened = useArmed();
  const countdown = useArmed(true, detailsClosed) ? 0 : 1;
  const onDetails = (open: boolean) => {
    setDetailsOpen(open);
    if (!open) setDetailsClosed((n) => n + 1);
  };
  const compact = useCompact();
  const [checkingContact, setCheckingContact] = useState(false);
  const [creatingUnsigned, setCreatingUnsigned] = useState(false);
  /** When the vault takes the next attempt (on `monotonicMs`, never the wall clock), as on the lock screen; null: now. */
  const [retryAt, setRetryAt] = useState<number | null>(null);
  const [, tick] = useState(0);
  useEffect(() => {
    if (retryAt === null) return;
    const t = window.setInterval(() => (monotonicMs() >= retryAt ? setRetryAt(null) : tick((n) => n + 1)), 250);
    return () => window.clearInterval(t);
  }, [retryAt]);
  // A PIN's wait (the lock screen's, another sheet's) shows on the pad before the next attempt.
  const pinWaitUntil = usePinWaitUntil();
  const { rechecking, recheck } = usePinRecheck();
  const reportedWait = useRef(false);
  useEffect(() => {
    if (pinWallet && pinWaitUntil !== null) {
      reportedWait.current = true;
      setRetryAt(pinWaitUntil);
    } else if (reportedWait.current) {
      // The phone reports the wait over: the pad takes the PIN again.
      reportedWait.current = false;
      setRetryAt(null);
    }
  }, [pinWallet, pinWaitUntil]);
  // A wait left by earlier attempts (a cancelled sheet, the lock screen) holds Send from the start:
  // Send waits for this read, and stays off if it fails (Sol r2).
  const [waitKnown, setWaitKnown] = useState(false);
  useEffect(() => {
    let live = true;
    b.lockStatus().then(
      ({ retryAfterSecs: secs }) => {
        if (!live) return;
        if (secs) setRetryAt((at) => at ?? monotonicMs() + secs * 1000);
        setWaitKnown(true);
      },
      (e) => {
        if (live) setError({ read: () => failureText(e, chain, amountUnit) });
      },
    );
    return () => {
      live = false;
    };
  }, [b, chain, amountUnit]);
  const waitSecs = retryAt === null ? 0 : Math.max(1, Math.ceil((retryAt - monotonicMs()) / 1000));
  const fieldId = useId();
  const unit = shown.name;
  // Each amount's value at the current price (MP-01): beside the DASH, which is what is sent.
  const fiat = useFiat();
  const discreet = useUi((s) => s.discreet);
  const value = (duffs: number, testId: string) => <FiatLine fiat={fiat} duffs={duffs} hidden={discreet} className="confirm-fiat" testId={testId} />;
  const { recipient, more, estimate, changeAddress, total } = confirmed;
  // A payment to several: each recipient's row with what it receives (`receivedAmounts`).
  const many = !isContact(recipient) && more.length > 0 ? [recipient, ...more] : null;
  const received = many ? receivedAmounts(many, estimate.totalSent) : null;
  const payer = many ? many.findIndex(subtractsFee) : -1;
  // What the fee took from that recipient's entered amount: nothing when a dust rest paid it.
  const deducted = many && received && payer >= 0 ? many[payer].amount - received[payer] : 0;
  const subtracting = payer >= 0 && deducted > 0 ? many![payer] : null;
  /** Whose amount the fee came out of, where the estimate took it out itself. */
  const lessFee = (estimate as FundedEstimate).feeFrom;
  // The fee against what the payee gets (after a subtract-fee share; the change is not in it).
  const feeWarn = payFeeWarning(estimate.fee, estimate.totalSent);
  const mixed = mixedSendNotes(coins.coins, estimate, feeWarn !== null);
  const FeeWarning = compact ? "span" : "p";
  const feeWarning = feeWarn && (
    <FeeWarning className="fee-warning" role="alert" data-testid="pay-confirm-fee-warning">
      {feeWarningText(feeWarn)}
    </FeeWarning>
  );
  const toast = useActionToast(walletId);
  const direct = useMemo(() => draft.direct?.(estimate) ?? null, [draft, estimate]);
  const normal = coins.coins !== "mixed" && direct === null;
  const mixing = useQuery({ queryKey: keys.coinjoinStatus(walletId), queryFn: () => b.coinjoinStatus(walletId), retry: false, enabled: normal });
  const utxos = useUtxos(walletId, normal);
  const unmixed = normal && paysWithUnmixed(coins, utxos.data, mixing.data, estimate);
  // A normal payment that spends fully mixed coins (the engine's estimate says so), picked automatically or by
  // hand: one line beside the incoming-payment one, so the review never says less than what is signed; the
  // unmixed note keeps its advice. A fully mixed payment says so in its source.
  const fullyMixed = normal && estimate.spendsFullyMixed;

  // A failed read of the policy counts as "on" (U-03 D3). With the signing window, an unread
  // window also asks: the prompt waits until that read settles. A sheet that sends nothing
  // (unsigned, watch-only) asks for nothing.
  const windowNeeded = policy.data === false;
  const acceptQuote = useQuery({
    queryKey: ["pay", "accept-grant", walletId, contact?.identity] as const,
    queryFn: () => b.grantRequest(walletId, contact!.identity, { kind: "acceptRequest" }),
    enabled: Boolean(contact?.acceptsToo && contact.identity),
    retry: false,
  });
  const policyKnown =
    !deviceUnknown && !policy.isPending && (!windowNeeded || quick.isSuccess || quick.isError) && (!contact?.acceptsToo || acceptQuote.isSuccess || acceptQuote.isError);
  // Accept and pay also spends the quoted platform value. Until that quote is known, ask.
  // Dash still on its way pays this one: nothing sees it land while the sync is not running.
  const { held: syncHeld, text: syncHold } = usePaymentSyncHold(walletId, funding !== null);
  // The payment's own part of the total: the move's cost is the other balance's, under the move's grant.
  const payTotal = total - (funding?.cost ?? 0);
  const coveredAmount = direct ? acceptAndPayValue(0, direct.grant) : funding?.grant ? acceptAndPayValue(payTotal, funding.grant) : !contact?.acceptsToo ? total : acceptQuote.isSuccess ? acceptAndPayValue(total, acceptQuote.data) : Number.MAX_SAFE_INTEGER;
  const cover = quick.isSuccess
    ? { open: quick.data.signingWindowOpen, limitDuffs: quick.data.signingWindowRemainingDuffs ?? 0, amount: coveredAmount }
    : null;
  const prompt = !actions.credential ? "none" : askAnyway ? "passphrase" : credentialPrompt(lock.data, policy.isSuccess ? policy.data : undefined, windowNeeded ? cover : null);
  const device = useDeviceApproval(prompt !== "passphrase" || !policyKnown ? null
    : direct ? [{ kind: "platformOp", ...direct.grant }]
    : funding?.grant ? [{ kind: "platformOp", ...funding.grant }, { kind: "spend", maxDuffs: payTotal }]
    : !contact?.acceptsToo ? [{ kind: "spend", maxDuffs: payTotal }]
    : acceptQuote.isSuccess ? [
      { kind: "platformOp", maxDuffs: acceptQuote.data.maxDuffs, maxCredits: acceptQuote.data.maxCredits },
      { kind: "spend", maxDuffs: total },
    ] : null);
  // The policy loads after the sheet opened: once it asks for nothing, Cancel takes the focus,
  // so Return does not send (U-03 D4). The passphrase field focuses itself when it appears.
  const cancel = useRef<HTMLButtonElement>(null);
  // While Details covers the review the focus stays there, and goes where it was due once Details closes.
  const due = useRef<{ current: HTMLElement | null } | null>(null);
  const focusReview = (to: { current: HTMLElement | null }) => {
    if (detailsOpen) due.current = to;
    else to.current?.focus();
  };
  useEffect(() => {
    if (detailsOpen) return;
    due.current?.current?.focus();
    due.current = null;
  }, [detailsOpen]);
  useEffect(() => {
    if (policyKnown && prompt === "none") focusReview(cancel);
  }, [policyKnown, prompt]);
  const unsignedButton = useRef<HTMLButtonElement>(null);
  const unsignedFailed = useRef(false);
  // The field was disabled while `authorize` ran: after a refusal, focus goes back to it.
  const field = useRef<HTMLInputElement>(null);
  const emptied = useEmptied(passphrase, field);
  useEffect(() => {
    if (!busy && error && !unsignedFailed.current) focusReview(field);
  }, [busy, error]);
  const fieldShown = policyKnown && prompt === "passphrase" && !deviceLock && !(hardware && busy);
  useEffect(() => {
    if (fieldShown && detailsOpen && !host.info.mobile) focusReview(field);
  }, [fieldShown]);
  const form = useRef<HTMLFormElement>(null);
  const dialog = () => form.current?.closest<HTMLElement>('[role="dialog"]');
  const holdFocus = () => {
    if (form.current?.contains(document.activeElement)) dialog()?.focus();
  };
  useEffect(() => {
    if (busy || !unsignedFailed.current) return;
    unsignedFailed.current = false;
    const a = document.activeElement;
    if (a === document.body || a === dialog()) unsignedButton.current?.focus();
  }, [busy]);

  const pinPad = pinWallet && !pinGone && prompt === "passphrase" && policyKnown && actions.send && (padAsked || !pinBiometric);
  // A phone's PIN wallet without its biometric will likely be asked for the PIN on the pad: its room
  // is held while the wallet's policy is read, so the sheet opens at the height it keeps (B-19). Not
  // once the policy says payments may go without asking (a signing window may cover this one).
  const padAhead = compact && pinWallet && !pinGone && !pinBiometric && prompt === "passphrase" && !!actions.send && !policyKnown && !(policy.isSuccess && policy.data === false);
  // A phone's PIN wallet with its biometric sends with that prompt: while the policy is read the review is already
  // drawn as it then stays, Send in its place (not yet pressable, its spinner showing the reading) with no line under
  // it, the reading also said out of sight, so the sheet keeps one height from opening to the prompt (B-19).
  const promptAhead = compact && pinWallet && !pinGone && pinBiometric && !!actions.send && (!policyKnown || !waitKnown);
  // A short phone at a large text size: the review is taller than its sheet (#2436). While the pad shows, the review's
  // facts stay on screen above it, the card stuck at the top of the sheet's body with what lies between it and the pad
  // scrolling under it. Where the card (who is paid, the fee, Total) and the whole pad fit, the pad is scrolled whole
  // into view at once, the headline amount (which Total states) scrolled away, and the edge things scroll under stops
  // between two blocks or rows, never across one, the room that takes added under the pad. Where they miss it by a
  // little, the card's rows stand closer. Where they still do not (three people paid or more on a short phone), the
  // review opens at its top as it would without the pad: every payee is read on the way down, and the fee and Total
  // stay pinned while they scroll away, down to the whole pad. Where those and the pad do not fit either (the
  // narrowest phone, the largest text), Total alone stays. With digits of the PIN already in, it stays at the pad.
  // Which of the two is decided before the pad's first frame, and again only when the screen changes size. Fitted
  // before the pad's first frame, again when what lies above the pad changes size (a note arriving), and while the
  // sheet settles (the form's keypad going): checked each frame, and on a timer in case frames stall, until three
  // quarters of a second pass with nothing changed. Nothing runs at rest.
  const credential = useRef<HTMLDivElement>(null);
  const pinDigits = useRef(0);
  const padShown = compact && (padAhead || pinPad);
  // Why it can't be sent yet, said on a phone where its PIN pad will be: nothing above the pad is sure to be in view.
  const padHeld = compact && pinPad && syncHold !== null && !busy;
  useLayoutEffect(() => {
    const block = credential.current;
    const body = block?.closest<HTMLElement>(".sheet-body");
    const form = block?.parentElement;
    if (!padShown || !block || !body || !form) return;
    const facts = form.querySelector<HTMLElement>(':scope > [data-testid="pay-confirm-facts"]');
    const sized = () => `${body.clientWidth} ${body.clientHeight} ${body.scrollHeight}`;
    let fitted = "";
    let whole: boolean | null = null;
    // The scroll the fit left the pad at (none where the review opens at its top), held until the user scrolls.
    let left = -1;
    let userScrolls = false;
    const fit = () => {
      // Measured as laid out: no room added under the pad, the facts not stuck (a stuck card reports where it sticks).
      block.style.paddingBottom = "";
      form.removeAttribute("data-facts-pinned");
      const style = getComputedStyle(body);
      const edge = body.getBoundingClientRect();
      const top = (el: Element) => el.getBoundingClientRect().top - edge.top + body.scrollTop - parseFloat(style.paddingTop);
      const gap = parseFloat(getComputedStyle(form).rowGap) || 0;
      const factsTop = facts ? top(facts) : 0;
      if (facts) {
        // Measured against the room the body has once the form's keypad is gone: from its top where it is laid out
        // (not where the sheet's slide has it yet) to the screen's foot.
        let laidOut = 0;
        for (let el: HTMLElement | null = body; el; el = el.offsetParent as HTMLElement | null) laidOut += el.offsetTop;
        const deciding = whole === null;
        const room = window.innerHeight - laidOut;
        const under = gap + block.offsetHeight + parseFloat(style.paddingBottom);
        const together = () => facts.offsetHeight + under;
        if (whole === null) {
          const fits = () => together() <= room;
          form.removeAttribute("data-facts-close");
          whole = fits();
          if (!whole) {
            form.toggleAttribute("data-facts-close", true);
            whole = fits();
            if (!whole) form.removeAttribute("data-facts-close");
          }
        }
        // Pinned whole only while the body has room for it and the pad now (the form's keypad may still be going).
        form.toggleAttribute("data-facts-pinned", !whole || together() <= body.clientHeight);
        const rows = ["pay-confirm-fee", "pay-confirm-total"].map((id) => facts.querySelector<HTMLElement>(`[data-testid="${id}"]`)).filter((row) => row !== null);
        const from = rows.find((row) => facts.offsetHeight - row.offsetTop + under <= room) ?? rows.at(-1);
        form.style.setProperty("--facts-pinned-top", whole || !from ? "0px" : `${-from.offsetTop}px`);
        if (!whole) {
          if (deciding && pinDigits.current > 0) body.scrollTop = body.scrollHeight;
          else if (left > 0 && !userScrolls) body.scrollTop = 0;
          left = -1;
          fitted = sized();
          return;
        }
      }
      const pinned = facts !== null && form.hasAttribute("data-facts-pinned");
      const need = body.scrollTop + block.getBoundingClientRect().bottom + parseFloat(style.paddingBottom) - edge.bottom;
      if (need <= 0.5) {
        body.scrollTop = 0;
      } else {
        const blocks = [...form.children].filter((el) => el !== block && el.getBoundingClientRect().height > 0);
        const under = pinned && facts ? facts.offsetHeight + gap : 0;
        const total = form.querySelector('[data-testid="pay-confirm-total"]');
        const stops = pinned && facts
          ? // Pinned: a block after the facts (or the pad) lands right under them; or the facts at the top.
            [factsTop, ...[...blocks, block].filter((el) => facts.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING).map((el) => top(el) - under)]
          : // Not pinned: the top edge between two blocks or rows, Total still whole.
            [...blocks, ...form.querySelectorAll(".detail-list > .detail-row")].map(top).filter((at) => total === null || at <= top(total));
        const stop = stops.sort((x, y) => x - y).find((at) => at >= need);
        const room = stop === undefined ? 0 : stop - need;
        if (room > 0) block.style.paddingBottom = `${room}px`;
        // A scroll is whole pixels: WebKit cuts the rest off, and what should have gone under the facts would show.
        body.scrollTop = Math.round(need + room);
        // A sheet the room made taller rather than longer: the stop is out of reach (a scroll is whole pixels), so
        // the pad alone is scrolled in.
        if (body.scrollTop < need + room - 1) {
          block.style.paddingBottom = "";
          body.scrollTop = need;
        }
      }
      left = body.scrollTop;
      fitted = sized();
    };
    // While the sheet settles, something other than the user moving the body's scroll (a focus placed at the top of
    // the sheet as it opens): the pad is fitted again. Never once the user touches, clicks, wheels or types in the
    // body, and never where the review opens at its top.
    const moved = () => !userScrolls && left >= 0 && Math.abs(body.scrollTop - left) > 0.5;
    fit();
    let frame = 0;
    let timer = 0;
    let calmSince = 0;
    const check = () => {
      if (sized() !== fitted || moved()) {
        fit();
        calmSince = performance.now();
      }
      if (performance.now() - calmSince > 750) {
        cancelAnimationFrame(frame);
        window.clearInterval(timer);
        frame = 0;
        timer = 0;
      }
    };
    const loop = () => {
      check();
      if (frame !== 0) frame = requestAnimationFrame(loop);
    };
    const wake = () => {
      calmSince = performance.now();
      if (timer !== 0) return;
      timer = window.setInterval(check, 100);
      frame = requestAnimationFrame(loop);
    };
    wake();
    // The screen changing size (a rotation, a split screen): whether the card and the pad fit is decided again,
    // before the new size is painted (the scrim covers the screen, so it is resized with it and by nothing the fit
    // does). Only then: the sheet settling and what lies above the pad changing size keep the decision.
    let viewport = `${window.innerWidth} ${window.innerHeight}`;
    // The window can tell its new size before the page is laid out for it: decided once more when the scrim has it.
    let ahead = false;
    const decide = () => {
      whole = null;
      fit();
    };
    const resized = () => {
      const now = `${window.innerWidth} ${window.innerHeight}`;
      if (now !== viewport) {
        viewport = now;
        ahead = true;
        decide();
      }
      wake();
    };
    const laid = () => {
      if (ahead) {
        ahead = false;
        decide();
      }
      resized();
    };
    window.addEventListener("resize", resized);
    const userScroll = () => {
      userScrolls = true;
    };
    const scrolled = () => {
      if (timer === 0 || !moved()) return;
      fit();
      wake();
    };
    const intents = ["pointerdown", "touchstart", "wheel", "keydown"] as const;
    for (const type of intents) body.addEventListener(type, userScroll, { passive: true });
    body.addEventListener("scroll", scrolled, { passive: true });
    const screen = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(laid);
    const scrim = body.closest(".sheet-scrim");
    if (scrim) screen?.observe(scrim);
    // What lies above the pad changing size (a note arriving): fitted again, then watched while it settles. The
    // fit writes only the body's scroll and the pad's own padding, never a size these report.
    const above = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => {
      fit();
      wake();
    });
    for (const el of form.children) if (el !== block) above?.observe(el);
    return () => {
      cancelAnimationFrame(frame);
      window.clearInterval(timer);
      above?.disconnect();
      screen?.disconnect();
      window.removeEventListener("resize", resized);
      for (const type of intents) body.removeEventListener(type, userScroll);
      body.removeEventListener("scroll", scrolled);
      block.style.paddingBottom = "";
      form.removeAttribute("data-facts-pinned");
      form.removeAttribute("data-facts-close");
      form.style.removeProperty("--facts-pinned-top");
    };
  }, [padShown]);
  const aheadEntry = usePinEntry({ length: pinLength, disabled: true, active: false, onComplete: async () => false });
  const busyText = creatingUnsigned ? t("pay.confirm.creatingUnsigned") : checkingContact ? t("pay.confirm.checkingContact") : t("pay.confirm.sending");
  const statusText = sending ? t(`pay.confirm.steps.${sending.at}`) : busyText;
  const pinBlocked = busy || syncHeld || !opened || retryAt !== null || !waitKnown || requestExpired || shortfall !== null || rechecking;
  // Total must have been on screen before hardware-keyboard PIN digits are accepted (#2486).
  const seenTotal = useRef(false);
  useEffect(() => {
    if (!pinPad) {
      seenTotal.current = false;
      return;
    }
    const check = () => {
      const total = form.current?.querySelector<HTMLElement>('[data-testid="pay-confirm-total"]') ?? null;
      if (elementOnScreen(total)) seenTotal.current = true;
    };
    check();
    const scroller = form.current?.closest<HTMLElement>(".sheet-body");
    scroller?.addEventListener("scroll", check, { passive: true });
    return () => scroller?.removeEventListener("scroll", check);
  }, [pinPad]);
  const pinEntry = usePinEntry({
    length: pinLength,
    disabled: !pinPad || pinBlocked,
    active: pinPad,
    beforeKey: (pad) => {
      const total = form.current?.querySelector<HTMLElement>('[data-testid="pay-confirm-total"]') ?? null;
      if (total && elementOnScreen(total)) seenTotal.current = true;
      if (total && !seenTotal.current) {
        total.scrollIntoView?.({ block: "center" });
        return false;
      }
      if (!padOnScreen(pad)) {
        pad.scrollIntoView?.({ block: "nearest" });
        return false;
      }
      return true;
    },
    onComplete: async (pin) => {
      pinSecret.current = pinCredential(pin);
      pinRefused.current = false;
      try {
        await send();
      } finally {
        pinSecret.current = null;
      }
      return !pinRefused.current;
    },
  });
  pinDigits.current = pinEntry.count;
  // The last digit sends: it waits as Send does. The digits before it stay, and take no wait.
  const padEntry = countdown > 0 && pinEntry.count === pinLength - 1 ? { ...pinEntry, press: () => undefined } : pinEntry;
  // Digits typed for a payee the review names otherwise now are typed again; a username that is only
  // confirmed keeps them.
  const typedFor = useRef(contact);
  const { reset: retype, busy: checking } = pinEntry;
  useLayoutEffect(() => {
    const before = typedFor.current;
    typedFor.current = contact;
    if (before && contact && !checking && !reviewStands(before.payee, contact)) retype();
  }, [contact, checking, retype]);
  const biometricKey = useBiometricKey(() => {
    pinSecret.current = null;
    void send();
  });
  // Set before the first await, so a second Send in the same frame (before `busy` renders) does
  // not run the accept, which cannot be undone, twice.
  const inFlight = useRef(false);
  const send = async (withDevice = false) => {
    if (inFlight.current || !actions.send || busy || syncHeld || shortfall !== null || !policyKnown || !waitKnown || retryAt !== null || (pinSecret.current === null ? countdown > 0 : !opened)) return;
    if (withDevice && (!device || requestExpired)) return;
    if (!withDevice && prompt === "passphrase" && !deviceLock && passphrase === "") {
      setError(t("pay.confirm.needPassphrase"));
      return;
    }
    inFlight.current = true;
    let attempt: PayAttempt | null = null;
    let release: (() => void) | undefined;
    try {
      attempt = onSend({ amount: estimate.totalSent, fee: estimate.fee });
      if (attempt) {
        release = draft.own?.();
        if (hardware) {
          payment.current = watchPayment(walletId);
          if (payment.current.signal.aborted) {
            setError(t("pay.error.cancelled"));
            return attempt.release();
          }
          setStage("preparing");
        }
        await sendOnce(attempt, withDevice, payment.current?.signal);
      }
    } finally {
      payment.current?.dispose();
      payment.current = null;
      setStage(null);
      inFlight.current = false;
      attempt?.finish?.();
      release?.();
    }
  };
  const measureRoom = () => {
    const block = compact ? credential.current : credential.current?.closest<HTMLElement>(".sheet-foot");
    room.current = { actions: actionsRow.current?.offsetHeight ?? 0, all: contentHeight(block) };
  };
  /** Shows `steps` in the sheet from here on, each as the engine reaches it. */
  const follow = (steps: readonly SendStep[]) => {
    const at = (step: SendStep) => setSending((s) => s && reached(s, step));
    setSending({ steps, at: steps[0] });
    return { ...watchSendSteps(at), at };
  };
  /** Reads anew what stands in this payment's way. */
  const lookAgain = () => {
    void client.invalidateQueries({ queryKey: keys.shieldedAll });
    void client.invalidateQueries({ queryKey: keys.earlierPaymentsOf(walletId) });
    void client.invalidateQueries({ queryKey: keys.abandonedPaymentsOf(walletId) });
    void client.invalidateQueries({ queryKey: keys.sendRoutes(walletId) });
  };
  /** An earlier payment to them is in its way: said, and Review asks of it. */
  const earlierOutcome = (e: unknown): Extract<Outcome, { kind: "failed" }> => {
    lookAgain();
    return { kind: "failed", text: failureText(e, chain, amountUnit), review: true, earlier: { arrived: arrivedAfterAll(e) } };
  };
  /** What a refusal says of this payment: a gift card order's can come after it was paid. */
  const paymentRefused = (e: unknown): Extract<Outcome, { kind: "failed" }> => (receivesChanged(e, confirmed) ? { kind: "failed", text: t("pay.result.changed"), review: true } : giftOrder ? orderNotSentOutcome(e, chain, amountUnit) : notSentOutcome(e, () => failureText(e, chain, amountUnit)));
  const sendOnce = async (attempt: PayAttempt, withDevice: boolean, signal?: AbortSignal) => {
    holdFocus();
    measureRoom();
    setCreatingUnsigned(false);
    setSending(null);
    setBusy(true);
    setError(null);
    const secret = pinWallet ? (pinSecret.current ?? BIOMETRIC_CREDENTIAL) : deviceLock ? DEVICE_CREDENTIAL : passphrase;
    pinSecret.current = null;
    const credential: CredentialSpec = withDevice ? { kind: "quickUnlock" } : prompt === "passphrase" ? { kind: "passphrase", passphrase: secret } : { kind: "unencrypted" };
    setPassphrase("");
    const refused = (e: unknown) => {
      setBusy(false);
      if (!mounted.current) {
        attempt.outcome(paymentRefused(e));
        return;
      }
      const refusal = isAppError(e) ? authRefusal(e) : { kind: "other" as const };
      if (foundKeyLost(e)) {
        // Nothing was authorised: the review stays, and its prompt says what opens the wallet now.
        attempt.release();
        pinRefused.current = true;
        setAskAnyway(true);
        void recheck().then((status) => !saysKeyLost(status) && setError({ read: () => failureText(e, chain, amountUnit) }));
      } else if (withDevice && (hasCode(e, "vault.quick_unlock_unavailable") || hasCode(e, "vault.passphrase_stale"))) {
        attempt.release();
        setAskAnyway(true);
        setError(t(hasCode(e, "vault.passphrase_stale") ? "settings.security.deviceStale" : "settings.security.deviceFailed"));
      } else if (pinWallet && hasCode(e, "app.pin_destroyed")) {
        attempt.release();
        pinRefused.current = true;
        setPinLost(true);
        void recheck();
      } else if (pinWallet && refusal.kind !== "other") {
        // The biometric was cancelled or failed, or the PIN was wrong: the pad takes it from here,
        // with the wait a wrong PIN may have started (the phone's `pinWaitSecs`, read again).
        attempt.release();
        void recheck();
        pinRefused.current = true;
        setAskAnyway(true);
        setPadAsked(true);
        setError(refusal.kind === "wrongPassphrase" && isPinCredential(secret) ? refusal.text || null : null);
        if (refusal.kind === "wrongPassphrase" && refusal.waitSecs > 0) {
          reportedWait.current = false;
          setRetryAt(monotonicMs() + refusal.waitSecs * 1000);
        }
      } else if (refusal.kind === "needsPassphrase") {
        attempt.release();
        setAskAnyway(true);
        setError(deviceLock ? null : t("pay.confirm.needPassphrase"));
      } else if (refusal.kind === "wrongPassphrase") {
        attempt.release();
        setError(refusal.text);
        // The vault refuses every attempt until then: Send waits too (Sol r1).
        if (refusal.waitSecs > 0) setRetryAt(monotonicMs() + refusal.waitSecs * 1000);
      } else attempt.outcome(paymentRefused(e));
    };

    // Accept and pay (DP3-06 D10): the accept runs first, under the lease the prepare takes.
    let grant: AuthGrant | null = null;
    // The move's grant, where another balance funds the payment first.
    let moveGrant: AuthGrant | null = null;
    let authorizedAt = 0;
    let lease: string | null = null;
    // An accept that went through stays so whatever the payment does (E0-04 C8, D12).
    let accepted: string | null = null;
    /** The grant, or the lease, the prepare takes. */
    let authId: string;
    /** The payment the approval names: this one, as the engine holds it now. A Trezor's is the very
     * transaction the device then signs. Only a payment another balance sends whole has none: its approval
     * is capped by its quote. */
    let pays: PaymentTarget | null = null;
    /** What the check before the payment doesn't ask about. */
    let notAsked = [...(spec.acceptEarlier ?? []), ...(spec.spared ?? [])];
    let unsigned: UnsignedPayment | null = null;
    // The name line may change while the review is open, the payee may not.
    if (!reviewNames(spec.recipient, contact)) {
      attempt.outcome({ kind: "failed", text: t("pay.result.changed"), review: true });
      return;
    }
    try {
      if (signal) {
        unsigned = await draft.createUnsigned(spec);
        pays = { kind: "psbt", psbt: unsigned.psbt };
      } else if (!direct) pays = { kind: "draft", draft: await draft.open(spec), receivedDuffs: estimate.totalSent };
      if (contact?.acceptsToo && spec.payee) {
        // Accepting their request can't be undone: only once nothing earlier is in the way of the coins it takes now.
        if (spec.spared?.length) {
          const now: FundedEstimate = await draft.estimate(spec);
          const beside = now.fundedBy ? spec.spared : now.earlier.map((p) => p.txid);
          notAsked = notAsked.filter((txid) => spec.acceptEarlier?.includes(txid) || !beside.includes(txid));
        }
        await b.checkPayee(walletId, spec.payee, notAsked);
      }
    } catch (e) {
      // Nothing was asked for or accepted yet.
      if (refusedForEarlier(e)) return attempt.outcome(earlierOutcome(e));
      if (signal) {
        attempt.release();
        setBusy(false);
        setError(signal.aborted ? t("onboarding.hardware.errors.cancelled") : psbtErrorText(e));
        return;
      }
      const toContact = isContact(spec.recipient);
      attempt.outcome(giftOrder
        ? orderNotSentOutcome(e, chain, amountUnit)
        : notSentOutcome(e, () => failureText(e, chain, amountUnit, toContact, shownSync(b)?.caughtUp !== true), toContact ? contactPrepareNotSent() : undefined));
      return;
    }
    if (contact?.acceptsToo) {
      try {
        lease = await acceptUnderLease(b, {
          walletId,
          identity: contact.identity,
          from: contact.payee.contact,
          spendCap: total,
          pays: pays!,
          credential,
          windowed: credential.kind === "unencrypted" && lock.data?.encrypted === true,
        });
      } catch (e) {
        if (e instanceof AcceptFailed && e.stage === "authorize") return refused(e.cause);
        const missing = e instanceof AcceptFailed && e.stage === "accept" ? identityShortfall(e.cause) : null;
        if (missing !== null && mounted.current) {
          attempt.release();
          setBusy(false);
          setShortfall(missing);
          return;
        }
        const text = acceptFailedText(e instanceof AcceptFailed ? e.cause : e);
        toast({ kind: "accept", contact: contact.payee.contact, ok: false, text }, true);
        attempt.outcome({ kind: "failed", text });
        return;
      }
      authId = lease;
      contact.onAccepted();
      accepted = acceptedText(contact.payee.name);
      // Said where the user is if the sheet's view went meanwhile (DP2-09 D23).
      toast({ kind: "accept", contact: contact.payee.contact, ok: true, text: accepted }, true);
    } else {
      try {
        if (draft.giftOrderId) {
          const recipient = confirmed.recipient;
          if (draft.giftProvider === "ctx") {
            const { order } = await b.ctxGiftCardDetails(walletId, draft.giftOrderId);
            if (order.status !== "unpaid" || order.txid || order.expiresAt * 1000 <= Date.now()
              || !order.invoice || isContact(recipient) || order.invoice.address !== recipient.address
              || order.invoice.duffs !== recipient.amount) {
              attempt.outcome({ kind: "failed", text: t("pay.error.changed") });
              return;
            }
          } else if (draft.giftProvider === "cardsrelay") {
            const { order } = await b.cardsrelayGiftCardDetails(walletId, draft.giftOrderId);
            if (order.status !== "unpaid" || order.txid || order.expiresAt * 1000 <= Date.now()
              || !order.invoice || isContact(recipient) || order.invoice.address !== recipient.address
              || order.invoice.duffs !== recipient.amount) {
              attempt.outcome({ kind: "failed", text: t("pay.error.changed") });
              return;
            }
          } else if (draft.giftProvider === "bitrefill") {
            const { order } = await b.bitrefillGiftCardDetails(walletId, draft.giftOrderId);
            if (order.status !== "unpaid" || order.txid || order.expiresAt * 1000 <= Date.now()
              || !order.invoice || isContact(recipient) || order.invoice.address !== recipient.address
              || order.invoice.duffs !== recipient.amount) {
              attempt.outcome({ kind: "failed", text: t("pay.error.changed") });
              return;
            }
          } else {
            const { order, status } = await b.giftCardDetails(walletId, draft.giftOrderId);
            if (status !== "awaitingPayment" || order.txid || order.expiresAt * 1000 <= Date.now()
              || !order.invoice || isContact(recipient) || order.invoice.address !== recipient.address
              || order.invoice.duffs !== recipient.amount) {
              attempt.outcome({ kind: "failed", text: t("pay.error.changed") });
              return;
            }
          }
        }
        if (swapQuoteRefused(draft, Date.now()) || paymentRequestRefused(draft, Date.now())) {
          attempt.outcome({ kind: "failed", text: t("pay.error.changed") });
          return;
        }
        if (direct) grant = await b.authorize({ kind: "platformOp", ...direct.grant }, walletId, credential);
        else if (funding?.grant) [moveGrant, grant] = await b.authorizeSet([{ kind: "platformOp", ...funding.grant }, { kind: "payment", maxDuffs: payTotal, to: pays! }], walletId, credential);
        else grant = await b.authorize({ kind: "payment", maxDuffs: payTotal, to: pays! }, walletId, credential);
        authId = grant.id;
        authorizedAt = Date.now();
      } catch (e) {
        return refused(e);
      }
    }
    /** Dash moved for a payment that is then not sent: its result says where the Dash is. */
    let moved = "";
    // Two sentences under the "Payment not sent" heading: the refusals that say "not sent" already
    // must not say it twice (Sol r1 #2).
    const notSent = (reason: string | (() => string), error?: string, afterMove = moved !== "") => attempt.outcome({
      kind: "failed",
      get text() {
        const text = typeof reason === "string" ? reason : reason();
        return accepted ? `${accepted} ${text}` : text;
      },
      ...(error && { error }),
      ...(afterMove && { moved: true }),
    });
    const endLease = () => lease !== null && void b.endFlow(lease).catch(() => null);
    const paymentChanged = () => {
      const changed = `${t("pay.result.changed")}${movedNote(null, moved)}`;
      attempt.outcome({ kind: "failed", text: accepted ? `${accepted} ${changed}` : changed, review: true, ...(moved && { moved: true }) });
    };

    const earlierInTheWay = (e: unknown) => {
      const o = earlierOutcome(e);
      attempt.outcome({ ...o, text: `${accepted ? `${accepted} ` : ""}${o.text}${movedNote(e, moved, o.text)}`, ...(moved && { moved: true }) });
    };

    /** The same check of a payment to addresses alone, which another balance helps to pay. */
    const noneAbandoned = async (accepted: string[]) => {
      const to = [spec.recipient, ...spec.more].flatMap((r) => (isContact(r) ? [] : [r.address]));
      const one = (await b.abandonedPayments(walletId, to, null)).find((p) => p.arrived || !accepted.includes(p.txid));
      if (one) throw { code: one.arrived ? SHIELDED_CODES.earlierArrived : one.unread ? SHIELDED_CODES.earlierUnchecked : SHIELDED_CODES.earlierOpen, message: "an abandoned payment stands in the way", data: { kind: "txid", txid: one.txid } } satisfies AppError;
    };

    if (spec.payee || (funding && spec.acceptEarlier)) {
      try {
        if (tip) await verifyTip(b, walletId, tip, isContact(spec.recipient) ? "" : spec.recipient.address);
        // Before anything moves for it: the payment itself is refused for the same, but later.
        if (spec.payee) await b.checkPayee(walletId, spec.payee, notAsked);
        else await noneAbandoned(spec.acceptEarlier ?? []);
      } catch (e) {
        if (grant) void b.revokeGrant(grant.id).catch(() => null);
        if (moveGrant) void b.revokeGrant(moveGrant.id).catch(() => null);
        endLease();
        if (refusedForEarlier(e)) return earlierInTheWay(e);
        if (!(e instanceof TipPending)) {
          if (e instanceof TipChanged) return notSent(t("dashpay.tips.changed"));
          const o = notSentOutcome(e, () => failureText(e, chain, amountUnit));
          return notSent(o.text, o.error);
        }
        // The form reads what is open anew, and asks of it.
        lookAgain();
        return paymentChanged();
      }
    }
    if (signal && unsigned) {
      const made = unsigned;
      if (moveGrant) void b.revokeGrant(moveGrant.id).catch(() => null);
      const result = await sendOnTrezor({
        api: b, walletId, grantId: authId, confirmed, signal,
        create: () => Promise.resolve(made),
        stage: setStage,
        broadcasting: (sent) => {
          setStage(null);
          attempt.broadcasting(sent);
        },
        stopped: (e) => (refusedForEarlier(e) ? earlierOutcome(e) : null),
      });
      if (typeof result === "string") {
        attempt.release();
        setBusy(false);
        setError(result);
      } else attempt.outcome(result);
      return;
    }
    if (direct && grant && !isContact(confirmed.recipient)) {
      const sent = { amount: estimate.totalSent, fee: estimate.fee };
      const steps = follow(DIRECT_STEPS);
      attempt.broadcasting(sent);
      try {
        const { txid } = await direct.send(grant.id, confirmed.recipient, steps.id);
        attempt.outcome({ kind: "sent", txid, ...sent });
      } catch (e) {
        if (hasCode(e, "platform.broadcast_unknown")) attempt.outcome({ kind: "unknown", text: t("pay.error.broadcastUnknown"), retry: false, txid: "", ...sent });
        else {
          const o = orderNotSentOutcome(e, chain, amountUnit, () => direct.said(e));
          notSent(() => o.text, o.error);
        }
      } finally {
        steps.end();
        void b.revokeGrant(grant.id).catch(() => null);
      }
      return;
    }
    // What the signed payment must be: the review's own figures, or, once another balance has funded it,
    // the Dash wallet's estimate of the same payment (`fundedPromise`).
    let promised = confirmed;
    let moveCost = 0;
    if (funding && grant) {
      const waiting = pays?.kind === "draft" ? pays.draft : null;
      const steps = follow(funding.grant ? FUNDED_STEPS : WAITING_STEPS);
      try {
        // From here until it is sent, a phone that loses its Wi-Fi goes on syncing for this payment.
        if (waiting !== null) {
          await b.draftWaits(waiting, true).catch((e: unknown) => {
            throw new PayFundingRefused(syncRefusalText(e) ?? t("pay.sync.unread"));
          });
        }
        const fresh = await funding.run(moveGrant?.id ?? null, steps.id);
        moveCost = fresh.cost;
        moved = funding.moved;
        // They may publish another address by now.
        if (tip) await verifyTip(b, walletId, tip, isContact(spec.recipient) ? "" : spec.recipient.address).catch((e: unknown) => {
          const pending = e instanceof TipPending;
          if (pending) lookAgain();
          throw new PayFundingRefused(`${t(pending ? "pay.result.changed" : "dashpay.tips.changed")} ${funding.moved}`, true);
        });
        const kept = fundedPromise(confirmed, fresh.estimate, funding.cost);
        if (!kept) throw new PayFundingRefused(t("pay.confirm.fundedAgain"));
        promised = kept;
        // The payment's grant may have run out while the Dash moved. The vault gives another with no
        // credential where its own rules let it (its open window, a vault with no passphrase), as for a
        // two-step payment's second step; the secret of this press is not kept for it. Else the payment
        // is confirmed again, from the Dash wallet.
        if (Date.now() - authorizedAt > GRANT_LIFE_MS - GRANT_MARGIN_MS) {
          void b.revokeGrant(grant.id).catch(() => null);
          grant = await b.authorize({ kind: "payment", maxDuffs: payTotal, to: pays! }, walletId, { kind: "unencrypted" }).catch(() => null);
          if (!grant) throw new PayFundingRefused(t("pay.confirm.fundedAgain"));
          authId = grant.id;
        }
        steps.at("send");
      } catch (e) {
        if (waiting !== null) void b.draftWaits(waiting, false).catch(() => null);
        funding.giveUp?.();
        if (grant) void b.revokeGrant(grant.id).catch(() => null);
        if (e instanceof PayFundingRefused) notSent(() => e.text, e.behind, e.moved || moved !== "");
        else {
          const o = paymentRefused(e);
          notSent(() => o.text, o.error);
        }
        return;
      } finally {
        steps.end();
        if (moveGrant) void b.revokeGrant(moveGrant.id).catch(() => null);
      }
    }
    const toContact = isContact(spec.recipient);
    let held;
    setCheckingContact(toContact);
    try {
      held = await draft.prepare(spec, authId);
    } catch (e) {
      if (grant) void b.revokeGrant(grant.id).catch(() => null);
      endLease();
      if (receivesChanged(e, confirmed)) return paymentChanged();
      if (refusedForEarlier(e)) return earlierInTheWay(e);
      // Refused until the contacts are re-checked (H-09): a notice on the form, not a result.
      const syncing = shownSync(b)?.caughtUp !== true;
      const notice = contactsUpdatingNotice(e, toContact, accepted, syncing);
      if (notice && moved === "") attempt.notice(notice);
      else if (notice) notSent(`${notice.text}${movedNote(e, moved, notice.text)}`);
      else {
        // A contact payment's prepare sends nothing whatever failed: a refusal with no words of its own says so.
        const o = giftOrder
          ? orderNotSentOutcome(e, chain, amountUnit)
          : notSentOutcome(e, () => (toContact ? contactRefusal(e, chain, amountUnit, syncing) : failureText(e, chain, amountUnit)), toContact ? contactPrepareNotSent() : undefined);
        notSent(() => `${o.text}${movedNote(e, moved, o.text)}`, o.error);
      }
      return;
    } finally {
      setCheckingContact(false);
    }
    const { draft: d, prepared } = held;
    if (!keepsPromise(promised, prepared.summary)) {
      await draft.abandon(d, prepared.handle);
      endLease();
      return paymentChanged();
    }
    // An accept that went through is said with whatever outcome the payment gets, a retry's too.
    // A funded payment's fee is the signed payment's and what the move before it cost.
    const sent = { amount: estimate.totalSent, fee: prepared.summary.fee + moveCost, ...(accepted && { note: accepted }), ...(prepared.summary.waitsForIncoming && { waits: true }) };
    attempt.broadcasting(sent);
    try {
      const { txid } = await draft.broadcast(d, prepared.handle);
      const note = draft.sentNote?.(prepared.handle);
      attempt.outcome({ kind: "sent", txid, ...sent, ...note });
    } catch (e) {
      // It looked once more at the last moment, and let the payment go.
      if (refusedForEarlier(e)) return earlierInTheWay(e);
      // "Not sent" only when the engine released it, held it back before its hand-off, or the
      // window locked before it was asked (then it is abandoned here); nothing else is abandoned
      // after a broadcast.
      const never = refusedWhileLocked(e);
      const invoiceRefused = invoice && (hasCode(e, "invalid_argument") || requestErrorText(e) !== null);
      const o = invoiceRefused ? paymentRefused(e) : never ? notSentOutcome(e) : broadcastFailure(e, chain, { txid: prepared.summary.txid, draft: d, prepared: prepared.handle, ...sent }, true, amountUnit, toContact);
      if (o.kind === "failed") {
        const engineHolds = toContact || never || invoiceRefused || hasCode(e, UNRECORDED);
        await settleNotSent(engineHolds ? () => draft.abandon(d, prepared.handle) : null, () => notSent(() => `${o.text}${movedNote(e, moved, o.text)}`, o.error));
      } else attempt.outcome(accepted && o.kind === "unknown" ? { ...o, text: `${accepted} ${o.text}` } : o);
    } finally {
      // The lease ends with the first broadcast (dwcli's point): a retry needs none.
      endLease();
    }
  };

  const mounted = useRef(true);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      payment.current?.cancel();
    };
  }, []);

  // A PSBT that arrives after the sheet went (another page, another wallet) is dropped: it neither
  // reaches the clipboard nor opens Tools.
  const createUnsigned = async () => {
    if (busy) return;
    holdFocus();
    setCreatingUnsigned(true);
    setBusy(true);
    setError(null);
    let psbt: string;
    try {
      if (tip) await verifyTip(b, walletId, tip, isContact(spec.recipient) ? "" : spec.recipient.address).catch((e: unknown) => Promise.reject(e instanceof TipPending ? e : new TipChanged()));
      if (!mounted.current) return;
      psbt = (await draft.createUnsigned(spec)).psbt;
    } catch (e) {
      if (!mounted.current) return;
      if (refusedForEarlier(e)) return onOutcome(earlierOutcome(e));
      if (e instanceof TipPending) {
        lookAgain();
        return onOutcome({ kind: "failed", text: t("pay.result.changed"), review: true });
      }
      unsignedFailed.current = true;
      setBusy(false);
      setError(e instanceof TipChanged ? t("dashpay.tips.changed") : { read: () => failureText(e, chain) });
      return;
    }
    // The engine planned again: the PSBT leaves the sheet only if it is the payment shown, and one
    // that cannot be checked is not shown to be (D37).
    const analysis = await b.analyzePsbt(walletId, psbt).catch(() => null);
    if (!mounted.current) return;
    if (analysis === null || !unsignedKeepsPromise(confirmed, analysis)) {
      // One that cannot be checked would be refused again: no Review again for it.
      onOutcome(analysis === null ? { kind: "failed", text: t("pay.error.changed") } : { kind: "failed", text: t("pay.result.changed"), review: true });
      return;
    }
    const copied = await navigator.clipboard.writeText(psbt).then(
      () => true,
      () => false,
    );
    if (!mounted.current) return;
    navigate("tools", { toolsTab: "psbt", psbtPrefill: { psbt, copied } });
  };

  const feeRow = (
    <DetailRow label={spec.fee.kind === "recommended" ? t("pay.confirm.feeTarget") : t("pay.confirm.feeRate")} testId="pay-confirm-fee-mode">
      {spec.fee.kind === "recommended"
        ? targetTitle(spec.fee.targetBlocks)
        : t("pay.confirm.feeRateValue", { rate: exact(spec.fee.duffsPerKb, false), unit: network.unitName })}
    </DetailRow>
  );
  // A window shows the fee and the coins with the other facts only where the user chose them.
  const feeShown = !compact && (spec.fee.kind !== "recommended" || spec.fee.targetBlocks !== DEFAULT_TARGET_BLOCKS);
  const payers = draft.paidParts?.(estimate);
  const usingShown = payers !== undefined || (!compact && (coins.coins !== "any" || draft.paidFrom !== undefined));
  const waitsForMoved = (estimate as FundedEstimate).fundedBy?.waits === true;
  const usingRow = (
    <DetailRow label={t(payers ? "pay.route.confirm.from" : "pay.confirm.usingLabel")} testId="pay-confirm-using">
      {payers ? payers.map(({ source, label, duffs }) => (
        <span key={source} className="confirm-payer" data-testid={`pay-confirm-from-${source}`}>
          {label}
          {duffs !== null && <> <span className="confirm-fiat"><AmountText text={shown.exact(duffs)} unitName={unit} glyph={false} /></span></>}
        </span>
      )) : (draft.paidFrom?.(estimate) ?? coinsText(coins))}
      {waitsForMoved && usingShown && <span className="confirm-fiat" data-testid="pay-confirm-using-waits">{t("pay.confirm.usingWaits")}</span>}
    </DetailRow>
  );
  const offersUnsigned = canCreateUnsigned && !hardware;
  const unsignedInActions = offersUnsigned && (actions.unsignedFirst || walletUnknown);
  const unsignedInDetails = offersUnsigned && !unsignedInActions && !compact;

  return (
    <Sheet title={actions.unsignedFirst ? t("pay.confirm.titleUnsigned") : t("pay.confirm.title")} width="small" testId="pay-confirm" returnFocus={returnFocus} closable={!busy || inFlight.current} onClose={close}>
      <form
        ref={form}
        className="confirm"
        onSubmit={(e) => {
          e.preventDefault();
          if (actions.send) void send();
        }}
      >
        <div className="confirm-summary" data-testid="pay-confirm-amount">
          <AmountText className="confirm-amount" text={shown.exact(estimate.totalSent)} unitName={unit} glyphFactor={0.8} />
          {value(estimate.totalSent, "pay-confirm-fiat")}
          {watchOnlyNote === null && (contact?.acceptsToo || hardware || actions.unsignedFirst) && (
            <p className={`confirm-question${contact?.acceptsToo ? " is-accept" : ""}`}>
              {contact?.acceptsToo
                ? (
                  <KeepsRoom other={contact.other && t("pay.confirm.acceptQuestion", { name: contact.other.name })}>
                    {t.rich("pay.confirm.acceptQuestion", { name: <span className="verbatim">{contact.payee.name}</span> })}
                  </KeepsRoom>
                )
                : hardware ? t("pay.confirm.trezor.review")
                : t("pay.confirm.unsignedQuestion")}
            </p>
          )}
        </div>
        <dl className={`detail-list card-l1${waitsForMoved && usingShown ? " confirm-facts-close" : ""}`} data-testid="pay-confirm-facts">
          {request && <RequestRows request={request} nowMs={nowMs} />}
          {isContact(recipient) ? (
            <DetailRow label={t("pay.confirm.payTo")} testId="pay-confirm-contact">
              {contact && (
                <span className="pay-payee">
                  <Avatar letters={contact.payee.letters} identity={contact.payee.contact} />
                  <span className="pay-payee-names">
                    <span className="confirm-label verbatim"><KeepsRoom other={contact.other?.name ?? null}><bdi>{contact.payee.name}</bdi></KeepsRoom></span>
                    {contact.payee.sub && <span className="contact-row-username"><KeepsRoom other={contact.other?.sub ?? null}><bdi>{contact.payee.sub}</bdi></KeepsRoom></span>}
                  </span>
                </span>
              )}
            </DetailRow>
          ) : tip ? (
            <DetailRow label={t("pay.confirm.payTo")} testId="pay-confirm-user">
              <span className="confirm-label verbatim">{tipName(tip)}</span>
              <PublicRecipient tip={tip} inRow />
            </DetailRow>
          ) : wallet ? (
            <DetailRow label={t("pay.confirm.payTo")} testId="pay-confirm-wallet">
              <ReviewedWalletPayee wallet={wallet} address={recipient.address} testId="pay-confirm-wallet-address" />
            </DetailRow>
          ) : many && received ? (
            many.map((r, i) => (
              <DetailRow key={r.address} label={i === 0 ? t("pay.confirm.recipients", { count: many.length }) : ""} testId={`pay-confirm-recipient-${i}`}>
                <PayeeLabel label={r.label} linkLabel={i === 0 ? linkLabel : ""} />
                <span className="address-full">{compact ? <AddressLine address={r.address} /> : r.address}</span>
                <AmountText text={shown.exact(received[i])} unitName={unit} glyph={false} />
              </DetailRow>
            ))
          ) : (
            <DetailRow label={t("pay.confirm.payTo")} testId="pay-confirm-address">
              <PayeeLabel label={recipient.label} linkLabel={linkLabel} />
              <span className="address-full">{compact ? <AddressLine address={recipient.address} /> : recipient.address}</span>
            </DetailRow>
          )}
          {contact?.acceptsToo && watchOnlyNote === null && (
            <DetailRow label={t("pay.confirm.contactRequest")} testId="pay-confirm-accept">
              {t("pay.confirm.acceptedWith")}
            </DetailRow>
          )}
          {isContact(recipient) && recipient.note && <DetailRow label={t("pay.confirm.note")}>{recipient.note}</DetailRow>}
          {!isContact(recipient) && wallet && recipient.message && <DetailRow label={t("pay.confirm.note")}>{recipient.message}</DetailRow>}
          {/* Money leaving the wallet: the exact fee and total in DASH, fiat beside them (a phone too). */}
          {buys && <DetailRow label={buys.label} testId="pay-confirm-buys">{buys.value}</DetailRow>}
          <DetailRow label={t("pay.confirm.networkFee")} testId="pay-confirm-fee">
            <AmountText text={shown.exact(estimate.fee)} unitName={unit} glyph={false} />
            {value(estimate.fee, "pay-confirm-fee-fiat")}
            {/* On a phone the PIN pad covers what follows the list, so it is said where the fee is. */}
            {compact && feeWarning}
          </DetailRow>
          {feeShown && feeRow}
          {usingShown && usingRow}
          {changeAddress !== null && (
            <DetailRow label={t("pay.confirm.changeTo")} testId="pay-confirm-change">
              <span className="address-full">{compact ? <AddressLine address={changeAddress} /> : changeAddress}</span>
              <AmountText text={shown.exact(estimate.change ?? 0)} unitName={unit} glyph={false} />
            </DetailRow>
          )}
          {/* The Total is what the PIN binds, unless accepting a contact request asks for a Platform grant too: then it is shown unmarked. */}
          <DetailRow label={t("pay.confirm.total")} testId="pay-confirm-total" className={contact?.acceptsToo ? "review-summary-sum" : "review-summary-total"}>
            <AmountText text={shown.exact(total)} unitName={unit} glyph={false} />
            {value(total, "pay-confirm-total-fiat")}
          </DetailRow>
        </dl>
        {request && requestUnconfirmed(request) && (
          <p className="fee-warning" data-testid="pay-confirm-request-unverified">
            {t("pay.request.unverifiedNote", { host: request.requestHost })}
          </p>
        )}
        {requestExpired && (
          <p className="form-problem" role="alert" data-testid="pay-confirm-request-expired">
            {t("pay.request.expired")}
          </p>
        )}
        {!compact && feeWarning}
        {/* Known when the review opens: said before the user authorises it, as the result says after. */}
        {estimate.waitsForIncoming && (
          <p className="fee-warning" data-testid="pay-confirm-waits">
            {t("pay.result.waits")}
          </p>
        )}
        {/* In a window's Using row where it has one: a note of its own would scroll the amount out of a full review. */}
        {waitsForMoved && !usingShown && (
          <p className="fee-warning" data-testid="pay-confirm-waits-moved">
            {t("pay.confirm.waitsForMoved")}
          </p>
        )}
        {fullyMixed && (
          <p className="fee-warning" data-testid="pay-confirm-fully-mixed">
            {t("pay.confirm.fullyMixed")}
          </p>
        )}
        {direct === null && (!feeShown || !usingShown || unsignedInDetails) && (
          // The confirm keeps to To, the fee and the total: how the fee was set, which coins pay and a
          // window's Create unsigned open as their own sheet, Details, moving nothing on the confirm.
          // A payment another balance sends whole has no fee target and picks no coins.
          <DetailsSheet label={t("pay.confirm.details")} testId="pay-confirm-details" className={compact ? undefined : "card-l1"} onOpenChange={onDetails}>
            {(!feeShown || !usingShown) && (
              <dl className="detail-list card-l1" data-testid="pay-confirm-more-facts">
                {!feeShown && feeRow}
                {!usingShown && usingRow}
              </dl>
            )}
            {unsignedInDetails && <UnsignedInDetails disabled={busy} onCreate={() => void createUnsigned()} />}
          </DetailsSheet>
        )}
        {many
          ? (subtracting || lessFee !== undefined) && (
              <p className="placeholder-note" data-testid="pay-confirm-subtract-many">
                {t.rich("pay.confirm.subtractNoteMany", {
                  amount: `${shown.exact(subtracting ? deducted : (estimate as FundedEstimate).lessBy ?? estimate.fee)} ${unit}`,
                  address: <span className="verbatim">{(subtracting ?? many[lessFee!]).address}</span>,
                })}
              </p>
            )
          : (lessFee !== undefined || (subtractsFee(recipient) &&
            // Only when the fee took something: a remainder can pay it all (a fully mixed payment).
            estimate.totalSent < recipient.amount)) && <p className="placeholder-note">{t("pay.confirm.subtractNote")}</p>}
        {mixed && (
          <>
            <p className="placeholder-note" data-testid="pay-confirm-mixed-coins">
              {t("pay.confirm.mixed.coins", { count: mixed.inputCount })}
            </p>
            {mixed.manyCoins && (
              <p className="fee-warning" role="alert" data-testid="pay-confirm-mixed-warning">
                {t("pay.confirm.mixed.manyCoins")}
              </p>
            )}
            {mixed.leftOver !== null &&
              (mixed.largeLeftOver ? (
                <p className="fee-warning" role="alert" data-testid="pay-confirm-mixed-left-over">
                  {t.rich("pay.confirm.mixed.largeLeftOver", { amount: <AmountText text={shown.exact(mixed.leftOver)} unitName={unit} glyph={false} /> })}
                </p>
              ) : (
                <p className="placeholder-note" data-testid="pay-confirm-mixed-change">
                  {t.rich("pay.confirm.mixed.noChange", { amount: <AmountText text={shown.exact(mixed.leftOver)} unitName={unit} glyph={false} /> })}
                </p>
              ))}
          </>
        )}
        {changeAddress !== null && <p className="placeholder-note">{t("pay.confirm.changeNote")}</p>}
        {unmixed && !hardware && (
          <p className="placeholder-note" data-testid="pay-confirm-unmixed">
            {t(fullyMixed ? "pay.confirm.unmixedSome" : "pay.confirm.unmixed")}
          </p>
        )}
        <PinnedFoot>
        {syncHold !== null && !busy && !padHeld && (
          <p id={`${fieldId}-sync`} className="placeholder-note" role="status" data-testid="pay-sync-hold">
            {syncHold}
          </p>
        )}
        {/* How the payment is authorised, as one block (a phone draws it apart from the facts). */}
        <div ref={credential} className="confirm-credential" data-testid="pay-confirm-credential">
        {sending ? <SendingSteps progress={sending} room={room.current.all} /> : <>
        {pinGone && prompt === "passphrase" && actions.send && <PinGone testId="pay-confirm-pin" />}
        {padAhead && (
          // The pad's room, held while the policy is read: an unseen pad of the real one's size, and
          // the policy line over it (a screen reader hears only that line).
          <div className="confirm-pad-ahead" data-testid="pay-confirm-pad-ahead">
            <div className="confirm-pad-ahead-room" aria-hidden="true" inert>
              <PinPadView title={t("lock.pin.enter")} testId="pay-confirm-pin-ahead" entry={aheadEntry} disabled />
            </div>
            <LoadingState testId="pay-confirm-policy" text={t("pay.confirm.checkingPolicy")} />
          </div>
        )}
        {padHeld && (
          <div className="confirm-pad-ahead">
            <div className="confirm-pad-ahead-room" aria-hidden="true" inert>
              <PinPadView title={t("lock.pin.enter")} testId="pay-confirm-pin-ahead" entry={aheadEntry} disabled />
            </div>
            <p className="sheet-text confirm-pad-said" role="status" data-testid="pay-sync-hold">
              {syncHold}
            </p>
          </div>
        )}
        {pinPad && !padHeld && (
          <PinPadView
            // Sending, the pad's own heading says so in its place (B-03): nothing is added under it.
            title={busy ? busyText : t("lock.pin.enter")}
            testId="pay-confirm-pin"
            entry={padEntry}
            disabled={pinBlocked}
            biometric={pinBiometric ? biometricKey : null}
            status={error}
            attemptsLeft={unlockStatus?.pinAttemptsLeft}
            waitSecs={retryAt !== null ? waitSecs : null}
            verifying
          />
        )}
        {padAhead ? null : promptAhead ? (
          <VisuallyHidden>
            <span role="status" data-testid={policyKnown ? undefined : "pay-confirm-policy"}>{policyKnown ? t("pay.confirm.checkingNetwork") : t("pay.confirm.checkingPolicy")}</span>
          </VisuallyHidden>
        ) : !policyKnown ? (
          <LoadingState testId="pay-confirm-policy" text={t("pay.confirm.checkingPolicy")} />
        ) : (
          // A device-protected wallet: no field; Send names the phone's prompt it raises.
          fieldShown && (
            <div className="form-field">
              <CaptureGuard />
              <label htmlFor={fieldId}>{t(hardware ? "pay.confirm.trezor.passphrase" : "pay.confirm.passphrase")}</label>
              <input
                ref={emptied}
                id={fieldId}
                type="password"
                data-testid="pay-confirm-passphrase"
                autoComplete="current-password"
                value={passphrase}
                aria-invalid={!!error}
                aria-describedby={[error && `${fieldId}-error`, waitSecs > 0 && `${fieldId}-wait`].filter(Boolean).join(" ") || undefined}
                // Mounted once the policy is known, or when the engine asks for it: focus it then (not on
                // a phone, whose field waits for a tap: iOS takes no keys into a field a script focused).
                autoFocus={!host.info.mobile && !detailsOpen}
                disabled={busy}
                onChange={(e) => setPassphrase(e.target.value)}
              />
              {device && actions.send && (
                <DashButton type="button" variant="tintedBlue" data-testid="pay-confirm-device" arm armKey={detailsClosed} aria-disabled={syncHeld} disabled={busy || syncHold !== null || requestExpired || !waitKnown || retryAt !== null} onClick={() => void send(true)}>
                  {t("settings.security.deviceSend", { provider: device })}
                </DashButton>
              )}
            </div>
          )
        )}
        <p id={`${fieldId}-error`} className="form-problem" role="alert" data-testid="pay-confirm-error" hidden={pinPad || undefined}>
          {pinPad ? null : error}
        </p>
        {/* Outside the alert: a screen reader announces the refusal once, not every second. */}
        {waitSecs > 0 && !pinPad && (
          <p id={`${fieldId}-wait`} className="form-problem" data-testid="pay-confirm-wait">
            {error ? t("pay.confirm.waitAfterError", { secs: String(waitSecs) }) : t("pay.confirm.wait", { secs: String(waitSecs) })}
          </p>
        )}
        </>}
        </div>
        {walletUnknown && !unsigned && (
          <p className="placeholder-note" role="status" data-testid="pay-confirm-wallet-unknown">
            {contact ? t("pay.confirm.walletUnknown") : t("pay.confirm.walletUnknownUnsigned")}
          </p>
        )}
        {!canCreateUnsigned && (
          <span className="sr-only" role="status" data-testid="pay-confirm-watch-only-status">
            {watchOnlyNote}
          </span>
        )}
        {watchOnlyNote !== null && (
          <p className="placeholder-note" aria-hidden="true" data-testid="pay-confirm-watch-only">
            {watchOnlyNote}
          </p>
        )}
        {stage && (
          <div className="sheet-actions sheet-actions-fit">
            <p className="sheet-text" role="status" data-testid="pay-trezor-wait">{t(`pay.confirm.trezor.${stage}`)}</p>
            <DashButton type="button" variant="tintedGray" size="large" data-testid="pay-trezor-cancel" onClick={() => payment.current?.cancel()}>
              {t("common.cancel")}
            </DashButton>
          </div>
        )}
        {/* A phone, while it sends: the actions keep their place and the one at work says so with a
            spinner (B-03); the words are said here for a screen reader, and a PIN step's pad heading
            says them. The window keeps its one status line in place of the actions (DEC-1058), in all their room
            where the payment's steps come next, and then says each step to a screen reader. */}
        {compact ? (
          <VisuallyHidden>
            <span role="status">{busy && !stage ? statusText : ""}</span>
          </VisuallyHidden>
        ) : (
          busy && !stage && <p className={sending ? "sr-only" : "sheet-text"} role="status" style={!sending && (direct || funding) ? { minHeight: room.current.actions } : undefined}>{statusText}</p>
        )}
        <div ref={actionsRow} className="sheet-actions sheet-actions-fit" style={(busy && !compact) || stage ? { display: "none" } : undefined}>
          <DashButton key="cancel" ref={cancel} variant="tintedGray" size="large" data-testid="pay-confirm-cancel" disabled={busy} onClick={close}>
            {t("common.cancel")}
          </DashButton>
          {unsignedInActions && (
            <DashButton
              key="unsigned"
              ref={unsignedButton}
              variant={actions.unsignedFirst ? "filledBlue" : "tintedBlue"}
              size="large"
              data-testid="pay-confirm-unsigned"
              arm
              armKey={detailsClosed}
              busy={creatingUnsigned}
              disabled={busy}
              onClick={() => void createUnsigned()}
            >
              {creatingUnsigned ? t("pay.confirm.creatingUnsigned") : t("pay.confirm.createUnsigned")}
            </DashButton>
          )}
          {/* While the pad's room is held its Send is the pad itself: no button (nor its "checking" line) under it. */}
          {actions.send && !pinPad && !padAhead && !(pinGone && prompt === "passphrase") && (
            <DashButton key="send" type="submit" variant="filledBlue" size="large" data-testid="pay-confirm-send" data-reading={promptAhead ? "" : undefined} busy={(busy && !creatingUnsigned) || promptAhead} data-arming={countdown > 0 && !(busy || syncHold !== null || requestExpired || !policyKnown || !waitKnown || retryAt !== null) ? "" : undefined} aria-disabled={syncHeld} disabled={busy || syncHold !== null || requestExpired || !policyKnown || !waitKnown || retryAt !== null || countdown > 0} whyId={syncHold !== null && !busy ? `${fieldId}-sync` : undefined} why={busy || promptAhead ? null : syncHold !== null ? syncHold : retryAt !== null ? t("pay.confirm.waitMoment") : countdown > 0 ? undefined : t("pay.confirm.checkingNetwork")}>
              {busy && !creatingUnsigned
                ? busyText
                : hardware
                  ? t("pay.confirm.trezor.send")
                : contact?.acceptsToo
                  ? t("pay.confirm.acceptAndPay")
                  : deviceLock && prompt === "passphrase"
                    ? t("lock.device.sendWith", { method })
                    : t("pay.confirm.send")}
            </DashButton>
          )}
        </div>
        </PinnedFoot>
      </form>
      {contact?.acceptsToo && shortfall !== null && (
        <IdentityTopUp
          walletId={walletId}
          identity={contact.identity}
          network={network}
          shortfall={shortfall}
          onClose={(applied) => {
            setShortfall(null);
            if (applied) onCancel();
          }}
        />
      )}
    </Sheet>
  );
}

/** The height of what is in `el`, without its padding, in px. */
function contentHeight(el: HTMLElement | null | undefined): number {
  if (!el) return 0;
  const { paddingTop, paddingBottom } = getComputedStyle(el);
  return Math.max(0, el.clientHeight - parseFloat(paddingTop) - parseFloat(paddingBottom));
}

/** Create unsigned as Details offers it: Details closes first, and the review says how it went. */
function UnsignedInDetails({ disabled, onCreate }: { disabled: boolean; onCreate: () => void }) {
  const t = useT();
  const close = useContext(SheetClose);
  return (
    <div className="sheet-actions">
      <DashButton
        variant="tintedBlue"
        size="large"
        data-testid="pay-confirm-unsigned"
        arm
        disabled={disabled}
        onClick={() => {
          close?.();
          onCreate();
        }}
      >
        {t("pay.confirm.createUnsigned")}
      </DashButton>
    </div>
  );
}

/** A payment request's rows (BIP70): who asks, from where, its message and its expiry. */
export function RequestRows({ request, nowMs }: { request: RequestFacts; nowMs: number }) {
  const t = useT();
  // A phone names who is paid without a status chip (B2-10): the warning line under the rows says the rest.
  const compact = useCompact();
  const { merchant } = request;
  return (
    <>
      <DetailRow label={t("pay.request.merchant")} testId="pay-confirm-request-merchant">
        {merchant.kind === "verified" ? (
          <span className="request-merchant">
            <span className="confirm-label verbatim" data-testid="pay-confirm-request-name">{merchant.name}</span>
            {!compact && <Chip tone="info">{t("pay.request.verified")}</Chip>}
          </span>
        ) : request.provider !== undefined ? (
          <span className="request-merchant">
            <span className="confirm-label verbatim" data-testid="pay-confirm-request-name">{request.provider}</span>
          </span>
        ) : (
          <span className="request-merchant">
            <span className="confirm-label verbatim">{request.requestHost}</span>
            {!compact && <Chip tone="warning">{t("pay.request.unverified")}</Chip>}
          </span>
        )}
      </DetailRow>
      {!requestUnconfirmed(request) && (
        <DetailRow label={t("pay.request.requestedFrom")} testId="pay-confirm-request-host">
          <span className="verbatim">{request.requestHost}</span>
        </DetailRow>
      )}
      {request.memo && (
        <DetailRow label={t("pay.request.memo")} testId="pay-confirm-request-memo">
          <span className="verbatim">{request.memo}</span>
        </DetailRow>
      )}
      <DetailRow label={t("pay.request.expires")} testId="pay-confirm-request-expiry">
        {expiryText(request.expiresAt, nowMs)}
      </DetailRow>
    </>
  );
}
