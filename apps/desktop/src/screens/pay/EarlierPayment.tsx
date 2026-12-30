import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { EarlierPayment, NetworkInfo, PaymentArrival, PendingShield, ShieldedStatus } from "../../api/generated/types";
import { SHIELDED_CODES } from "../../api/pending";
import { keys, openPayments, useBackend, useEarlierPayments, useShieldedStatus } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { focusIsLost, Sheet } from "../../components/sheet";
import { mayStandInTheWay, tipName, type TipRecipient } from "../../dashpay/tips";
import { t as say, useT } from "../../i18n";
import { isCode } from "../../shielded/flow";
import { nameIn, useFinishPayment } from "../UnfinishedTransfersCard";
import { ArrivalSeen } from "./ArrivalSeen";

/** Whether an earlier payment arrived, asked of the user: to `name`, or to an address, and `of` what they get where
 * that is known. */
const askArrived = (t: ReturnType<typeof useT>, name: ReactNode, of: ReactNode): ReactNode => {
  if (name) return of ? t.rich("pay.earlier.ask", { name, amount: of }) : t.rich("pay.earlier.askNoAmount", { name });
  return of ? t.rich("pay.earlier.askAddress", { amount: of }) : t("pay.earlier.askAddressNoAmount");
};

/** The id of what Send says of an earlier payment, which Review waits for. */
export const EARLIER_TEXT = "earlier-text";

/** What the Dash wallet's earlier payments to the person at `to` ask before a new one
 * (`earlierPayments`): `asks`, the first that holds Review; `warns`, those the user is warned of
 * once they choose Review; `looking`, while one that may be in the way is looked at. One that arrived is none of these:
 * the payment itself is refused then, and says so. Only with `noWay`, where this payment can't be reviewed to them, the
 * form says it (`tells`), or that it couldn't look. */
export function useEarlier(walletId: string, to: string | null, tip: TipRecipient | undefined, noWay = false) {
  const status = useShieldedStatus(walletId, false, to !== null).data ?? null;
  const read = useEarlierPayments(walletId, to, tip ? { identity: tip.identity, username: tip.username } : null);
  const all = to === null ? [] : (read.data ?? []);
  const found = all.filter((p) => p.state !== "arrived");
  const arrived = all.find((p) => p.state === "arrived") ?? null;
  const known = to !== null && !!status && mayStandInTheWay(status, to, tip);
  const asked = found.find((p) => p.state !== "warn");
  const looking = (known || noWay) && read.isFetching && !asked && (read.data === undefined || read.isPlaceholderData);
  // A question whose next look failed is not asked again: it may have been answered.
  const unread: EarlierPayment | null = read.isError && (known || asked || noWay) ? { txid: "", duffs: null, state: "unchecked" } : null;
  const asks = unread ?? asked ?? null;
  return {
    to,
    asks,
    warns: asks || looking ? [] : found,
    tells: noWay && !asks && !looking ? arrived : null,
    /** One arrived that they are still to read of. */
    arrived: arrived !== null,
    looking,
    holds: looking || asks !== null,
    /** A look runs that was asked for again: what the last one said stands meanwhile. `at`: when that one ended (ms). */
    again: { run: () => void read.refetch({ cancelRefetch: false }), busy: read.isFetching, at: read.isPlaceholderData ? 0 : Math.max(read.dataUpdatedAt, read.errorUpdatedAt) },
  };
}

export type Earlier = ReturnType<typeof useEarlier>;

/** The answers' buttons, and what giving one came to. `after`: it was kept, or the payment turned out to
 * have arrived (`shown`), `at` which time (ms). */
export function useAnswer(walletId: string, after?: (shown: boolean, at: number) => void) {
  const b = useBackend();
  const client = useQueryClient();
  const [busy, setBusy] = useState<boolean | null>(null);
  const [failed, setFailed] = useState<{ txid: string; says: string } | null>(null);
  const give = async (txid: string, arrived: boolean) => {
    setBusy(arrived);
    setFailed(null);
    const open = () => openPayments(client.getQueryData<ShieldedStatus | null>(keys.shieldedStatus(walletId)));
    let before = "";
    let came: PaymentArrival | null = null;
    let at = 0;
    try {
      came = await b.answerEarlierPayment(walletId, txid, arrived);
      // The next look begins now: one that already runs may not know the answer.
      void client.cancelQueries({ queryKey: keys.earlierPaymentsOf(walletId) });
      before = open();
      at = Date.now();
    } catch (e) {
      setFailed({ txid, says: say(isCode(e, SHIELDED_CODES.earlierOpen) ? "pay.earlier.reviewAgain" : "pay.earlier.unchecked") });
    }
    await client.invalidateQueries({ queryKey: keys.shieldedAll });
    // The status says nothing new, as of a payment it does not list: the look is asked for.
    if (came && open() === before) void client.invalidateQueries({ queryKey: keys.earlierPaymentsOf(walletId) });
    setBusy(null);
    if (came) after?.(came === "shown", at);
  };
  return { give, busy, failed };
}

export function AnswerButtons({ txid, answer, waits = false, focus = false }: {
  txid: string;
  answer: ReturnType<typeof useAnswer>;
  /** It was answered, and what comes next is looked for. */
  waits?: boolean;
  /** They took the place of the button that had the focus. */
  focus?: boolean;
}) {
  const t = useT();
  const first = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (focus && focusIsLost(first.current)) first.current?.focus();
  }, [focus]);
  return (
    <>
      <div className="earlier-actions">
        {[true, false].map((arrived) => (
          <DashButton key={String(arrived)} ref={arrived ? first : undefined} variant="tintedBlue" size="small" arm data-testid={arrived ? "earlier-arrived" : "earlier-not-arrived"} disabled={answer.busy !== null || waits} aria-busy={answer.busy === arrived || undefined} onClick={() => void answer.give(txid, arrived)}>
            {t(arrived ? "pay.earlier.arrived" : "pay.earlier.notArrived")}
          </DashButton>
        ))}
      </div>
      <p className="field-hint" role="status" data-testid="earlier-answer-status">
        {answer.busy !== null || waits ? t("pay.earlier.checking") : answer.failed?.txid === txid ? answer.failed.says : null}
      </p>
    </>
  );
}

/** Send, above Review: what an earlier payment to them asks, one at a time. Drawn anew for someone else (`key`). */
export function EarlierNotice({ earlier, walletId, network, tip, amount, next, ready, focus }: { earlier: Earlier; walletId: string; network: NetworkInfo; tip: TipRecipient | undefined; amount: (duffs: number) => ReactNode; /** Takes the focus once an answer took its buttons away. */ next: RefObject<HTMLButtonElement | null>; /** Review waits for nothing else. */ ready: boolean; /** The user came back to it from a refusal. */ focus: boolean }) {
  const t = useT();
  // The payment that arrived, as an answer or a look found, for whom: said until the form pays someone else.
  const [came, setCame] = useState<{ txid: string; to: string | null; duffs: number | null } | null>(null);
  const { asks, looking, holds, again, tells } = earlier;
  useEffect(() => {
    if (tells) setCame({ txid: tells.txid, to: earlier.to, duffs: tells.duffs });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tells?.txid]);
  // The answered payment, until what it left behind has the focus: Review, or the next question.
  const [answered, setAnswered] = useState<{ txid: string; at: number } | null>(null);
  const answer = useAnswer(walletId, (shown, at) => {
    if (shown && asks) setCame({ txid: asks.txid, to: earlier.to, duffs: asks.duffs });
    setAnswered(asks && { txid: asks.txid, at });
  });
  const moved = answered !== null && asks?.txid !== answered.txid && !again.busy && answer.busy === null;
  // Until a look that began after the answer has ended: its question is no longer one, though it still stands.
  const waits = answered !== null && asks?.txid === answered.txid && (again.busy || again.at < answered.at);
  const tryAgain = useRef<HTMLButtonElement>(null);
  // A look that failed: the next one shows the answered question again while it runs.
  const failed = asks?.txid === "";
  useEffect(() => {
    if (!moved || (!holds && !ready)) return;
    if (focusIsLost()) (holds ? tryAgain : next).current?.focus();
    if (!failed) setAnswered(null);
  }, [moved, holds, ready, next, failed]);
  const finish = useFinishPayment(walletId, network);
  if (looking) {
    return (
      <p className="earlier-payment field-hint" role="status" id={EARLIER_TEXT} data-testid="earlier-payment" data-state="looking">
        {t("pay.earlier.checking")}
      </p>
    );
  }
  if (!asks) {
    // To a username whichever address of theirs the form pays.
    return came && (tip || came.to === earlier.to) ? (
      <p className="earlier-payment field-hint" role="status" data-testid="earlier-shown">
        <span>{came.duffs === null ? t("pay.earlier.shownNoAmount") : t.rich("pay.earlier.shown", { amount: amount(came.duffs) })}</span>
        <ArrivalSeen walletId={walletId} txid={came.txid} />
      </p>
    ) : null;
  }
  const name = tip ? nameIn(tipName(tip)) : null;
  const of = asks.duffs === null ? null : amount(asks.duffs);
  const lookingAgain = again.busy && (asks.state === "unchecked" || asks.state === "syncing");
  const text = (): ReactNode => {
    if (lookingAgain) return t("pay.earlier.checking");
    switch (asks.state) {
      case "unconfirmed":
        return askArrived(t, name, of);
      case "finish":
        return t.rich("pay.earlier.finish", { name: name ?? "", amount: of ?? "" });
      case "syncing":
        return t.rich("pay.earlier.syncing", { name: name ?? "" });
      default:
        return t("pay.earlier.unchecked");
    }
  };
  const why = asks.state === "finish" ? finish.why(asks.txid) : null;
  const finishing = finish.busy(asks.txid);
  return (
    <div className="earlier-payment" role="group" aria-labelledby={EARLIER_TEXT} data-testid="earlier-payment" data-state={asks.state}>
      <p className="earlier-text" id={EARLIER_TEXT} data-testid="earlier-text">{text()}</p>
      {asks.state === "unconfirmed" && <AnswerButtons key={asks.txid} txid={asks.txid} answer={answer} waits={waits} focus={moved || focus} />}
      {asks.state === "finish" && (
        <DashButton variant="tintedBlue" size="small" className="asks-network" data-testid="earlier-finish" arm busy={finishing} disabled={finishing || why !== null} why={why} onClick={() => finish.run(asks.txid)}>
          <span>{t("pay.earlier.finishGo")}</span>
        </DashButton>
      )}
      {(asks.state === "unchecked" || asks.state === "syncing") && (
        <DashButton ref={tryAgain} variant="tintedGray" size="small" data-testid="earlier-again" busy={lookingAgain} disabled={lookingAgain} onClick={again.run}>
          {t("transfer.pending.tryAgain")}
        </DashButton>
      )}
    </div>
  );
}

/** A payment's details, under "Not confirmed": the question, or the user's answer, which they can change. */
export function EarlierAnswer({ walletId, payment, amount }: { walletId: string; payment: PendingShield; amount: (duffs: number) => ReactNode }) {
  const t = useT();
  const client = useQueryClient();
  const [changing, setChanging] = useState(false);
  const [answered, setAnswered] = useState(false);
  const change = useRef<HTMLButtonElement>(null);
  const answer = useAnswer(walletId, () => (setChanging(false), setAnswered(true)));
  // The sheet hears of an answer a moment after this does: what it was drawn with is still the question.
  const now = client.getQueryData<ShieldedStatus | null>(keys.shieldedStatus(walletId))?.pendingShields.find((p) => p.txid === payment.txid);
  const kept = (now ?? payment).said;
  const said = !!kept && !changing;
  useEffect(() => {
    if (said && answered && focusIsLost(change.current)) change.current?.focus();
  }, [said, answered]);
  const name = payment.recipientUser ? nameIn(tipName(payment.recipientUser)) : null;
  const of = payment.delivers === undefined ? null : amount(payment.delivers);
  if (kept && said) {
    return (
      <p className="tx-detail-note earlier-said" data-testid="tx-detail-said">
        {t(kept.arrived ? "pay.earlier.saidArrived" : "pay.earlier.saidNotArrived")}{" "}
        <DashButton ref={change} variant="tintedGray" size="small" data-testid="earlier-change" onClick={() => setChanging(true)}>
          {t("pay.earlier.change")}
        </DashButton>
      </p>
    );
  }
  return (
    <div className="tx-detail-note earlier-payment" role="group" aria-labelledby="earlier-detail-text" data-testid="tx-detail-unconfirmed">
      <p id="earlier-detail-text">{askArrived(t, name, of)}</p>
      <AnswerButtons txid={payment.txid} answer={answer} waits={answered && !now} focus={changing} />
    </div>
  );
}

/** After Review, before the payment's own: the earlier payments that may still go through. */
export function EarlierWarning({ warns, to, walletId, network, tip, amount, onGo, onClose }: { warns: readonly EarlierPayment[]; /** The address the new payment goes to. */ to: string | null; walletId: string; network: NetworkInfo; tip: TipRecipient | undefined; amount: (duffs: number) => ReactNode; onGo: () => void; onClose: () => void }) {
  const t = useT();
  const b = useBackend();
  const finish = useFinishPayment(walletId, network);
  const name = tip ? nameIn(tipName(tip)) : null;
  const [first] = warns;
  // Read here, whatever is chosen next: if one arrives, the engine says so before the next payment to them. The
  // warning waits for nothing, and the next one says it again.
  const shown = warns.map((p) => p.txid).join();
  const identity = tip?.identity ?? null;
  const username = tip?.username ?? null;
  useEffect(() => {
    if (to !== null) void b.earlierWarned(walletId, to, identity === null ? null : { identity, username }, shown.split(",")).catch(() => undefined);
  }, [b, walletId, to, identity, username, shown]);
  // A username paid again since: finishing the first one is offered too, behind its own review. Of several it couldn't
  // say which one.
  const finishes = !!tip && warns.length === 1 && finish.reviews(first.txid, to);
  const why = finishes ? finish.why(first.txid) : null;
  const finishing = finish.busy(first.txid);
  const of = warns.length === 1 && first.duffs !== null ? amount(first.duffs) : null;
  const text = (): ReactNode => {
    if (warns.length > 1) return name ? t.rich("pay.earlier.warnSeveral", { count: warns.length, name }) : t("pay.earlier.warnSeveralAddress", { count: warns.length });
    if (name) return of ? t.rich("pay.earlier.warn", { name, amount: of }) : t.rich("pay.earlier.warnNoAmount", { name });
    return of ? t.rich("pay.earlier.warnAddress", { amount: of }) : t("pay.earlier.warnAddressNoAmount");
  };
  return (
    <Sheet title={t("transfer.shielded.unrecorded.title")} width="small" testId="earlier-warning" onClose={onClose}>
      <p className="sheet-text" data-testid="earlier-warning-text">{text()}</p>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" data-autofocus data-testid="earlier-back" onClick={onClose}>
          {t("transfer.shielded.unrecorded.back")}
        </DashButton>
        {finishes && (
          <DashButton
            variant="tintedBlue"
            className="asks-network"
            data-testid="earlier-warning-finish"
            busy={finishing}
            disabled={finishing || why !== null}
            why={why}
            onClick={() => finish.run(first.txid, onClose)}
          >
            <span>{t("pay.earlier.finishGo")}</span>
          </DashButton>
        )}
        <DashButton
          variant="filledBlue"
          data-testid="earlier-go"
          onClick={() => {
            onClose();
            onGo();
          }}
        >
          {t("transfer.shielded.unrecorded.go.send")}
        </DashButton>
      </div>
    </Sheet>
  );
}
