import { useEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { AbandonedPayment, EarlierPayment, KnownPayee, NetworkInfo, PaymentArrival, PendingShield, ShieldedStatus } from "../../api/generated/types";
import { SHIELDED_CODES } from "../../api/pending";
import { isAnswered, keys, openPayments, useAbandonedPayments, useBackend, useEarlierPayments, useShieldedStatus } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { middleTruncate } from "../../components/detail";
import { focusIsLost, Sheet } from "../../components/sheet";
import { mayStandInTheWay, shieldPayee, tipName, type TipRecipient } from "../../dashpay/tips";
import { t as say, useT } from "../../i18n";
import { isCode } from "../../shielded/flow";
import { nameIn, useFinishPayment } from "../UnfinishedTransfersCard";
import { ArrivalSeen } from "./ArrivalSeen";
import { sourceLabel } from "./fromBalance";

/** Whether an earlier payment arrived, asked of the user: to `name`, or to an address, and `of` what they get where
 * that is known. */
const askArrived = (t: ReturnType<typeof useT>, name: ReactNode, of: ReactNode): ReactNode => {
  if (name) return of ? t.rich("pay.earlier.ask", { name, amount: of }) : t.rich("pay.earlier.askNoAmount", { name });
  return of ? t.rich("pay.earlier.askAddress", { amount: of }) : t("pay.earlier.askAddressNoAmount");
};

/** Whom a payment pays, where Send knows it: a username, or a contact by the `name` its page shows. */
export type Person = Pick<TipRecipient, "identity" | "username" | "dash"> & { name?: string };
const personName = (who: Person | undefined): ReactNode => (!who ? null : who.name ? <bdi className="verbatim" dir="auto">{who.name}</bdi> : nameIn(tipName(who)));

/** What holds Review, as `EarlierNotice` says it, in plain words for what waits with it; `null` where nothing does. */
export function earlierWords({ looking, quiet, asks }: Pick<Earlier, "looking" | "quiet" | "asks">, who: Person | undefined, amount: (duffs: number) => string, mask?: string): string | null {
  if (looking && !quiet) return say("pay.earlier.checking");
  if (!asks) return null;
  const name = who && (who.name ?? tipName(who));
  const of = asks.duffs === null || mask ? undefined : amount(asks.duffs);
  switch (asks.state) {
    case "unconfirmed":
      if (name) return of ? say("pay.earlier.ask", { name, amount: of }) : say("pay.earlier.askNoAmount", { name });
      return of ? say("pay.earlier.askAddress", { amount: of }) : say("pay.earlier.askAddressNoAmount");
    case "finish":
      return say("pay.earlier.finish", { name: name ?? "", amount: of ?? mask ?? "" });
    case "syncing":
      return say("pay.earlier.syncing", { name: name ?? "" });
    default:
      return say("pay.earlier.unchecked");
  }
}

/** The id of what Send says of an earlier payment, which Review waits for. */
export const EARLIER_TEXT = "earlier-text";

/** An earlier payment as Send warns of it; `to`: the Dash address among those the new one pays, for an abandoned one. */
export type Warned = Omit<EarlierPayment, "abandoned"> & { to?: string | null; /** The app knows of none: the records can't be read. */ unread?: boolean };

/** What the abandoned payments are looked for by: the Dash addresses the new payment pays, and whom it is to. `own`:
 * those in the way of a payment of the Dash wallet's own coins, by its estimate: one that spends an abandoned one's coin
 * can't go through beside it. Unset while another balance pays or helps to. */
export interface AbandonedAsk {
  to: readonly string[];
  payee: KnownPayee | null;
  own?: readonly AbandonedPayment[];
}

/** How long a look goes unsaid (ms) where nothing says that there was an earlier payment: most end at once. */
export const QUIET_LOOK_MS = 500;

/** How long an answer waits (ms) for the Shielded status. */
const ANSWERED_STATUS_MS = 2_000;

/** What the Dash wallet's earlier payments to the person at `to`, or to `who` where no Shielded address of theirs is
 * known, ask before a new one, whichever balance pays it (`earlierPayments`): `asks`, the first that holds Review; `warns`, those the user is warned of
 * once they choose Review; `looking`, until a look says what there is, `quiet` while the form doesn't say so: Review pressed
 * then waits for it. A look that failed is no answer either. One that arrived is none of these:
 * the payment itself is refused then, and says so. Only with `noWay`, where this payment can't be reviewed to them, the
 * form says it (`tells`), or that it couldn't look. */
export function useEarlier(walletId: string, to: string | null, who: Person | undefined, dash: AbandonedAsk, noWay = false) {
  const client = useQueryClient();
  const someone = to !== null || who !== undefined;
  const status = useShieldedStatus(walletId, false, someone).data;
  const read = useEarlierPayments(walletId, to, who ? shieldPayee(who) : null);
  const abandoned = useAbandonedPayments(walletId, dash.to, dash.payee);
  const all = withAbandoned(someone ? (read.data ?? []) : [], abandoned.data ?? [], answersFor(abandoned, dash.payee, to, who), dash.own);
  // `null`: a wallet that makes no payment to a Shielded address.
  const reads = [...(someone && status !== null ? [read] : []), ...(dash.to.length > 0 || dash.payee !== null ? [abandoned] : [])];
  const failed = reads.some((r) => r.isError);
  const found = all.filter((p) => p.state !== "arrived");
  const arrived = all.find((p) => p.state === "arrived") ?? null;
  const known = someone && !!status && mayStandInTheWay(status, to, who);
  const asked = found.find((p) => p.state !== "warn");
  const looking = !asked && !failed && !reads.every(isAnswered);
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!looking) return;
    const says = setTimeout(() => setLate(true), QUIET_LOOK_MS);
    return () => (clearTimeout(says), setLate(false));
  }, [looking]);
  // A question whose next look failed is not asked again: it may have been answered.
  const unread: Warned | null = failed ? { txid: "", duffs: null, state: "unchecked", from: "dash", unsure: true } : null;
  const asks = unread ?? asked ?? null;
  return {
    to,
    asks,
    warns: asks || looking ? [] : found,
    /** The abandoned ones that this payment can't go through beside (txids). */
    spared: spares(abandoned.data ?? [], dash.own),
    // An arrival stays one, whatever the next look says.
    tells: noWay && !asks ? arrived : null,
    /** One arrived that they are still to read of. */
    arrived: arrived !== null,
    looking,
    quiet: looking && !known && !noWay && !late,
    holds: looking || asks !== null,
    /** A look runs that was asked for again: what the last one said stands meanwhile. `at`: when that one ended (ms). */
    again: {
      run: () => {
        reads.forEach((r) => void r.refetch({ cancelRefetch: false }));
        // The estimate names abandoned payments too, and failed with them.
        if (abandoned.isError) void client.invalidateQueries({ queryKey: [...keys.coinsAll(walletId), "estimate"] });
      },
      busy: reads.some((r) => r.isFetching),
      at: read.isPlaceholderData ? 0 : Math.max(read.dataUpdatedAt, read.errorUpdatedAt),
    },
  };
}

/** Those of `abandoned` that a payment of the Dash wallet's own coins can't go through beside, by its estimate (txids). One
 * from the Shielded balance spends no coin of the Dash wallet: `own` may only be older than it. */
const spares = (abandoned: readonly AbandonedPayment[], own?: readonly AbandonedPayment[]): string[] =>
  own ? abandoned.filter((p) => p.from === "dash" && !own.some((o) => o.txid === p.txid)).map((p) => p.txid) : [];

/** Whether `read`, the abandoned payments to `payee`, is an answer about all that the look for `who` at `to` asked: the
 * same person, at the same addresses. */
export const answersFor = (read: Parameters<typeof isAnswered>[0], payee: KnownPayee | null, to: string | null, who: Pick<Person, "identity" | "dash"> | undefined): boolean =>
  isAnswered(read) && (to === null || to === payee?.shielded) && (!who || (who.identity === payee?.identity && (who.dash ?? null) === payee.dash));

/** `earlier` with the abandoned payments, each once, less those the new payment can't go through beside (`AbandonedAsk`).
 * `answered`: `abandoned` alone says which there are (`answersFor`), as `earlier` isn't read again for a change of the history. */
export function withAbandoned(earlier: readonly EarlierPayment[], abandoned: readonly AbandonedPayment[], answered: boolean, own?: readonly AbandonedPayment[]): Warned[] {
  const spared = new Set(spares(abandoned, own));
  const told = new Set(abandoned.map((p) => p.txid));
  const kept = earlier.filter((p) => !p.abandoned || (!answered && !told.has(p.txid)));
  const listed = new Set(kept.map((p) => p.txid));
  return [
    ...kept,
    ...abandoned.filter((p) => !listed.has(p.txid)).map((p): Warned => ({ txid: p.txid, duffs: p.duffs, state: p.arrived ? "arrived" : "warn", from: p.from, unsure: p.unsure, to: p.to, ...(p.unread && { unread: true }) })),
  ].filter((p) => !spared.has(p.txid));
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
    await Promise.race([client.invalidateQueries({ queryKey: keys.shieldedAll }), new Promise((done) => setTimeout(done, ANSWERED_STATUS_MS))]);
    // The engine keeps the answer: where the status has yet to say so, the payment is shown with it all the same.
    if (came === "said" && open() === before) {
      const key = keys.shieldedStatus(walletId);
      const failed = client.getQueryState(key)?.status === "error";
      const said = { arrived, at: Math.floor(at / 1000) };
      // Only of one whose Dash was used can it be said, unless nobody is known to have been paid.
      client.setQueryData<ShieldedStatus | null>(key, (status) =>
        status && { ...status, pendingShields: status.pendingShields.map((p) => (p.txid === txid ? { ...p, said, used: p.used || !p.recipientUnavailable } : p)) });
      // Written, it would pass for a read that didn't fail.
      if (failed) void client.invalidateQueries({ queryKey: key });
    }
    // The status says nothing new, as of a payment it does not list: the look is asked for.
    if (came && open() === before) void client.invalidateQueries({ queryKey: keys.earlierPaymentsOf(walletId) });
    setBusy(null);
    if (came) after?.(came === "shown", at);
  };
  return { give, busy, failed };
}

export function AnswerButtons({ txid, answer, unused = false, waits = false, focus = false }: {
  txid: string;
  /** Its Dash is not known used, so it can't be said to have arrived. */
  unused?: boolean;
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
        {(unused ? [false] : [true, false]).map((arrived) => (
          <DashButton key={String(arrived)} ref={arrived || unused ? first : undefined} variant="tintedBlue" size="small" arm data-testid={arrived ? "earlier-arrived" : "earlier-not-arrived"} disabled={answer.busy !== null || waits} aria-busy={answer.busy === arrived || undefined} onClick={() => void answer.give(txid, arrived)}>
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
export function EarlierNotice({ earlier, walletId, network, who, amount, mask, next, ready, focus }: { /** Stands for each amount while the balances are hidden. */ mask?: string; earlier: Earlier; walletId: string; network: NetworkInfo; who: Person | undefined; amount: (duffs: number) => ReactNode; /** Takes the focus once an answer took its buttons away. */ next: RefObject<HTMLButtonElement | null>; /** Review waits for nothing else. */ ready: boolean; /** The user came back to it from a refusal. */ focus: boolean }) {
  const t = useT();
  // The payment that arrived, as an answer or a look found, for whom: said until the form pays someone else.
  const [came, setCame] = useState<{ txid: string; to: string | null; duffs: number | null } | null>(null);
  const { asks, looking, quiet, holds, again, tells } = earlier;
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
  if (looking && !quiet) {
    return (
      <p className="earlier-payment field-hint" role="status" id={EARLIER_TEXT} data-testid="earlier-payment" data-state="looking">
        {t("pay.earlier.checking")}
      </p>
    );
  }
  if (!asks) {
    // To a person whichever address of theirs the form pays.
    return came && (who || came.to === earlier.to) ? (
      <p className="earlier-payment field-hint" role="status" data-testid="earlier-shown">
        <span>{came.duffs === null || mask ? t("pay.earlier.shownNoAmount") : t.rich("pay.earlier.shown", { amount: amount(came.duffs) })}</span>
        <ArrivalSeen walletId={walletId} txid={came.txid} />
      </p>
    ) : null;
  }
  const name = personName(who);
  const of = asks.duffs === null || mask ? null : amount(asks.duffs);
  const lookingAgain = again.busy && (asks.state === "unchecked" || asks.state === "syncing");
  const text = (): ReactNode => {
    if (lookingAgain) return t("pay.earlier.checking");
    switch (asks.state) {
      case "unconfirmed":
        return askArrived(t, name, of);
      case "finish":
        return t.rich("pay.earlier.finish", { name: name ?? "", amount: of ?? mask ?? "" });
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

/** The id of what Send says of a Shielded balance that couldn't be checked, which Review waits for. */
export const SHIELDED_MISSING_TEXT = "shielded-missing-text";

/** Send, above Review: a username is paid privately, and whether Shielded can pay couldn't be read. `way`: the Dash wallet
 * can pay them instead. `again`: another read may help. */
export function ShieldedMissing({ name, way, again }: { name: Person; way: boolean; again: { button: RefObject<HTMLButtonElement | null>; run: () => void; busy: boolean } | null }) {
  const t = useT();
  // As the form calls it.
  const from = t("pay.contact.from.title");
  return (
    <div className="earlier-payment" role="group" aria-labelledby={SHIELDED_MISSING_TEXT} data-testid="shielded-missing">
      <p className="earlier-text" id={SHIELDED_MISSING_TEXT} role="status">
        {way ? t.rich("pay.shieldedMissing.choose", { name: personName(name), balance: sourceLabel("core"), from }) : t("pay.shieldedMissing.alone")}
      </p>
      {again && (
        <DashButton ref={again.button} variant="tintedGray" size="small" data-testid="shielded-missing-again" busy={again.busy} disabled={again.busy} onClick={again.run}>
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
  /** The answer found that it had arrived: the status leaves it out, once that is read. */
  const [came, setCame] = useState(false);
  const read = useShieldedStatus(walletId);
  const change = useRef<HTMLButtonElement>(null);
  const words = useRef<HTMLParagraphElement>(null);
  const answer = useAnswer(walletId, (shown) => (setChanging(false), setAnswered(true), setCame(shown)));
  // The sheet hears of an answer a moment after this does: what it was drawn with is still the question.
  const now = client.getQueryData<ShieldedStatus | null>(keys.shieldedStatus(walletId))?.pendingShields.find((p) => p.txid === payment.txid);
  const kept = (now ?? payment).said;
  const waits = came && read.isFetching;
  const said = !!kept && !changing && !waits;
  useEffect(() => {
    const now = change.current ?? words.current;
    if (said && answered && focusIsLost(now)) now?.focus();
  }, [said, answered]);
  const name = payment.recipientUser ? nameIn(tipName(payment.recipientUser)) : null;
  const of = payment.delivers === undefined ? null : amount(payment.delivers);
  if (kept && said) {
    return (
      <p ref={words} tabIndex={-1} className="tx-detail-note earlier-said" data-testid="tx-detail-said">
        {t(kept.arrived ? "pay.earlier.saidArrived" : "pay.earlier.saidNotArrived")}{" "}
        {(now ?? payment).used && (
          <DashButton ref={change} variant="tintedGray" size="small" data-testid="earlier-change" onClick={() => setChanging(true)}>
            {t("pay.earlier.change")}
          </DashButton>
        )}
      </p>
    );
  }
  return (
    <div className="tx-detail-note earlier-payment" role="group" aria-labelledby="earlier-detail-text" data-testid="tx-detail-unconfirmed">
      <p id="earlier-detail-text">{askArrived(t, name, of)}</p>
      <AnswerButtons txid={payment.txid} answer={answer} unused={!(now ?? payment).used} waits={waits || (answered && !kept && read.isFetching)} focus={changing} />
    </div>
  );
}

/** What the warning says of `warns`, a sentence for each it can't say together: `of` is the first one's txid. */
export function warningTexts(t: ReturnType<typeof useT>, { warns, who, several, amount, hidden }: { warns: readonly Warned[]; who: Person | undefined; several: boolean; amount: (duffs: number) => ReactNode; hidden: boolean }): { of: string; text: ReactNode }[] {
  // Of several recipients, what was paid to each.
  const named = several && !who;
  // Whom it was to isn't known: not counted as one to them.
  const theirs = warns.filter((p) => !p.unsure);
  const groups = named ? [...new Set(theirs.map((p) => p.to ?? null))].map((at) => theirs.filter((p) => (p.to ?? null) === at)) : theirs.length > 0 ? [theirs] : [];
  // A sentence for each: "Send anyway" goes past them all.
  const unnamed = warns.filter((p) => p.unsure && !theirs.some(({ txid }) => txid === p.txid));
  const text = (group: readonly Warned[]): ReactNode => {
    const [one] = group;
    if (one.unread) return t(named ? "pay.earlier.unread.several" : "pay.earlier.unread.address");
    const name = named && one.to ? nameIn(middleTruncate(one.to, 8)) : personName(who);
    const of = group.length === 1 && one.duffs !== null && !hidden ? amount(one.duffs) : null;
    if (one.unsure && one.from === "dash") return name ? t.rich("pay.earlier.nobody", { name }) : t("pay.earlier.nobodyAddress");
    if (one.unsure) {
      if (name) return of ? t.rich("pay.earlier.shielded.nobody", { name, amount: of }) : t.rich("pay.earlier.shielded.nobodyNoAmount", { name });
      if (named) return of ? t.rich("pay.earlier.shielded.nobodySeveral", { amount: of }) : t("pay.earlier.shielded.nobodySeveralNoAmount");
      return of ? t.rich("pay.earlier.shielded.nobodyAddress", { amount: of }) : t("pay.earlier.shielded.nobodyAddressNoAmount");
    }
    if (group.length === 1 && one.from === "shielded") {
      if (name) return of ? t.rich("pay.earlier.shielded.warn", { name, amount: of }) : t.rich("pay.earlier.shielded.warnNoAmount", { name });
      return of ? t.rich("pay.earlier.shielded.warnAddress", { amount: of }) : t("pay.earlier.shielded.warnAddressNoAmount");
    }
    if (group.length > 1) return name ? t.rich("pay.earlier.warnSeveral", { count: group.length, name }) : t("pay.earlier.warnSeveralAddress", { count: group.length });
    if (name) return of ? t.rich("pay.earlier.warn", { name, amount: of }) : t.rich("pay.earlier.warnNoAmount", { name });
    return of ? t.rich("pay.earlier.warnAddress", { amount: of }) : t("pay.earlier.warnAddressNoAmount");
  };
  return [...groups, ...unnamed.map((p) => [p])].map((group) => ({ of: group[0].txid, text: text(group) }));
}

/** After Review, before the payment's own: the earlier payments that may still go through. */
export function EarlierWarning({ warns, waits, several = false, to, walletId, network, who, amount, hidden, onGo, onClose }: { warns: readonly Warned[]; /** The balances are hidden: no amount is named. */ hidden: boolean; /** They are looked at again. */ waits: boolean; /** The new payment pays several addresses: each is named. */ several?: boolean; /** The Shielded address the person is known by, if any. */ to: string | null; walletId: string; network: NetworkInfo; who: Person | undefined; amount: (duffs: number) => ReactNode; onGo: () => void; onClose: () => void }) {
  const t = useT();
  const b = useBackend();
  const finish = useFinishPayment(walletId, network);
  const [first] = warns;
  /** "Send anyway" pressed while they are looked at again: the same ones still stand once that is done, or this closes. */
  const [goes, setGoes] = useState(false);
  useEffect(() => {
    if (!goes || waits) return;
    onClose();
    onGo();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [goes, waits]);
  // Read here, whatever is chosen next: if one arrives, the engine says so before the next payment to them. The
  // warning waits for nothing, and the next one says it again.
  const shown = warns.map((p) => p.txid).join();
  const identity = who?.identity ?? null;
  const username = who?.username ?? null;
  const dash = who?.dash ?? null;
  useEffect(() => {
    if (to !== null || identity !== null) void b.earlierWarned(walletId, to, identity === null ? null : { identity, username, dash }, shown.split(",")).catch(() => undefined);
  }, [b, walletId, to, identity, username, dash, shown]);
  // A username paid again since: finishing the first one is offered too, behind its own review. Of several it couldn't
  // say which one.
  const finishes = !!who && warns.length === 1 && finish.reviews(first.txid, to);
  const why = finishes ? finish.why(first.txid) : null;
  const finishing = finish.busy(first.txid);
  const texts = warningTexts(t, { warns, who, several, amount, hidden });
  return (
    <Sheet title={t(warns.every((p) => p.unread) ? "pay.earlier.unread.title" : "transfer.shielded.unrecorded.title")} width="small" testId="earlier-warning" onClose={onClose}>
      {texts.map(({ of, text }) => <p key={of} className="sheet-text" data-testid="earlier-warning-text">{text}</p>)}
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
            onClick={() => (setGoes(false), finish.run(first.txid, onClose))}
          >
            <span>{t("pay.earlier.finishGo")}</span>
          </DashButton>
        )}
        <DashButton
          variant="filledBlue"
          data-testid="earlier-go"
          busy={goes}
          onClick={() => setGoes(true)}
        >
          {t("transfer.shielded.unrecorded.go.send")}
        </DashButton>
      </div>
    </Sheet>
  );
}
