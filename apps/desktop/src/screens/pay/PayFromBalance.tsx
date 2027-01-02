// Pay ▸ To a contact: the "From" step and a payment from the Shielded or Platform balance
// (C-funding D-C5, fromBalance.ts). The amount typed is what leaves the balance; the confirm says
// about what the contact receives and the fee (P13). With such a balance picked: no Max, no "subtract fee", no coin
// control; left to the wallet, Send's form has them (Pay.tsx).

import { summaryMark } from "../../components/stepSummary";
import { leaveFinishedFlow } from "../../app/navigation";
import { Fragment, useEffect, useId, useState, useSyncExternalStore, type CSSProperties, type Ref } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { ContactPayQuoteInfo, PaymentSourceName } from "../../api/generated/types";
import { hasCode } from "../../api/backend";
import { CREDITS_PER_DUFF, creditsToDuffs, SHIELDED_CODES } from "../../api/pending";
import { shieldedHold, useBackend, useShieldedStatus } from "../../api/queries";
import { useShownSync } from "../../api/syncDisplay";
import { openActivity, useUi } from "../../app/ui";
import { DashButton } from "../../components/basics";
import { DetailsPanel } from "../../components/ReviewSummary";
import { Sheet } from "../../components/sheet";
import type { Display as Shown } from "../../format/display";
import { FiatSecondary, FiatToggle } from "../../fiat/entry";
import { t as tNow, useT } from "../../i18n";
import { isCode, refusedForEarlier, SHIELDED_COPY } from "../../shielded/flow";
import { ArrivalSeen, arrivedAfterAll } from "./ArrivalSeen";
import { quoteLessFee } from "../../shielded/lessFee";
import { GrantSheet } from "../tools/common";
import { FoldOnPhone } from "../../components/adaptive";
import { useCompact } from "../../app/layout";
import { CoinJoinFree } from "../../components/CoinJoinFree";
import { AmountInput, useKeepsKeypad } from "../../components/AmountInput";
import { amountFields, type AmountFieldsProps, type AmountTools, FormField, PhoneAmountRow, type usePayAmount } from "./form";
import { contactPayFor, fromErrorText, outcomeText, sourceLabel, totalText, totalWords, type ContactPayFlow, type FromRow, type PaySource } from "./fromBalance";
import { contactsUpdatingNotice, type AmountLine } from "./model";
import { platformHoldText } from "../../api/platformHold";
import { shortId } from "../../contacts/model";
import type { Payee } from "./contact";
import { KeepsRoom, useSaidPayee, type ReviewedPayee } from "./payeeName";
import { nextMoveText } from "./sendMatrix";

/** The choices whose figure leaves out what is in CoinJoin: the Dash wallet's, and the one left to the wallet. */
const FREES: ReadonlySet<string> = new Set(["core", "auto"]);

/** The sources as one row of tiles, each a radio with its name and, quieter under it, its balance
 * (P16). Every tile can be picked, but for one that is `off` for now. What the picked source needs said sits in one line under the
 * tiles, whose room is kept: why it cannot pay (it holds Review), what part of it can be sent, the
 * move that comes first when it pays through another balance (`onNext`), or that the form started
 * on it (`chosenForYou`), so the choice is never a silent one. A tile that is not picked keeps its
 * reason for a screen reader and as its tooltip. `disabled`: a payment from the form is still under way,
 * so its source stays. */
export function FromStep<S extends string = PaySource>({ rows, source, onChange, chosenForYou = false, syncs = null, onNext, onAny, held = null, disabled = false, again = false, onFreeCoinJoin }: {
  rows: readonly FromRow<S>[];
  source: S;
  onChange: (s: S) => void;
  chosenForYou?: boolean;
  /** Said under From while a balance's answer is still to come. */
  syncs?: string | null;
  onNext?: (move: NonNullable<FromRow["next"]>) => void;
  /** Goes back to the wallet's own choice: offered while the picked balance is too small. */
  onAny?: () => void;
  /** What part of the picked Shielded balance waits on an earlier payment. */
  held?: string | null;
  disabled?: boolean;
  /** Choosing the balance that is chosen already says something too: it wasn't the user's pick for them. */
  again?: boolean;
  /** Frees what the Dash wallet's row says is in CoinJoin (components/CoinJoinFree.tsx `useCoinJoinFree`). */
  onFreeCoinJoin?: () => void;
}) {
  const t = useT();
  const id = useId();
  const compact = useCompact();
  const chosen = rows.find((r) => r.source === source);
  const coreFree = rows.find((r) => r.source === "core")?.freeable;
  // A phone says the Dash wallet's difference in From's row, under its figure; a window under the tiles.
  const detailSaid = !compact && chosen?.detail && (chosen.reason === null || chosen.source === "core");
  return (
    <fieldset className="pay-from" data-testid="pay-from" data-source={source} disabled={disabled} aria-labelledby={`${id}-title`} aria-describedby={chosenForYou ? `${id}-chosen` : undefined}>
      <legend className="field-label" id={`${id}-title`}>
        {t("pay.contact.from.title")}
      </legend>
      {compact && rows.length === 1 && chosen ? (
        // One balance can pay (a swap): the row says it, with no choice to open.
        <div className="fold-row ph-item ph-row" data-testid="pay-from-only">
          <span className="fold-row-text ph-item-title">
            <span className="fold-row-title">{t("pay.contact.from.title")}</span>
          </span>
          <span className="fold-row-value ph-item-value">
            <FromValue row={chosen} id={`${id}-${chosen.source}-detail`} />
          </span>
        </div>
      ) : (
      <FoldOnPhone title={t("pay.contact.from.title")} value={chosen && <FromValue row={chosen} id={`${id}-${chosen.source}-detail`} />} testId="pay-from-fold" disabled={disabled}>
        {(close) => (
      <>
      <div className="pay-from-list" data-count={rows.length}>
        {rows.map((r) => {
          const picked = source === r.source;
          return (
            <label key={r.source} className="pay-from-row" data-testid={`pay-from-${r.source}`} data-blocked={r.reason !== null || undefined} data-disabled={r.off || undefined} title={picked ? undefined : (r.reason ?? r.detail)}>
              <input
                type="radio"
                name={`${id}-source`}
                checked={picked}
                disabled={r.off}
                aria-describedby={[r.reason !== null && `${id}-${r.source}-reason`, r.detail && (r.reason === null || r.source === "core") && `${id}-${r.source}-detail`].filter(Boolean).join(" ") || undefined}
                onChange={() => {
                  onChange(r.source);
                  close();
                }}
                onClick={picked && again ? () => {
                  onChange(r.source);
                  close();
                } : undefined}
              />
              <span className="pay-from-name">{r.label}</span>
              {r.balance !== null ? (
                <span className="pay-from-balance" data-testid={`pay-from-${r.source}-balance`} style={{ "--balance-chars": r.balance.length } as CSSProperties}>
                  <bdi dir="ltr">{r.balance}</bdi>
                </span>
              ) : (
                // The balance's line stays while it is unread (coins still to choose): the card keeps its height.
                <span className="pay-from-balance" aria-hidden={r.waits ? undefined : true}>
                  {r.waits ?? "\u00a0"}
                </span>
              )}
              {!picked && r.reason !== null && (
                <span className="sr-only" id={`${id}-${r.source}-reason`} data-testid={`pay-from-${r.source}-reason`}>
                  {r.reason}
                </span>
              )}
              {!picked && r.detail && (r.reason === null || r.source === "core") && (
                <span className="sr-only" id={`${id}-${r.source}-detail`}>
                  {r.detail}
                </span>
              )}
            </label>
          );
        })}
      </div>
      {compact && coreFree && onFreeCoinJoin && <CoinJoinFree text={coreFree} onFree={onFreeCoinJoin} testId="pay-from-sheet-coinjoin-free" before={close} />}
      </>
        )}
      </FoldOnPhone>
      )}
      {/* Beside the Dash wallet's figure that says what is in CoinJoin, the action that frees it. */}
      {compact && chosen && FREES.has(chosen.source) && chosen.freeable && onFreeCoinJoin && <CoinJoinFree text={chosen.freeable} onFree={onFreeCoinJoin} testId="pay-from-coinjoin-free" />}
      <div className="pay-from-said" data-testid="pay-from-said">
        {chosen && chosen.reason !== null && (
          <span className="pay-from-note pay-with-reason" id={`${id}-${chosen.source}-reason`} data-testid={`pay-from-${chosen.source}-reason`}>
            {chosen.reason}
          </span>
        )}
        {/* The Dash wallet's difference from Home's figure is said whether or not it can pay. */}
        {detailSaid && (
          <span className="pay-from-note" id={`${id}-${chosen.source}-detail`} data-testid={`pay-from-${chosen.source}-detail`}>
            {chosen.detail}
          </span>
        )}
        {syncs && <span className="pay-from-note" data-testid="pay-from-syncs">{syncs}</span>}
        {chosenForYou && chosen && (
          <span className="pay-from-note pay-from-chosen" id={`${id}-chosen`} data-testid="pay-from-chosen">
            {t("pay.contact.from.chosenForYou", { source: chosen.label })}
          </span>
        )}
        {chosen?.next && onNext && (
          <span className="pay-from-next">
            <DashButton variant="tintedBlue" size="small" data-testid={`pay-from-${chosen.source}-next`} onClick={() => onNext(chosen.next!)}>
              {nextMoveText(chosen.next)}
            </DashButton>
          </span>
        )}
        {onAny && <UseAny onClick={onAny} />}
        {held && (
          <span className="pay-from-note pay-from-held" data-testid="pay-shielded-held">
            {held}
          </span>
        )}
      </div>
    </fieldset>
  );
}

/** Back from a balance that is too small to the wallet's own choice. */
export function UseAny({ onClick }: { onClick(): void }) {
  const t = useT();
  return (
    <span className="pay-from-next">
      <DashButton variant="tintedBlue" size="small" data-testid="pay-from-use-any" onClick={onClick}>
        {t("pay.funds.useAny")}
      </DashButton>
    </span>
  );
}

/** The chosen source on a phone's From row: its name, its figure and, for the Dash wallet, what of Home's figure
 * that leaves out and what is held beside it. The row keeps that third line's room whatever is chosen, so nothing
 * moves as it comes, goes or changes (compact-money.css); only words with a held part too long for it take one line
 * more. */
function FromValue({ row, id }: { row: FromRow<string>; id: string }) {
  const detail = row.detail && (row.reason === null || row.source === "core") ? row.detail : null;
  const parts = detail?.split(tNow("home.core.separator")) ?? [];
  return (
    <span className="pay-from-value" data-testid="pay-from-value">
      <span className="pay-from-value-name">{row.label}</span>
      {row.balance !== null && (
        <span className="pay-from-value-balance">
          <bdi dir="ltr">{row.balance}</bdi>
        </span>
      )}
      {detail && (
        <span className={`pay-from-value-detail${row.wraps ? (row.source === "core" ? " is-parts" : " is-payers") : ""}`} id={id} data-testid={`pay-from-${row.source}-detail`} title={detail}>
          {row.source === "core" && row.wraps ? parts.map((part, i) => <Fragment key={i}>{i > 0 && tNow("home.core.separator")}<span>{part}</span></Fragment>) : detail}
        </span>
      )}
    </span>
  );
}

type BalanceAmountProps = {
  shown: Shown;
  amount: ReturnType<typeof usePayAmount>;
  mask?: string;
  inputRef?: Ref<HTMLInputElement>;
  /** `why`: the tooltip while it waits (the footer says why too). `on`: Max is what the field holds.
   * `everything`: the amount is all there is, whatever that comes to; the field is empty and says Max. */
  max?: { run: () => void; disabled: boolean; busy?: boolean; why?: string | null; on?: boolean; everything?: boolean };
  error?: string | null;
  /** A window's line under the field, over the other currency's figure. */
  hint?: string | null;
  /** A phone's short line for the refusal (`amountLineOf`), its hint under Options (`noticeId`). */
  line?: AmountLine | null;
  noticeId?: string;
  disabled?: boolean;
};

/** The amount from a balance: what leaves it (P13), with no "subtract fee". A contact's payment has
 * no Max; a send from Shielded passes its `max` (PayFromShielded.tsx) and its refusal as `error`. */
export function BalanceAmount(props: BalanceAmountProps) {
  return balanceAmount(props, { t: useT(), keepsKeypad: useKeepsKeypad() });
}

/** Send's amount, Shielded's or the Dash wallet's with its coins: one field and one Max for both, so a press goes on where
 * it began when the recipient read, or the balance picked, changes which. Platform's Max is a switch: it draws its own. */
export function SendAmount({ balance, dash }: { balance: BalanceAmountProps | null; dash: AmountFieldsProps }) {
  const tools = { t: useT(), keepsKeypad: useKeepsKeypad() };
  return balance ? balanceAmount(balance, tools) : amountFields(dash, tools);
}

function balanceAmount({ mask, shown, amount: typed, inputRef, max, error = null, hint, line: typedLine = null, noticeId, disabled }: BalanceAmountProps, { t, keepsKeypad }: AmountTools) {
  // Everything asked for: what was typed waits unseen, its value, its refusal and the other currency's switch with it.
  // The unit stays the one a key typed over it is read in.
  const amount = max?.everything ? { ...typed, duffs: null, error: null, fiat: { ...typed.fiat, dash: null, fiat: { ...typed.fiat.fiat, shown: false }, error: null, note: null, toggle: { ...typed.fiat.toggle, shown: false } } } : typed;
  const line = max?.everything ? null : typedLine;
  const all = max?.everything ? { value: "", placeholder: t("pay.form.max") } : {};
  const { fiat } = amount;
  // A phone: Send's one amount row, whatever the source, so changing it moves nothing.
  if (shown.phone) return <PhoneAmountRow mask={mask} shown={shown} amount={amount} inputRef={inputRef} said={line?.line ?? fiat.error ?? amount.error ?? error} describedBy={line?.hint ? noticeId : undefined} max={max} field={{ ...all, disabled }} />;
  return (
    <FormField kept label={t("pay.form.amount", { unit: fiat.unitName })} error={fiat.error ?? amount.error ?? error} hint={hint ?? (fiat.toggle.shown ? <FiatSecondary entry={fiat} mask={mask} duffs={amount.duffs} testId="pay-amount-other" /> : undefined)}>
      {(p) => (
        <span className="amount-entry">
          <AmountInput {...p} inputRef={inputRef} data-testid="pay-amount" value={fiat.value} mask={mask} autoComplete="off" placeholder={fiat.placeholder} disabled={disabled} {...all} onValue={fiat.onChange} />
          <FiatToggle entry={fiat} shown={shown} testId="pay-amount-toggle" />
          {max && (
            <DashButton {...keepsKeypad} variant={max.everything ? "filledBlue" : "tintedBlue"} size="small" className="amount-max" data-testid="pay-max" aria-pressed={max.everything} aria-busy={max.busy} disabled={max.disabled} title={max.disabled ? (max.why ?? undefined) : undefined} onClick={max.run}>
              <span className="amount-max-label">{t("pay.form.max")}</span>
              {max.busy && <span className="spinner" aria-hidden="true" />}
            </DashButton>
          )}
        </span>
      )}
    </FormField>
  );
}

function useCreditAmounts(shown: Shown, fromMax: boolean) {
  const discreet = useUi((s) => s.discreet);
  const clear = (c: string) => shown.withUnit(creditsToDuffs(c));
  const balance = discreet ? shown.masked() : undefined;
  return { clear, masks: { balance, needed: fromMax ? balance : undefined } };
}

/** A payment from a balance in the contact form: its quote while the amount is settled, what holds
 * Review back, and the sheet once Review opened it. */
const emptySubscribe = () => () => {};
const emptyVersion = () => 0;

export function useBalancePay({
  walletId,
  identity,
  contact,
  source,
  duffs,
  settled,
  shown,
  blocked,
  basis,
  recipientRevision,
  lessFee = false,
  fromMax,
}: {
  walletId: string;
  identity: string | null;
  contact: string | null;
  source: PaymentSourceName;
  duffs: number | null | undefined;
  settled: boolean;
  shown: Shown;
  /** Why the chosen source cannot pay now: Review waits with it, and nothing is quoted. */
  blocked: string | null;
  /** What the quote depends on besides the amount (the balance, each read of Platform activity): a
   * change reads a new quote for the form. An open confirmation keeps the quote it showed. */
  basis: string;
  recipientRevision: string;
  /** The fee comes out of `duffs`: no more than that leaves the balance. */
  lessFee?: boolean;
  fromMax: boolean;
}) {
  const b = useBackend();
  const client = useQueryClient();
  const { clear, masks } = useCreditAmounts(shown, fromMax);
  const flow = identity !== null && contact !== null ? contactPayFor(b, walletId, identity, contact) : null;
  useSyncExternalStore(flow?.subscribe ?? emptySubscribe, flow?.version ?? emptyVersion);
  const [confirmed, setConfirmed] = useState<ContactPayQuoteInfo | null>(null);
  const [accepted, setAccepted] = useState<string[]>([]);
  const [retrying, setRetrying] = useState(false);
  const active = flow !== null && source !== "core";
  const credits = active && blocked === null && settled && typeof duffs === "number" && duffs > 0 ? String(BigInt(duffs) * CREDITS_PER_DUFF) : null;
  const open = confirmed !== null || (flow !== null && (flow.step !== "confirm" || flow.running));
  const quote = useQuery({
    queryKey: ["contactPayQuote", walletId, identity, contact, source, credits, basis, recipientRevision, lessFee] as const,
    queryFn: () => {
      const quoted = (amount: number) => b.contactPayQuote(walletId, identity!, contact!, String(BigInt(amount) * CREDITS_PER_DUFF), source);
      return lessFee ? quoteLessFee(duffs!, quoted, (q) => BigInt(q.credits) + BigInt(q.feeCredits)) : quoted(duffs!);
    },
    enabled: credits !== null && !open,
    retry: false,
  });
  const hold = shieldedHold(useShieldedStatus(walletId).data);
  const problem = !active ? null : (blocked ?? (credits !== null && quote.isError ? (hasCode(quote.error, "platform.timeout") ? tNow("common.tookTooLong") : platformHoldText(quote.error, false) ?? fromErrorText(quote.error, credits, clear, source === "shielded" ? hold : null, masks)) : null));
  const q = credits !== null && quote.data && (lessFee || quote.data.credits === credits) && quote.data.source === source ? quote.data : null;
  const close = () => {
    setConfirmed(null);
    flow?.reset();
    void client.invalidateQueries({ queryKey: ["contactPayQuote", walletId, identity, contact] });
  };
  const retry = async () => {
    if (retrying) return;
    if (credits === null) return close();
    setRetrying(true);
    try {
      const result = await quote.refetch();
      if (result.isSuccess) {
        setConfirmed(result.data);
        flow?.reset();
      } else if (!contactsUpdatingNotice(result.error, true)) close();
    } finally {
      setRetrying(false);
    }
  };
  return {
    active,
    flow,
    confirmed,
    problem,
    /** The quote's refusal, while the amount it was asked for stands. */
    refused: credits !== null && quote.isError ? quote.error : null,
    incomplete: credits === null && blocked === null,
    ready: q !== null && !quote.isFetching && problem === null && !open,
    fee: q ? creditsToDuffs(q.feeCredits) : null,
    /** `acceptEarlier`: the earlier payments to them that the user was warned of. */
    review: (acceptEarlier: string[]) => {
      if (!q) return;
      setConfirmed(q);
      setAccepted(acceptEarlier);
    },
    accepted,
    close,
    retry,
    retrying,
  };
}

/** What tells two contacts of one name apart, under the name: the `@username`, or the identity's short
 * id; nothing when that is the name. */
const secondLine = (p: Payee): string => {
  const line = p.sub ?? shortId(p.contact);
  return line === p.name ? "" : line;
};

/** Confirm, then how the payment ended (the D-C5 Outcomes and Copy tables). */
export function BalancePaySheet({
  fromMax,
  flow,
  quote,
  payee,
  note,
  shown,
  onClose,
  retrying,
  onRetry,
  acceptEarlier,
  onReviewAgain,
}: {
  fromMax: boolean;
  flow: ContactPayFlow;
  quote: ContactPayQuoteInfo | null;
  payee: ReviewedPayee;
  note: string | null;
  shown: Shown;
  /** `paid`: the payment went or may have, so the form clears. */
  onClose: (paid: boolean) => void;
  retrying: boolean;
  onRetry: () => void;
  /** The earlier payments to them that the user was warned of (txids). */
  acceptEarlier: string[];
  /** Looks at the earlier payments anew, then reviews it again. */
  onReviewAgain: () => void;
}) {
  const t = useT();
  const sync = useShownSync(useBackend());
  const { clear, masks } = useCreditAmounts(shown, fromMax);
  const { step, outcome, settled } = flow;
  const name = payee.payee.name;
  const otherName = payee.other && payee.other.name !== name ? payee.other.name : null;
  const said = useSaidPayee(payee, flow.running);
  // A prompt still open when the sheet goes (a lock) is cancelled: the flow is not left running.
  useEffect(() => () => flow.grants.cancel(), [flow]);
  // A lost reply shows what the read after it settled, once it has; until then, that it is unknown.
  const lost = step === "lost";
  const state = lost ? (settled ?? "pending") : outcome?.state;
  const close = () => onClose((step === "done" || lost) && state !== undefined && state !== "notSent");
  // A payment sent: its Done, the close button, back and a drag all return to where Send was opened from.
  const finish = () => {
    close();
    if (state === "sent") leaveFinishedFlow();
  };
  const text = state ? outcomeText(state, name) : null;
  const otherText = state === "sent" && otherName !== null ? t("pay.contact.from.sent", { name: otherName }) : null;
  // A lost reply's result holds the room of the longest words it can come to (unknown, sent, not sent) from its
  // first frame, by either name, so settling changes only the words.
  const kept = lost
    ? (["pending", "sent", "notSent"] as const).flatMap((s) => [name, otherName].filter((n) => n !== null && (s !== state || n !== name)).map((n) => outcomeText(s, n!)))
    : [];
  const updating = step === "refused" ? contactsUpdatingNotice(flow.error, true, null, sync?.caughtUp !== true) : null;
  // A Shielded payment refused because one from before a restart may still go through: the user
  // may send anyway, as Transfer and a send from Shielded offer (DEC-1057).
  const unrecorded = step === "refused" && quote?.source === "shielded" && isCode(flow.error, SHIELDED_CODES.unrecordedSpend) ? quote : null;
  const reviewsAgain = refusedForEarlier(flow.error);
  // What a payment of `q` approves, as its review says it; Send anyway, asked from the refusal, says it too.
  const payeeWords = (q: ContactPayQuoteInfo) => ({
    head: t("components.pinStep.action.send", { amount: clear(q.credits) }),
    tail: secondLine(said) ? t("components.pinStep.tail.sendContact", { name: said.name, sub: secondLine(said) }) : t("components.pinStep.tail.send", { who: said.name }),
  });
  const confirmParts = (q: ContactPayQuoteInfo) => ({
    amount: clear(q.credits),
    source: sourceLabel(q.source),
    received: shown.withUnit(q.expectedDuffs),
    fee: clear(q.feeCredits),
  });
  return (
    <>
      <Sheet title={<KeepsRoom other={otherName && t("pay.contact.payTitle", { name: otherName })}>{t.rich("pay.contact.payTitle", { name: <span className="verbatim">{name}</span> })}</KeepsRoom>} width="small" testId="pay-balance-sheet" stepKey={step === "lost" ? undefined : step} stepHolds={step === "running"} grants={flow.grants} closable={!flow.running && !retrying} onClose={finish}>
        <div data-testid="pay-balance-body" data-step={step}>
          {step === "confirm" && quote && (
            <>
              <p className="pay-payee-names" data-testid="pay-balance-payee" {...summaryMark(payeeWords(quote).head, payeeWords(quote).tail)}>
                <span className="pay-payee-name"><KeepsRoom other={otherName}><bdi>{name}</bdi></KeepsRoom></span>
                <span className="contact-row-username"><KeepsRoom other={payee.other && secondLine(payee.other)}><bdi>{secondLine(payee.payee)}</bdi></KeepsRoom></span>
              </p>
              <p className="sheet-text" data-testid="pay-balance-confirm">
                <KeepsRoom other={otherName && t("pay.contact.from.confirm", { ...confirmParts(quote), name: otherName })}>
                  {t.rich("pay.contact.from.confirm", { ...confirmParts(quote), name: <span className="verbatim">{name}</span> })}
                </KeepsRoom>
              </p>
              <p className="sheet-text" data-testid="pay-balance-total">
                <KeepsRoom other={otherName && totalWords(quote, otherName, clear)}>{totalText(quote, name, clear)}</KeepsRoom>
              </p>
              <div className="sheet-actions">
                <DashButton variant="tintedGray" size="large" data-testid="pay-balance-cancel" disabled={flow.running} onClick={() => onClose(false)}>
                  {t("common.cancel")}
                </DashButton>
                <DashButton variant="filledBlue" size="large" data-testid="pay-balance-go" arm disabled={flow.running} onClick={() => void flow.pay(quote, note, acceptEarlier)}>
                  {t("pay.confirm.send")}
                </DashButton>
              </div>
            </>
          )}
          {step === "running" && (
            <div role="status" className="topup-running">
              <p className="topup-title">
                {t("pay.result.sending")}
                <span className="spinner" aria-hidden="true" />
              </p>
            </div>
          )}
          {(step === "done" || step === "lost") && state && text && (
            <div data-result-success={(state === "sent" && !lost) || undefined}>
              <div role="status" className="pay-balance-outcome-words">
                <div>
                  <p className="topup-title" data-testid="pay-balance-outcome-title" data-state={lost && settled === null ? "lost" : state}>
                    {text.title}
                  </p>
                  <p className="sheet-text" data-testid="pay-balance-outcome-text">
                    <KeepsRoom other={otherText}>{text.text}</KeepsRoom>
                  </p>
                </div>
                {kept.map((k, i) => (
                  <div key={i} className="pay-balance-outcome-kept" aria-hidden="true">
                    <p className="topup-title">{k.title}</p>
                    <p className="sheet-text">{k.text}</p>
                  </div>
                ))}
              </div>
              {state === "sent" && !lost && (
                <DetailsPanel testId="pay-balance-details" summary={t("transfer.outcome.details")}>
                  <div className="transfer-outcome-details">
                    <DashButton variant="tintedBlue" size="medium" data-testid="pay-balance-show" onClick={() => {
                      close();
                      openActivity();
                    }}>
                      {t("pay.result.show")}
                    </DashButton>
                  </div>
                </DetailsPanel>
              )}
              <div className="sheet-actions">
                {(state === "pending" || lost) && (
                  <DashButton variant="tintedGray" size="large" data-testid="pay-balance-show" onClick={() => {
                    close();
                    openActivity();
                  }}>
                    {t("pay.result.show")}
                  </DashButton>
                )}
                <DashButton variant="filledBlue" size="large" data-testid="pay-balance-done" data-result-action={state === "sent" && !lost ? "" : undefined} onClick={finish}>
                  {state === "sent" ? t("transfer.outcome.done") : state === "notSent" ? t("pay.result.back") : t("pay.result.close")}
                </DashButton>
              </div>
            </div>
          )}
          {updating && (
            <>
              <p className="contacts-hint card-l1 pay-banner is-updating" role="status" data-testid="pay-balance-updating">
                {updating.text}
              </p>
              <div className="sheet-actions">
                <DashButton variant="tintedGray" size="large" data-testid="pay-balance-close" disabled={retrying} onClick={() => onClose(false)}>
                  {t("pay.result.close")}
                </DashButton>
                <DashButton variant="filledBlue" size="large" data-testid="pay-balance-retry" disabled={retrying} onClick={onRetry}>
                  {t("pay.notice.tryAgain")}
                </DashButton>
              </div>
            </>
          )}
          {step === "refused" && !updating && (
            <>
              <p className="form-problem" role="alert" data-testid="pay-balance-refusal">
                {fromErrorText(flow.error, quote?.credits ?? null, clear, null, masks)}
                <ArrivalSeen walletId={flow.walletId} txid={arrivedAfterAll(flow.error)} />
              </p>
              <p className="sheet-text">{t("pay.contact.nothingPaid")}</p>
              {unrecorded && <p className="sheet-text" data-testid="pay-balance-unrecorded">{SHIELDED_COPY.unrecorded.text}</p>}
              <div className="sheet-actions">
                <DashButton variant={unrecorded || reviewsAgain ? "tintedGray" : "filledBlue"} size="large" data-testid="pay-balance-close" onClick={() => onClose(false)}>
                  {t("pay.result.close")}
                </DashButton>
                {reviewsAgain && (
                  <DashButton variant="filledBlue" size="large" data-testid="pay-balance-review-again" onClick={() => (onClose(false), onReviewAgain())}>
                    {t("pay.form.review")}
                  </DashButton>
                )}
                {unrecorded && (
                  <DashButton variant="filledBlue" size="large" data-testid="pay-balance-anyway" arm onClick={() => void flow.pay(unrecorded, note, acceptEarlier, true, payeeWords(unrecorded))}>
                    {SHIELDED_COPY.unrecorded.go.send}
                  </DashButton>
                )}
              </div>
            </>
          )}
        </div>
      </Sheet>
      <GrantSheet grants={flow.grants} />
    </>
  );
}
