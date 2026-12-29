import { useCallback, useEffect, useId, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { CREDITS_PER_DUFF } from "../api/pending";
import { useT } from "../i18n";
import { CopyValue, DetailRow } from "./detail";
import { DetailsSheet } from "./DetailsSheet";
import { usePhoneAmount, type PhoneAmount } from "./phoneAmount";
import { useDismiss, useMeasure } from "./sheetPopover";
import { summaryMark } from "./stepSummary";
import "./transfer-summary.css";

/** The room from the visible top of `el`'s sheet body (or its parent) down to the inside of `el`'s top edge,
 * and the same room with the body scrolled to its top. A panel above `el` that covers the visible room covers it
 * exactly, so it neither leaves the dialog nor grows it. */
function roomAbove(el: HTMLElement): { visible: number; laid: number } {
  const area = el.closest(".sheet-body") ?? el.parentElement;
  if (!area) return { visible: 0, laid: 0 };
  const visible = el.getBoundingClientRect().top + el.clientTop - area.getBoundingClientRect().top;
  return { visible, laid: visible + area.scrollTop };
}

const roomStyle = (room: number) => ({ "--room": `${room}px` }) as CSSProperties;

/** The height a Details panel gets at least, when its content is taller, before what is left scrolls. */
const PANEL_MIN = 160;

/** A result's or a review's Details: the toggle stays where it is, and the panel opens over everything above
 * it in the dialog, so nothing moves. Closed, the panel is laid out but hidden, so its height is known: where
 * the room above is shorter than the panel needs (up to `PANEL_MIN`), the toggle keeps the difference above it
 * from the start. Escape, a press outside or focus leaving closes it. */
export function DetailsPanel({ summary, children, testId }: { summary: ReactNode; children: ReactNode; testId?: string }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const [fit, setFit] = useState({ room: 0, reserve: 0 });
  const anchor = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  useDismiss(open, setOpen, anchor, toggle);
  const measure = useCallback(() => {
    const [a, p, c] = [anchor.current, panel.current, content.current];
    // A review hidden under a PIN step (no boxes) has nothing to measure, nor one whose sheet travels to this step's
    // height (sheetMorph.ts `stepTravels`): it was measured as the step came, before its travel took hold.
    if (!a || !p || !c || a.getClientRects().length === 0 || a.closest("[data-step-travel]")) return;
    const room = roomAbove(a);
    const gap = a.getBoundingClientRect().top + a.clientTop - p.getBoundingClientRect().bottom;
    const short = Math.min(c.offsetHeight + p.offsetHeight - p.clientHeight, PANEL_MIN) + gap - room.laid;
    setFit((prev) => {
      const reserve = short > 0.5 ? prev.reserve + Math.ceil(short) : prev.reserve;
      return Math.abs(prev.room - room.visible) < 0.5 && reserve === prev.reserve ? prev : { room: room.visible, reserve };
    });
  }, []);
  useMeasure(measure, anchor, content);
  return (
    <div ref={anchor} className="disclosure card-l1 transfer-summary-disclosure" style={fit.reserve ? { marginBlockStart: fit.reserve } : undefined} data-testid={testId}>
      <button ref={toggle} type="button" id={`${id}-toggle`} className="disclosure-toggle" aria-expanded={open} aria-controls={`${id}-panel`} data-testid={testId && `${testId}-toggle`} onClick={() => setOpen(!open)}>
        {summary}
      </button>
      <div ref={panel} id={`${id}-panel`} className="details-panel" role="region" aria-labelledby={`${id}-toggle`} tabIndex={0} data-open={open || undefined} inert={!open} style={roomStyle(fit.room)} data-testid={testId && `${testId}-panel`}>
        <div ref={content} className="details-panel-content">{children}</div>
      </div>
    </div>
  );
}

/** The Core fee a Platform withdrawal's payout pays out of `credits`: what is left of them after `expectedDuffs` arrive. */
export const payoutFeeCredits = (credits: string, expectedDuffs: number): bigint =>
  BigInt(credits) - BigInt(expectedDuffs) * CREDITS_PER_DUFF;

export type FeeBound = "exact" | "about" | "atMost";
/** One fee of a review. `bound`: the fee is an estimate, or a limit the charge stays within. */
export type ReviewFee = { label: string; credits: bigint; testId?: string; bound?: FeeBound };
export type ReviewSource = "core" | "platform" | "shielded" | "mixed" | "identity";
type Bound = "exact" | "about" | "atLeast";

const duffsOf = (credits: bigint) => credits / CREDITS_PER_DUFF;

/** What leaves, in whole duffs: rounded up, so it never reads below what the authorisation binds, but never
 * above the balance it is taken from (`balance`, in credits, shown rounded down). The two rules cannot both
 * hold for an amount within a duff of a balance that holds part of a duff (a Max, or a typed amount that
 * comes to the same): it reads as that balance, up to 999 credits below what it binds. */
export function takenDuffs(taken: bigint, balance?: bigint): bigint {
  const up = (taken + CREDITS_PER_DUFF - 1n) / CREDITS_PER_DUFF;
  return balance !== undefined && taken <= balance && up > duffsOf(balance) ? duffsOf(balance) : up;
}

/** The review's figures in whole duffs, so what is shown adds up: what leaves less the fees is what
 * arrives, to the duff. What leaves rounds up, so the Total never reads below what the authorisation
 * binds (a cap, or an exact debit with part of a duff); what arrives rounds down; the fees are their
 * difference. Each fee of the breakdown rounds down; when the fees make up the difference exactly in
 * credits, the last fee with part of a duff (else the last fee) takes the rounding, so the breakdown adds
 * up to the fees line. Fees that do not make up the difference are shown as they are, never bent to fit.
 * One exception, where the two rules cannot both hold: what leaves never reads above the balance it is
 * taken from (`balance`, shown rounded down). Any Total within a duff of a balance with part of a duff,
 * a Max among them, reads as that balance, up to 999 credits below what it binds. */
export function reviewDuffs(taken: bigint, fees: readonly bigint[], received: bigint, balance?: bigint): { taken: bigint; fees: bigint[]; feesTotal: bigint; received: bigint } {
  const d = { taken: takenDuffs(taken, balance), fees: fees.map(duffsOf), feesTotal: 0n, received: duffsOf(received) };
  d.feesTotal = d.taken - d.received;
  const exact = fees.every((f) => f >= 0n) && received >= 0n && fees.reduce((a, f) => a + f, 0n) === taken - received;
  let part = -1;
  fees.forEach((f, i) => {
    if (f % CREDITS_PER_DUFF !== 0n) part = i;
  });
  const at = part >= 0 ? part : d.fees.length - 1;
  if (exact && at >= 0) {
    const fee = d.feesTotal - d.fees.reduce((a, f, i) => (i === at ? a : a + f), 0n);
    if (fee >= 0n) d.fees[at] = fee;
  }
  return d;
}

/** The fees' bound: an estimate if any fee is one (their sum is then no limit), else a limit if any fee is one. */
export const feesBound = (fees: readonly ReviewFee[]): FeeBound =>
  fees.some((f) => f.bound === "about") ? "about" : fees.some((f) => f.bound === "atMost") ? "atMost" : "exact";

/** A fees line as shown: its label, every fee in whole duffs, and the breakdown when there is more than one. */
export interface FeeLineData {
  label: string;
  total: bigint;
  parts: readonly { label: string; duffs: bigint; testId?: string }[];
  /** The total's bound (a phone says it by the figure, not the label); exact when absent. */
  bound?: FeeBound;
}

/** A fee that was paid, in duffs, as a fees line. */
export const paidFee = (label: string, duffs: number, testId?: string): FeeLineData =>
  ({ label, total: BigInt(duffs), parts: [{ label, duffs: BigInt(duffs), testId }] });

const confirmedLines = new WeakMap<object, { key: unknown; line: FeeLineData }>();

/** The fees line the review of `owner`'s `key` (its request) last showed: what its result repeats. */
export function confirmedFees(owner: object, key: unknown): FeeLineData | null {
  const kept = confirmedLines.get(owner);
  return kept && kept.key === key ? kept.line : null;
}

/** One line with every fee: a single fee under its own label; more than one under "Fees", the breakdown a
 * click (or Enter or Space) away. In a window the breakdown opens over the rows above the line, so nothing
 * moves: Escape (wherever focus is), a press outside or focus leaving closes it, and Escape gives focus back
 * to the line. A phone opens it as its own sheet. */
export function FeeLine({ line, duffs, testId }: { line: FeeLineData; duffs: (duffs: number) => string; testId: string }) {
  const phone = usePhoneAmount(true);
  return phone ? <PhoneFeeLine line={line} phone={phone} testId={testId} /> : <WindowFeeLine line={line} duffs={duffs} testId={testId} />;
}

/** A phone's figure for money leaving the wallet: every duff, trailing zeros trimmed, "≈" before a real
 * estimate. A limit's label says "up to". */
export function phoneFigure(duffs: number, bound: FeeBound, phone: PhoneAmount, approx: (amount: string) => string): string {
  const whole = phone(duffs).whole;
  return bound === "about" ? approx(whole) : whole;
}

/** Every fee of `line` exactly, and their total: a phone's Fees sheet, and its result's Details. */
export function FeeParts({ line, duffs, testId }: { line: FeeLineData; duffs: (duffs: number) => string; testId: string }) {
  const many = line.parts.length > 1;
  return (
    <dl className="detail-list card-l1 review-summary-rows review-fee-sheet-parts" data-testid={testId}>
      {line.parts.map((part) => (
        <div key={part.label} className="detail-row">
          <dt className="detail-label">{part.label}</dt>
          <dd className="detail-value"><bdi dir="ltr" data-testid={part.testId}>{duffs(Number(part.duffs))}</bdi></dd>
        </div>
      ))}
      {many && (
        <div className="detail-row review-fee-parts-total">
          <dt className="detail-label">{line.label}</dt>
          <dd className="detail-value"><bdi dir="ltr">{duffs(Number(line.total))}</bdi></dd>
        </div>
      )}
    </dl>
  );
}

/** A phone's fees line: one row, "Fee" or "Fees" and the exact total, label and figure as every row of the review.
 * With more than one fee, the breakdown is the review's Details, under the rows, as on Send (`ReviewSummary`). */
function PhoneFeeLine({ line, phone, testId }: { line: FeeLineData; phone: PhoneAmount; testId: string }) {
  const t = useT();
  const bound = line.bound ?? "exact";
  const many = line.parts.length > 1;
  const label = bound === "atMost" ? line.label : many ? t("transfer.review.rows.fees.exact") : t("transfer.review.rows.fee");
  const value = phoneFigure(Number(line.total), bound, phone, (amount) => t("transfer.review.approx", { amount }));
  return (
    <div className="detail-row review-summary-fees" data-testid={`${testId}-fees`} data-phone="">
      <dt className="detail-label">{label}</dt>
      <dd className="detail-value">
        <bdi dir="ltr" data-testid={many ? `${testId}-fees-total` : line.parts[0]?.testId}>{value}</bdi>
      </dd>
    </div>
  );
}

/** A window's fees line: the breakdown a click away, over the rows above it. */
function WindowFeeLine({ line, duffs, testId }: { line: FeeLineData; duffs: (duffs: number) => string; testId: string }) {
  const t = useT();
  const id = useId();
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const popover = useRef<HTMLDivElement>(null);
  const shown = (v: bigint) => duffs(Number(v));
  const single = line.parts.length === 1 ? line.parts[0] : null;
  useDismiss(open, setOpen, anchor, toggle);
  useEffect(() => {
    if (open) popover.current?.scrollIntoView?.({ block: "nearest" });
  }, [open]);
  return (
    <div className="detail-row review-summary-fees" data-testid={`${testId}-fees`}>
      <dt className="detail-label">{line.label}</dt>
      <dd className="detail-value" ref={anchor}>
        {single ? (
          <bdi dir="ltr" data-testid={single.testId}>{shown(line.total)}</bdi>
        ) : (
          <>
            <button ref={toggle} type="button" className="review-fee-toggle" data-testid={`${testId}-fees-toggle`} aria-expanded={open} aria-controls={`${id}-parts`} aria-label={t("transfer.review.feesLine", { label: line.label, amount: shown(line.total) })} onClick={() => setOpen(!open)}>
              <bdi dir="ltr" data-testid={`${testId}-fees-total`}>{shown(line.total)}</bdi>
            </button>
            <div ref={popover} id={`${id}-parts`} className="review-fee-popover" role="group" aria-label={line.label} tabIndex={-1} hidden={!open} data-testid={`${testId}-fees-parts`}>
              <dl className="review-fee-parts">
                {line.parts.map((part) => (
                  <div key={part.label} className="detail-row review-fee-part">
                    <dt className="detail-label">{part.label}</dt>
                    <dd className="detail-value"><bdi dir="ltr" data-testid={part.testId}>{shown(part.duffs)}</bdi></dd>
                  </div>
                ))}
              </dl>
            </div>
          </>
        )}
      </dd>
    </div>
  );
}

/** The verb a PIN step over a review says it approves with (`ReviewSummary`'s `action`). */
export type ReviewAction = "send" | "shield" | "unshield" | "topUp" | "withdraw" | "move" | "return";
const ACTION_BY_BOUND = { exact: "action", about: "actionAbout", atLeast: "actionAtLeast" } as const;

/** A move's or a send's review: what arrives as its one headline, then From and To, one line with every
 * fee (its breakdown a click away when there is more than one), and the total that leaves From. Total less
 * the fees is what arrives, to the duff. */
export function ReviewSummary({
  testId, source, destination, destinationId, destinationVerbatim = false, address, addressId, received, receivedId, receivedBound = "exact",
  recipient = false, fees, taken, takenId, takenBound = "exact", binds = true, takenFrom, duffs, details, more, remember, action,
}: {
  testId: string;
  source: ReviewSource;
  /** To's name. Without one (a payout or send to an outside address) To is the address alone, shown in full. */
  destination?: string;
  destinationId?: string;
  /** To's name is a username: shown in its own characters. */
  destinationVerbatim?: boolean;
  address?: string;
  addressId?: string;
  /** What arrives, in credits. */
  received: bigint;
  receivedId?: string;
  receivedBound?: Bound;
  /** A send: someone else receives. */
  recipient?: boolean;
  fees: readonly ReviewFee[];
  /** What leaves `source`, fees included, in credits. */
  taken: bigint;
  takenId?: string;
  takenBound?: FeeBound;
  /** The Total is what the authorisation binds (exact, or the grant's cap "up to"): marked
   * `review-summary-total`, the figure a confirmation repeats. Where Platform may take more than the cap
   * (its metered fee has none), the Total is an estimate and unmarked. */
  binds?: boolean;
  /** The balance what leaves is taken from, in credits: the Total never reads above it as shown. */
  takenFrom?: bigint;
  /** Duffs as shown (the display unit, or masked). */
  duffs: (duffs: number) => string;
  /** Rows under To (a memo). */
  details?: ReactNode;
  /** What a phone's Details sheet shows besides every fee (a window shows it its own way): one Details, never two. */
  more?: ReactNode;
  /** Keep the fees line for the result of `owner`'s `key` (`confirmedFees`). */
  remember?: { owner: object; key: unknown };
  /** What a PIN step over this review says it approves (components/stepSummary.tsx): this verb with
   * what arrives as the review bounds it, and To as the review names it. */
  action?: ReviewAction;
}) {
  const t = useT();
  const phone = usePhoneAmount(true);
  const d = reviewDuffs(taken, fees.map((f) => f.credits), received, takenFrom);
  const shown = (v: bigint) => duffs(Number(v));
  // A phone shows a review's money exactly too, trailing zeros trimmed; its caption bounds what arrives.
  const hero = (v: bigint) => (phone ? phone(Number(v)).whole : shown(v));
  const total = (v: bigint) => (phone ? phoneFigure(Number(v), takenBound, phone, (amount) => t("transfer.review.approx", { amount })) : shown(v));
  const totalLabel = phone && takenBound !== "atMost" ? "transfer.review.rows.total" : takenBound === "about" ? "transfer.review.rows.totalAbout" : takenBound === "atMost" ? "transfer.review.rows.totalAtMost" : "transfer.review.rows.total";
  const who = recipient ? "recipient" : "you";
  const line: FeeLineData = {
    label: fees.length === 1 ? fees[0].label : t(`transfer.review.rows.fees.${feesBound(fees)}`),
    total: d.feesTotal,
    parts: fees.map((f, i) => ({ label: f.label, duffs: d.fees[i], testId: f.testId })),
    bound: feesBound(fees),
  };
  const lineKey = `${line.label}|${line.total}|${line.parts.map((p) => `${p.label}:${p.duffs}`).join(",")}`;
  useEffect(() => {
    if (remember) confirmedLines.set(remember.owner, { key: remember.key, line });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [remember?.owner, remember?.key, lineKey]);
  return (
    <section className="review-summary" data-testid={testId} {...(action && summaryMark(t(`components.pinStep.${ACTION_BY_BOUND[receivedBound]}.${action}`, { amount: hero(d.received) }), destination || address ? t(`components.pinStep.tail.${action}`, { who: destination || address! }) : ""))}>
      <div className="review-summary-hero">
        <p className="review-summary-caption">{t(`transfer.review.hero.${who}.${receivedBound}`)}</p>
        <p className="review-summary-amount">
          <bdi dir="ltr" data-testid={receivedId}>{hero(d.received)}</bdi>
        </p>
      </div>
      <dl className="detail-list card-l1 review-summary-rows" data-testid={`${testId}-rows`}>
        <DetailRow label={t("transfer.review.rows.from")}>{source === "mixed" || source === "identity" ? t(`transfer.review.sources.${source}`) : t(`transfer.pools.${source}`)}</DetailRow>
        <DetailRow label={t("transfer.review.rows.to")}>
          <span className="review-summary-to">
            {destination && <span className={destinationVerbatim ? "verbatim" : undefined} data-testid={destinationId}>{destination}</span>}
            {address && <span className={`verbatim${destination ? " review-summary-address" : ""}`} data-testid={addressId}><CopyValue value={address} action={t("components.review.copyAddress")} truncate={!!destination} mono /></span>}
          </span>
        </DetailRow>
        {details}
        {fees.length > 0 && <FeeLine line={line} duffs={duffs} testId={testId} />}
        <div className={`detail-row ${binds ? "review-summary-total" : "review-summary-sum"}`}>
          <dt className="detail-label">{t(totalLabel)}</dt>
          <dd className="detail-value"><bdi dir="ltr" data-testid={takenId}>{total(d.taken)}</bdi></dd>
        </div>
      </dl>
      {/* A phone: every fee in its own sheet, from the review's Details row under the card, as Send's. */}
      {phone && (line.parts.length > 1 || more) && (
        <DetailsSheet label={t("transfer.outcome.details")} testId={`${testId}-details`}>
          {line.parts.length > 1 && <FeeParts line={line} duffs={(v) => phone(v).whole} testId={`${testId}-fees-parts`} />}
          {more}
        </DetailsSheet>
      )}
    </section>
  );
}
