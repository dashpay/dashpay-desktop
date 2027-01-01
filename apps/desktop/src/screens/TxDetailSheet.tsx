// Transaction detail sheet (UX-SPEC §4.9, C23 medium): iOS TxDetail header with the dash-qt
// facts (research 02 §4.6), the label editor, and Abandon / Resend where they apply (U-03 D15). With prices
// (MP-01), what the payment was worth when first seen (its stamp, rates-engine §6) and its value now.

import { DetailsSheet } from "../components/DetailsSheet";
import { SelectMenu } from "../components/SelectMenu";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { hasCode, isAppError } from "../api/backend";
import { errorMessage } from "../api/errorText";
import type { NetworkKind, NetworkInfo, TaxCategoryName, TxCounterparty, TxDetailExtrasInfo, TxDetails, TxRow, TxStatusInfo, TxTypeName, WalletSummary, TxFiat } from "../api/generated/types";
import { keys, useBackend, useDexOrders, useGiftCardPayments, usePlatformActivity, useShieldedHistory, useShieldedStatus, useTxDetail, useTxDetailExtras } from "../api/queries";
import { creditsToDuffs } from "../api/pending";
import { useRestoredGate } from "../api/restoreGate";
import { navigate, ui, useUi } from "../app/ui";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { AmountText, DashButton, Icon } from "../components/basics";
import { CompactOnly } from "../components/adaptive";
import { AmountPlaceholder, LoadingState } from "../components/history";
import { Sheet } from "../components/sheet";
import { CopyValue, DetailRow } from "../components/detail";
import { findContact } from "../contacts/model";
import { AssetIcon } from "../dex/AssetIcon";
import { sellUnconfirmed } from "../dex/expiry";
import { dexOrderRowTitle, dexOrdersByTxid, normalizeDexTxid, orderShown } from "../dex/link";
import { SwapAmounts } from "../dex/SwapAmounts";
import { GiftLogo } from "../history/GiftLogo";
import { droppedLine, invalidSourceDetail, recipientOf } from "../history/dropped";
import { arrivalGap, detailArrived, detailRow, giftCardTitle, isPlatformFund, platformFundId } from "../history/sourceRows";
import { useShieldLocks } from "../history/shieldLocks";
import { useArrivalReads } from "../history/arrivals";
import { usePayoutNames } from "../history/payoutNames";
import { recordUnreadableText, unreadableWallet } from "../history/recordUnreadable";
import { contactListQuery, useContactsOwner } from "../contacts/queries";
import { EarlierAnswer } from "./pay/EarlierPayment";
import { importLegacyNotes, legacyNote, noteFits, forgetLegacyNote, MAX_NOTE_CHARS } from "../history/notes";
import { defaultTaxClass, TAX_CATEGORIES, taxClassTitle, txNotesKey, useTxNotes } from "../history/taxCategory";
import { FiatLine, timeText, useFiat } from "../fiat/rates";
import { useDisplay } from "../format/display";
import { phoneDigits } from "../format/homeBalance";
import { t, useT } from "../i18n";
import { explorerUrl } from "../format/explorer";
import { fiatText } from "../format/fiat";
import { Avatar } from "./contacts/Avatar";
import { orderMoney } from "./giftCards/model";
import { useProviderName } from "./giftCards/ProviderIdentity";
import { contactHandle, contactLetters, contactName, detailDate, detailWhat, detailWhatNode, detailWho, figureType, isProblem, lockArrived, rowDate, shortAddress, shownAmount, txIcon } from "../format/tx";
import { DETAIL_ICON } from "../components/txDetailIcon";
import { currentPage } from "../app/currentPage";

/** Plain-language status for the detail sheet; dash-qt's raw string stays in engine/CSV data. The
 * engine keeps `instantLocked` set once a block confirms the transaction, so only an unconfirmed
 * row reads as InstantSend (the activity row's word for it). A count of confirmations is technical
 * and stays in the folded details. */
export function statusText(s: TxStatusInfo): string {
  if (s.dropped) return t("activity.status.droppedLabel");
  switch (s.kind) {
    case "abandoned":
      return t("activity.detail.status.abandoned");
    case "conflicted":
      return t("activity.detail.status.conflicted");
    case "notAccepted":
      return t("activity.detail.status.notAccepted");
    case "unconfirmed":
      return t(s.instantLocked ? "activity.detail.status.instantSend" : "activity.detail.status.waiting");
    case "immature":
      return t("activity.detail.status.maturing");
    case "confirming":
    case "confirmed":
      return t("activity.detail.status.confirmed");
  }
}

/** A phone's status (A-55): the list's words, Pending while it waits and Confirmed once final, an
 * InstantSend lock included; `tone` gives its colour: blue in progress, green final, red a problem. */
export function phoneStatus(s: TxStatusInfo): { text: string; tone: "progress" | "final" | "problem" } {
  if (s.dropped || isProblem(s)) return { text: statusText(s), tone: "problem" };
  if (s.kind === "unconfirmed") return s.instantLocked ? { text: statusText({ ...s, kind: "confirmed" }), tone: "final" } : { text: t("activity.sourceDetail.status.pending"), tone: "progress" };
  if (s.kind === "immature") return { text: statusText(s), tone: "progress" };
  return { text: statusText(s), tone: "final" };
}

/** Opens the transaction on Insight in the system browser. The app builds the URL from its own
 * network; this only asks, and only when this network has a page. A failure stays on the sheet. */
function ExplorerButton({ txid, kind, row = false }: { txid: string; kind: NetworkKind; row?: boolean }) {
  const t = useT();
  const backend = useBackend();
  const [problem, setProblem] = useState<string | null>(null);
  const [opening, setOpening] = useState(false);
  if (!explorerUrl(kind, txid)) return null;
  const open = () => {
    setProblem(null);
    setOpening(true);
    void backend
      .openTxInExplorer(txid)
      .catch(() => setProblem(t("activity.detail.explorerFailed")))
      .finally(() => setOpening(false));
  };
  const label = t(opening ? "activity.detail.openingExplorer" : "activity.detail.openExplorer");
  return (
    <>
      {row ? (
        <button type="button" className="tx-detail-link" data-testid="tx-detail-explorer-row" disabled={opening} onClick={open}>
          {label}
          <Chevron />
        </button>
      ) : (
        <button type="button" className="tx-detail-explorer" data-testid="tx-detail-explorer" disabled={opening} onClick={open}>
          {label}
        </button>
      )}
      {problem && (
        <p className="field-error" role="alert" data-testid={row ? "tx-detail-explorer-row-error" : "tx-detail-explorer-error"}>
          {problem}
        </p>
      )}
    </>
  );
}

function Chevron() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true" className="tx-detail-link-chevron">
      <path d="M6 3.5 10.5 8 6 12.5" />
    </svg>
  );
}

/** A phone's links under the facts: the explorer and the OS share sheet, each a row. A window keeps
 * the explorer link under the amount and has no share sheet. */
function DetailLinks({ txid, kind, children }: { txid: string; kind: NetworkKind; children?: ReactNode }) {
  const t = useT();
  const url = explorerUrl(kind, txid);
  const canShare = device.info.capabilities.share;
  if (!url && !canShare && !children) return null;
  return (
    <ul className="compact-only tx-detail-links card-l1" role="list" data-testid="tx-detail-links">
      {url && (
        <li>
          <ExplorerButton txid={txid} kind={kind} row />
        </li>
      )}
      {canShare && (
        <li>
          <button
            type="button"
            className="tx-detail-link"
            data-testid="tx-detail-share"
            onClick={() => void device.share({ title: t("activity.detail.shareTitle"), text: txid, url: url ?? undefined })}
          >
            {t("activity.detail.share")}
            <Chevron />
          </button>
        </li>
      )}
      {children && <li>{children}</li>}
    </ul>
  );
}

/** The confirmation count, for the folded details. Nothing while there are none, so the sheet
 * never says "0" or "unconfirmed". */
export function confirmationDetail(s: TxStatusInfo): string | null {
  if (s.kind !== "confirming" && s.kind !== "confirmed" && s.kind !== "immature") return null;
  const facts = [
    s.confirmations > 0 && t("activity.detail.confirmationCount", { count: s.confirmations }),
    s.kind === "immature" && s.maturesIn !== null && t("activity.detail.availableIn", { count: s.maturesIn }),
  ].filter(Boolean);
  return facts.length > 0 ? facts.join(" · ") : null;
}

/** "$12.34 when received": the amount at the price it was first seen with, in that price's own
 * currency; nothing when it has no stamp. */
function FiatThen({ stamp, duffs, sent, internal, locale }: { stamp: TxFiat; duffs: number; sent: boolean; internal: boolean; locale: string | undefined }) {
  const t = useT();
  const value = fiatText(duffs, stamp.price, stamp.currency, locale);
  if (value === null) return null;
  const date = new Date(stamp.rateAt * 1000).toLocaleDateString(locale, { year: "numeric", month: "short", day: "numeric" });
  return (
    <span className="tx-detail-fiat-then" data-testid="tx-detail-fiat-then" title={t("activity.detail.priceFrom", { date, time: timeText(stamp.rateAt, locale), source: t(`activity.detail.priceSources.${stamp.source}`) })}>
      {t(internal ? "activity.detail.fiatAtTheTime" : sent ? "activity.detail.fiatWhenSent" : "activity.detail.fiatWhenReceived", { value })}
    </span>
  );
}

/** The transaction's label (QT-093): saved on Save, cleared when empty. */
function LabelEditor({ walletId, txid, label }: { walletId: string; txid: string; label: string | null }) {
  const t = useT();
  const b = useBackend();
  // A phone edits in place: the field saves when it loses focus or on Done, with no Save button.
  const inPlace = useCompact();
  const client = useQueryClient();
  const id = useId();
  // What is typed, over the stored label: a label saved as the sheet closed reads back when it reopens.
  const [draft, setText] = useState<string | null>(null);
  const text = draft ?? label ?? "";
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const changed = text.trim() !== (label ?? "");
  // A phone's sheet can close (back, Escape) with no blur: what was typed is saved then.
  const pending = useRef<(() => void) | null>(null);
  pending.current = inPlace && changed && !busy ? () => void save() : null;
  useEffect(() => () => pending.current?.(), []);
  const save = async () => {
    setBusy(true);
    setProblem(null);
    try {
      await b.setTxLabel(walletId, txid, text.trim() || null);
      await client.invalidateQueries({ queryKey: keys.historyAll(walletId) });
      await client.invalidateQueries({ queryKey: keys.txDetail(walletId, txid) });
      device.haptic("success");
    } catch (e) {
      setProblem(errorMessage(e));
      device.haptic("error");
    } finally {
      setBusy(false);
    }
  };
  return (
    <form
      className="tx-notes-field"
      data-testid="tx-detail-label"
      onSubmit={(e) => {
        e.preventDefault();
        if (changed && !busy) void save();
      }}
    >
      {/* A phone has one note on a transaction: this label (Activity's title, search, exports). */}
      <label htmlFor={id}>{inPlace ? t("activity.label.note") : t("activity.label.title")}</label>
      <input
        id={id}
        data-testid="tx-label-input"
        value={text}
        autoComplete="off"
        enterKeyHint="done"
        placeholder={inPlace ? t("activity.label.notePlaceholder") : t("activity.label.placeholder")}
        onChange={(e) => setText(e.target.value)}
        onBlur={() => inPlace && changed && !busy && void save()}
      />
      <DashButton type="submit" variant="tintedBlue" size="small" data-testid="tx-label-save" disabled={!changed || busy}>
        {t("activity.label.save")}
      </DashButton>
      {problem && (
        <span className="field-error" role="alert">
          {problem}
        </span>
      )}
    </form>
  );
}

/** The private note, kept in the wallet's store and its backups. A note the web view still holds
 * from an earlier version moves in as the sheet opens (history/notes.ts), never over a stored one. */
function NoteEditor({ walletId, txid }: { walletId: string; txid: string }) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const id = useId();
  const inPlace = useCompact();
  const notes = useTxNotes(walletId);
  const stored = notes.data?.get(txid)?.note ?? "";
  const [legacy, setLegacy] = useState(() => legacyNote(walletId, txid));
  const [draft, setDraft] = useState<string | null>(null);
  const [state, setState] = useState<"idle" | "saving" | "saved" | "failed">("idle");
  const loaded = notes.data !== undefined;
  const legacyMoves = legacy !== null && !stored && noteFits(legacy);
  // A note the wallet will not take stays on this device: shown as it is, never written over.
  const earlier = loaded && legacy?.trim() && legacy !== stored && !legacyMoves ? legacy : null;
  const text = draft ?? (loaded ? stored || (legacyMoves ? legacy : "") : "");
  useEffect(() => {
    if (!loaded || !legacyMoves) return;
    void importLegacyNotes(b, walletId, () => Promise.resolve(true), txid)
      .then(() => client.invalidateQueries({ queryKey: txNotesKey(walletId) }))
      .catch(() => undefined);
  }, [b, client, walletId, txid, loaded, legacyMoves]);
  const changed = loaded && text.trim() !== stored;
  const canSave = changed && state !== "saving";
  const persist = (value: string) =>
    b.setTxNote(walletId, txid, value.trim() || null).then(() => client.invalidateQueries({ queryKey: txNotesKey(walletId) }));
  const save = async (value: string) => {
    setState("saving");
    try {
      await persist(value);
      setDraft((d) => (d === value ? null : d));
      setState("saved");
      device.haptic("success");
    } catch {
      setState("failed");
      device.haptic("error");
    }
  };
  // A phone's sheet can close (back, Escape) with no blur: what was typed is saved then.
  const pending = useRef<(() => void) | null>(null);
  pending.current = inPlace && canSave ? () => void persist(text).catch(() => undefined) : null;
  useEffect(() => () => pending.current?.(), []);
  // A phone edits one note, the label; a private note already written shows here as it is.
  if (inPlace) {
    if (!text.trim()) return null;
    return (
      <div className="tx-notes-field" data-testid="tx-detail-note">
        <span className="tx-notes-head">{t("activity.note.title")}</span>
        <p className="tx-note-readonly" data-testid="tx-note-text">
          {text}
        </p>
      </div>
    );
  }
  return (
    <form
      className="tx-notes-field"
      data-testid="tx-detail-note"
      onSubmit={(e) => {
        e.preventDefault();
        if (canSave) void save(text);
      }}
    >
      <span className="tx-notes-head">
        <label htmlFor={id}>{t("activity.note.title")}</label>
        {state === "saved" && !changed && (
          <span className="placeholder-note" role="status" data-testid="tx-note-saved">
            {t("activity.note.saved")}
          </span>
        )}
      </span>
      <textarea
        id={id}
        data-testid="tx-note-input"
        value={text}
        disabled={!loaded}
        maxLength={MAX_NOTE_CHARS}
        placeholder={t("activity.note.placeholder")}
        rows={3}
        onChange={(e) => {
          setDraft(e.target.value);
          setState("idle");
        }}
        onBlur={() => {
          if (inPlace && canSave) void save(text);
        }}
      />
      <DashButton type="submit" variant="tintedBlue" size="small" data-testid="tx-note-save" disabled={!canSave}>
        {t("activity.note.save")}
      </DashButton>
      {(state === "failed" || notes.isError) && (
        <span className="field-error" role="alert" data-testid="tx-note-error">
          {t("activity.note.failed")}
        </span>
      )}
      {earlier !== null && (
        <div className="tx-note-earlier" data-testid="tx-note-earlier">
          <span className="tx-notes-head">{t("activity.note.earlier")}</span>
          <p className="tx-note-earlier-text">{earlier}</p>
          <DashButton
            type="button"
            variant="tintedGray"
            size="small"
            data-testid="tx-note-earlier-remove"
            onClick={() => {
              forgetLegacyNote(walletId, txid);
              setLegacy(null);
            }}
          >
            {t("activity.note.removeEarlier")}
          </DashButton>
        </div>
      )}
    </form>
  );
}

/** The tax category: Automatic follows what the transaction did (history/taxCategory.ts); a choice is
 * kept with the private note. */
function TaxCategoryField({ walletId, txid, row }: { walletId: string; txid: string; row: Pick<TxRow, "txType" | "amount"> }) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const id = useId();
  const notes = useTxNotes(walletId);
  const chosen = notes.data?.get(txid)?.category ?? null;
  const [problem, setProblem] = useState(false);
  const [busy, setBusy] = useState(false);
  const pick = async (value: string) => {
    const category = value === "" ? null : (value as TaxCategoryName);
    setBusy(true);
    setProblem(false);
    try {
      await b.setTxTaxCategory(walletId, txid, category);
      await client.invalidateQueries({ queryKey: txNotesKey(walletId) });
      device.haptic("selection");
    } catch {
      setProblem(true);
      device.haptic("error");
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="tx-notes-field tx-tax-field" data-testid="tx-detail-tax">
      <label id={id}>{t("activity.tax.title")}</label>
      <SelectMenu<string>
        className="tx-tax-menu"
        testId="tx-tax-select"
        label={t("activity.tax.title")}
        labelledBy={id}
        align="end"
        value={chosen ?? ""}
        disabled={busy || notes.data === undefined}
        onChange={(v) => void pick(v)}
        options={[
          { value: "", label: t("activity.tax.automatic", { category: taxClassTitle(defaultTaxClass(row)) }), testId: "tx-tax-select-automatic" },
          ...TAX_CATEGORIES.map((c) => ({ value: c, label: taxClassTitle(c) })),
        ]}
      />
      {problem && (
        <span className="field-error" role="alert">
          {t("activity.tax.failed")}
        </span>
      )}
    </div>
  );
}

/** The abandon confirmation. Whether the wallet spent inputs decides it (`totalDebit`, the engine's
 * `from_me`), not the amount's sign: a payment to yourself nets only the fee but spends this wallet's
 * coins. An unknown debit takes the spending text. A debit of none with an input whose coin the
 * engine holds no record of (`inputsUnresolved`) may still be a payment sent from this wallet on
 * another device, so it says what sending it again would do. */
export function abandonQuestion(x: Pick<TxDetailExtrasInfo, "totalDebit" | "inputsUnresolved">): string {
  if (x.totalDebit !== 0) return t("activity.abandon.spending");
  return x.inputsUnresolved ? t("activity.abandon.unknownInputs") : t("activity.abandon.notSpending");
}

/** MG's line above the abandon confirm while the payment still holds its hold from before a restore
 * (Q92 H2); abandoning ends the hold, so a later confirm shows none. */
export const abandonHint = (x: TxDetailExtrasInfo): string | null => (x.restoreHeld ? t("activity.abandon.restoredHint") : null);

/** What the sheet offers for one action the engine says applies: the action, nothing, the action
 * disabled while RESTORED is not known yet (`undefined`), or, while the restored wallet data is still
 * being checked, the money gate's refusal in its place. */
export function actionOffer(applies: boolean, walletRestored: boolean | undefined): "offer" | "waiting" | "gated" | "none" {
  if (!applies) return "none";
  if (walletRestored === undefined) return "waiting";
  return walletRestored ? "gated" : "offer";
}

/** Resend had begun, and nobody can tell whether it went out. */
const mayBeResent = (e: unknown, what: "abandon" | "resend"): boolean => what === "resend" && hasCode(e, "send.broadcast_unknown");

/** Resend reached no peer, the sync stopped first, or something else was being sent for too long. */
const NOT_RESENT = ["no_peers", "spv_not_running", "send.route_refused"] as const;

/** What a failed Abandon or Resend says: the engine's message, but the steps of a `rescanFirst`
 * refusal, why a `lockAwaited`, `settledDescendant`, `platformFunding`, `withSeller` or `changed` one wasn't abandoned, which open wallet (of `wallets`)
 * a `recordUnreadable` one names, and that an Abandon refused while the wallet catches up can be
 * tried once it has, from the catalog. */
export function actionProblem(e: unknown, what: "abandon" | "resend", wallets: readonly WalletSummary[] = []): string {
  const unreadable = unreadableWallet(e);
  if (unreadable !== undefined) return recordUnreadableText(unreadable, wallets);
  if (what === "abandon" && hasCode(e, "rescan_in_progress")) return t("activity.abandon.catchingUp");
  if (mayBeResent(e, what)) return t("activity.abandon.sweepResendUnknown");
  if (what === "resend" && NOT_RESENT.some((code) => hasCode(e, code))) return t("activity.detail.notResent");
  if (isAppError(e) && e.data?.kind === "txAction") {
    if (e.data.refusal === "rescanFirst") return t("activity.abandon.rescanFirst");
    if (e.data.refusal === "lockAwaited") return t("activity.abandon.lockAwaited");
    if (e.data.refusal === "settledDescendant") return t("activity.abandon.settledChild");
    if (e.data.refusal === "platformRules") return t("platform.preflight.rulesUnsupported");
    if (e.data.refusal === "platformFunding") return t(what === "resend" ? "platform.preflight.addEnded" : "activity.abandon.platformFunding");
    if (e.data.refusal === "restored") return t("activity.abandon.restoredGate");
    if (e.data.refusal === "withSeller") return t("pay.request.ack.acknowledged");
    if (e.data.refusal === "changed") return t("errors.changed");
  }
  return errorMessage(e);
}

/** Whether the engine withholds an output of this transaction: it, or a payment it was built on,
 * may never confirm, so its coin is pending (`coins.pendingUnproven`). */
export const withholds = (x: Pick<TxDetailExtrasInfo, "withheldOutputs"> | undefined): boolean => (x?.withheldOutputs.length ?? 0) > 0;

/** Abandon's hint on a payment whose coin is pending, while Abandon is offered. */
export function UnprovenAbandonHint({ x }: { x: Pick<TxDetailExtrasInfo, "withheldOutputs" | "canAbandon"> }) {
  if (!x.canAbandon || !withholds(x)) return null;
  return (
    <p className="tx-actions-question" data-testid="tx-abandon-unproven-hint">
      {t("activity.abandon.unprovenParentHint")}
    </p>
  );
}

/** An abandoned payment's line while the engine's rescan checks a coin it spent before giving it
 * back; it goes when the engine reports the check done. */
export function CheckingSpentCoinsLine({ x }: { x: Pick<TxDetailExtrasInfo, "abandoned" | "checkingSpentCoins"> | undefined }) {
  if (!x?.abandoned || !x.checkingSpentCoins) return null;
  return (
    <p className="tx-detail-dropped" data-testid="tx-detail-checking-spent-coins">
      {t("activity.abandon.checkingSpentCoins")}
    </p>
  );
}

/** Why an unconfirmed payment has no Abandon while the update waits to hear of its InstantSend lock again. */
export function LockAwaitedLine({ x }: { x: Pick<TxDetailExtrasInfo, "lockAwaited"> | undefined }) {
  if (!x?.lockAwaited) return null;
  return (
    <p className="tx-detail-dropped" data-testid="tx-detail-lock-awaited">
      {t("activity.abandon.lockAwaited")}
    </p>
  );
}

function CoinLines({ walletId, txid }: { walletId: string; txid: string }) {
  const x = useTxDetailExtras(walletId, txid).data;
  return (
    <>
      <CheckingSpentCoinsLine x={x} />
      <LockAwaitedLine x={x} />
    </>
  );
}

/** Abandon and Resend (QT-091), shown only when the engine says they apply. */
export function Actions({ walletId, txid, problem = false }: { walletId: string; txid: string; problem?: boolean }) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const extras = useTxDetailExtras(walletId, txid);
  const [confirming, setConfirming] = useState<"abandon" | "sweep" | null>(null);
  const [note, setNote] = useState<{ text: string; problem: boolean } | null>(null);
  const noteLine = useRef<HTMLParagraphElement>(null);
  const [busy, setBusy] = useState<"abandon" | "resend" | null>(null);
  const x = extras.data;
  // It comes in under the buttons, often below the sheet's edge.
  useEffect(() => {
    noteLine.current?.scrollIntoView({ block: "nearest" });
  }, [note]);
  const walletRestored = useRestoredGate();
  const compact = useCompact();
  // A phone does not offer Abandon on money coming in that is simply on its way (live, nothing of
  // this wallet's spent, nothing held back): dropping it is not something a person does there. A
  // payment that failed, is held, or left the network keeps it, as a window always does.
  const arriving = x !== undefined && x.totalDebit === 0 && x.net > 0 && !problem && !withholds(x) && x.inMempool !== false;
  const abandon = actionOffer(!!x?.canAbandon && !(compact && arriving), walletRestored);
  const resend = actionOffer(!!x?.canResend, walletRestored);
  useEffect(() => {
    if (confirming === "abandon" && abandon !== "offer") setConfirming(null);
    if (confirming === "sweep" && (resend !== "offer" || !x?.abandoned)) setConfirming(null);
  }, [abandon, resend, x?.abandoned, confirming]);
  const shown = (a: typeof abandon) => a === "offer" || a === "waiting";
  const can = shown(abandon) || shown(resend);
  const gated = abandon === "gated" || resend === "gated";
  // After an abandon the actions go, but its note stays.
  if (!x || (!can && !gated && !note)) return null;
  const run = async (what: "abandon" | "resend") => {
    setBusy(what);
    setNote(null);
    const restartingSweep = what === "resend" && x.abandoned;
    try {
      if (what === "abandon") await b.abandonTransaction(walletId, txid);
      else await b.resendTransaction(walletId, txid);
      setNote({ text: t(what === "abandon" ? "activity.detail.abandoned" : "activity.detail.resent"), problem: false });
      setConfirming(null);
      await client.invalidateQueries({ queryKey: keys.txDetailAll(walletId) });
      await client.invalidateQueries({ queryKey: keys.historyAll(walletId) });
    } catch (e) {
      const wallets = await b.listWallets().catch(() => []);
      if (what === "abandon" && hasCode(e, "rescan_in_progress")) setConfirming(null);
      if (restartingSweep) {
        setConfirming(null);
        await client.invalidateQueries({ queryKey: keys.txDetailAll(walletId) });
        await client.invalidateQueries({ queryKey: keys.historyAll(walletId) });
      }
      setNote({ text: actionProblem(e, what, wallets), problem: !mayBeResent(e, what) });
    } finally {
      setBusy(null);
    }
  };
  const hint = abandonHint(x);
  return (
    <section className="tx-actions" aria-label={t("activity.detail.actions")} data-testid="tx-detail-actions">
      {gated && (
        <p className="placeholder-note" role="status" data-testid="tx-restored-gate">
          {abandon === "gated" ? t("activity.abandon.restoredGate") : t("storeUpgrade.restore.banner")}
        </p>
      )}
      {x.abandoned && shown(resend) && confirming !== "sweep" && (
        <p className="placeholder-note" data-testid="tx-sweep-resend-hint">
          {t("activity.abandon.sweepResendHint")}
        </p>
      )}
      {!confirming && <UnprovenAbandonHint x={x} />}
      {confirming === "sweep" && resend === "offer" ? (
        <>
          <p className="tx-actions-question" data-testid="tx-sweep-resend-question">
            {t("activity.abandon.sweepResendQuestion")}
          </p>
          <div className="sheet-actions">
            <DashButton variant="tintedGray" size="large" disabled={busy !== null} onClick={() => setConfirming(null)}>
              {t("activity.abandon.sweepResendCancel")}
            </DashButton>
            <DashButton variant="tintedBlue" size="large" data-testid="tx-sweep-resend-confirm" disabled={busy !== null} onClick={() => void run("resend")}>
              {t("activity.abandon.sweepResendConfirm")}
            </DashButton>
          </div>
        </>
      ) : confirming === "abandon" && abandon === "offer" ? (
        <>
          {hint && (
            <p className="tx-actions-question" data-testid="tx-abandon-restored-hint">
              {hint}
            </p>
          )}
          <p className="tx-actions-question">
            {abandonQuestion(x)}
          </p>
          <div className="sheet-actions">
            <DashButton variant="tintedGray" size="large" disabled={busy !== null} onClick={() => setConfirming(null)}>
              {t("activity.detail.keep")}
            </DashButton>
            <DashButton variant="plainRed" size="large" data-testid="tx-abandon-confirm" disabled={busy !== null} aria-busy={busy !== null} onClick={() => void run("abandon")}>
              {busy && <span className="spinner" aria-hidden="true" />}
              {t("activity.detail.abandon")}
            </DashButton>
          </div>
        </>
      ) : (
        can && (
          <div className="sheet-actions">
            {shown(resend) && (
              <DashButton variant="tintedBlue" size="large" data-testid="tx-resend" disabled={busy !== null || resend === "waiting"} onClick={() => (x.abandoned ? setConfirming("sweep") : void run("resend"))}>
                {t(busy === "resend" ? "pay.route.card.finishing" : "activity.detail.resend")}
              </DashButton>
            )}
            {shown(abandon) && (
              <DashButton variant="plainRed" size="large" data-testid="tx-abandon" disabled={busy !== null || abandon === "waiting"} onClick={() => setConfirming("abandon")}>
                {t("activity.detail.abandon")}
              </DashButton>
            )}
          </div>
        )
      )}
      {note && (
        <p ref={noteLine} className={note.problem ? "form-problem" : "placeholder-note"} role={note.problem ? "alert" : "status"} data-testid="tx-action-note">
          {note.text}
        </p>
      )}
    </section>
  );
}

/** Whether the main identity's Contacts lists `contact` (DP3-07 D4), in any section, from the
 * query Contacts' unfiltered list reads: only then does its pane open on it. */
function useListed(walletId: string, contact: string): boolean {
  const b = useBackend();
  const { owner } = useContactsOwner(walletId);
  const identity = owner.kind === "identity" ? owner.identity : null;
  const sort = useUi((s) => s.contactSort);
  const list = useQuery({ ...contactListQuery(b, walletId, identity ?? "", sort, ""), enabled: identity !== null });
  return identity !== null && findContact(list.data, contact) !== null;
}

/** Where focus goes once View contact closed the sheet, whose opener left with its page (D4): the
 * contact's row, else the Contacts heading. */
function contactsFocus(): HTMLElement | null {
  const page = currentPage();
  const row = page?.querySelector<HTMLElement>('[aria-current="true"]');
  if (row) return row;
  const heading = page?.querySelector<HTMLElement>("h1") ?? null;
  if (heading && !heading.hasAttribute("tabindex")) heading.tabIndex = -1;
  return heading;
}

/** The DashPay contact of the record the sheet shows (DP3-02 D24): its avatar, name and
 * `@username` (D6), and View contact, which opens its pane, when Contacts lists it (D4). */
function ContactFact({
  walletId,
  counterparty: c,
  name,
  sent,
  onView,
}: {
  walletId: string;
  counterparty: TxCounterparty;
  name: string;
  sent: boolean;
  onView: () => void;
}) {
  const t = useT();
  const listed = useListed(walletId, c.identity);
  const sub = contactHandle(c);
  const letters = contactLetters(c);
  return (
    <DetailRow label={t(sent ? "activity.detail.sentToContact" : "activity.detail.receivedFromContact")} testId="tx-detail-contact">
      <span className="tx-detail-contact">
        {letters !== null && <Avatar letters={letters} identity={c.identity} />}
        <span className="tx-detail-contact-names">
          <span className="tx-detail-contact-name"><bdi>{name}</bdi></span>
          {sub && <span className="contact-row-username"><bdi>{sub}</bdi></span>}
        </span>
        {listed && (
          <DashButton
            variant="tintedBlue"
            size="small"
            data-testid="tx-detail-view-contact"
            onClick={() => {
              onView();
              navigate("contacts", { contact: c.identity, addContact: null, contactPrefill: null });
            }}
          >
            {t("activity.detail.viewContact")}
          </DashButton>
        )}
      </span>
    </DetailRow>
  );
}

/** The heading's amount: while the name is held it has no sign, as nothing says yet which way the money went. */
export function headingAmount(amount: number, type: TxTypeName, held: boolean): { duffs: number; signed: boolean } {
  return held ? { duffs: Math.abs(amount), signed: false } : shownAmount(amount, type);
}

/** The narrowest a unit written out beside the heading's figure is drawn. */
const UNIT_MIN_PX = 11;

/** A heading whose unit is written out (mDASH, μDASH, duffs) keeps one line inside the sheet's 16 px
 * gutters: before it is painted its type steps down until figure and unit fit, the unit never under
 * `UNIT_MIN_PX`; only past that does the unit go under the figure. A heading in Dash, its glyph beside
 * it, is left as it is drawn. Its size is kept in the summary's width, so a new width scales it in
 * the same layout; it fits again when the window resizes, before the frame's ResizeObservers, so none
 * sees a size change it did not cause; a sentinel no fit can resize catches any other change of room,
 * and a font that arrives late fits it again. */
function useHeadingFits(summary: RefObject<HTMLElement | null>, text: string) {
  useLayoutEffect(() => {
    const box = summary.current;
    const amount = box?.querySelector<HTMLElement>(".tx-detail-amount");
    const span = box?.querySelector<HTMLElement>(".tx-detail-room");
    if (!box || !amount || !span) return;
    let live = true;
    let fitted = -1;
    // Laid-out widths to the fraction of a pixel, not drawn ones: a sheet sliding in is drawn scaled.
    const px = (el: HTMLElement) => parseFloat(getComputedStyle(el).width);
    const fit = (again: boolean) => {
      const room = px(span);
      if (!live || (!again && room === fitted)) return;
      fitted = room;
      amount.style.fontSize = "";
      delete amount.dataset.unitUnder;
      const unit = amount.querySelector<HTMLElement>(".amount-unit");
      if (!unit || room <= 0) return;
      const base = parseFloat(getComputedStyle(amount).fontSize);
      const floor = UNIT_MIN_PX / parseFloat(getComputedStyle(unit).fontSize);
      // In the summary's width, at most its own size: a frame laid out at a new width scales the
      // heading with it, before any fit.
      const size = (scale: number, width: number) => (amount.style.fontSize = `min(${base}px, ${((base * scale) / width) * 100}cqi)`);
      const whole = px(amount);
      if (whole <= room) return void size(1, whole + 0.5);
      // Type does not scale quite in proportion: step down until it fits or the unit reaches its floor.
      let scale = 1;
      for (let step = 0; step < 6 && px(amount) > room && scale > floor; step++) {
        scale = Math.max(floor, (scale * (room - 0.5)) / px(amount));
        size(scale, room);
      }
      if (px(amount) > room) amount.dataset.unitUnder = "";
    };
    const onResize = () => fit(false);
    const onFonts = () => fit(true);
    fit(true);
    const resized = new ResizeObserver(onResize);
    resized.observe(span);
    addEventListener("resize", onResize);
    document.fonts.addEventListener("loadingdone", onFonts);
    void document.fonts.ready.then(onFonts);
    return () => {
      live = false;
      resized.disconnect();
      removeEventListener("resize", onResize);
      document.fonts.removeEventListener("loadingdone", onFonts);
    };
  }, [summary, text]);
}

/** The longest the details sheet holds a move's name and icon for the reads that may name it. */
const HOLD_NAME_MS = 1_500;

/** `waiting`, for `ms` at most from when it began; false once it ends or the time is up. */
function useHeldFor(waiting: boolean, ms: number): boolean {
  const [expired, setExpired] = useState(false);
  useEffect(() => {
    if (!waiting) return;
    const id = setTimeout(() => setExpired(true), ms);
    return () => clearTimeout(id);
  }, [waiting, ms]);
  return waiting && !expired;
}

/** `text` split as Home's balance draws it, the smaller decimals without trailing zeros. */
function Body({ d, network, walletId, onViewContact }: { d: TxDetails; network: NetworkInfo; walletId: string; onViewContact: () => void }) {
  const t = useT();
  const backend = useBackend();
  const row = d.rows[0];
  const fundId = row && platformFundId(row);
  // A lock or unlock the engine names no move for reads as History names it: by Shielded's scan and pending
  // locks, or by the withdrawal it pays out (`usePayoutNames`, the lists' own names).
  const unnamed = !!row && !row.purpose && (row.txType === "platformTransfer" || row.txType === "assetLock");
  const platform = usePlatformActivity(walletId, !!fundId);
  const shieldLock = row?.txType === "assetLock" && row.purpose?.kind === "shield";
  const shieldedLegs = useShieldedHistory(walletId, unnamed || shieldLock);
  const shieldedStatus = useShieldedStatus(walletId, false, unnamed || row?.purpose?.kind === "shieldPayment");
  const unconfirmed = shieldedStatus.data?.pendingShields.find((p) => p.txid === d.txid && p.used);
  // One that nothing can finish asks too: only the answer ends it.
  const asked = unconfirmed ?? shieldedStatus.data?.pendingShields.find((p) => p.txid === d.txid && (p.recipientUnavailable || p.said));
  const names = usePayoutNames(walletId, unnamed && row?.txType === "platformTransfer");
  const { row: named, settling } = detailRow(row, { shielded: shieldedLegs, status: shieldedStatus, names });
  // A Shield's figure is the add History pairs with it: it waits, as the name does, for Shielded's history and,
  // when an add names no lock, for the wallet's other Shield locks.
  const locks = useShieldLocks(walletId, named?.purpose?.kind === "shield");
  // The name and icon wait for those reads for a moment at most, then show what is known. The figure waits as its
  // row's does: the amount sent is never shown for the amount that arrived.
  const held = useHeldFor(settling, HOLD_NAME_MS);
  const fund = fundId ? platform.data?.find((record) => record.id === fundId && isPlatformFund(record)) : undefined;
  const reads = useArrivalReads(walletId, locks, named ? [{ ...named, status: d.status }] : [], row?.txType === "assetLock");
  const arrived = detailArrived(named, fund, shieldedLegs.data, locks.locks, locks.pairUnlinked);
  const gap = named && arrivalGap({ ...named, status: d.status, platformFund: fund, arrived }, reads);
  const figureHeld = gap === "reading";
  const noFigure = gap === "unknown";
  const pendingFund = fund?.state === "pending" && !isProblem(d.status) && !d.status.dropped;
  const amount = d.rows.reduce((sum, r) => sum + r.amount, 0);
  const giftCard = useGiftCardPayments(walletId)?.get(d.txid);
  const sellerName = useProviderName();
  const dexOrdersQuery = useDexOrders(walletId, network.kind === "mainnet");
  const dexOrders = useMemo(() => dexOrdersByTxid(dexOrdersQuery.data), [dexOrdersQuery.data]);
  const display = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const swap = dexOrders.get(normalizeDexTxid(d.txid));
  const dexOrder = swap && orderShown(swap, discreet ? display.masked() : null);
  // The icon and sign follow the row's, one per move (A-25).
  const type = named ? figureType({ ...named, platformFund: fund }) : "other";
  const iconKind = txIcon(type, d.status, amount, named?.purpose);
  const headerIcon = DETAIL_ICON[iconKind];
  const date = rowDate(d);
  // The row's address; else, received: our own output, sent: the first output that is not ours.
  const counterparty =
    row?.address ?? d.outputs.find((o) => (amount >= 0 ? o.isMine : !o.isMine) && !o.isChange)?.address ?? null;
  // While the name is held the amount shows without a sign: the sign is the name's.
  // An own lock's heading is what arrived where it went, as its row's is; the fee is under Details.
  const ownLock = named?.txType === "assetLock" && type === "platformTransfer";
  const moved = ownLock ? lockArrived({ amount, fee: d.fee, arrived }) : amount;
  // Platform's estimate of the credit reads as one, as the Platform line under it does.
  const estimatedCredit = ownLock && fund?.state === "done" && fund.estimated;
  const shown = headingAmount(moved, type, held);
  const own = d.outputs.some((o) => o.isMine && o.address === counterparty);
  const compact = useCompact();
  const unit = display.name;
  // The DashPay contact of the record whose title and address the sheet shows (DP3-02 D24).
  const contact = contactName(row?.counterparty);
  const what = fund && !isProblem(d.status) && !d.status.dropped
    ? t(fund.state === "done" ? "transfer.outcome.movedToPlatform" : "transfer.routeNames.coreToPlatform")
    : dexOrder ? dexOrderRowTitle(dexOrder) : named ? detailWhat({ ...named, amount }) : t("activity.detail.untitled");
  const whatNode = fund && !isProblem(d.status) && !d.status.dropped
    ? what
    : dexOrder ? what : named ? detailWhatNode({ ...named, amount }) : what;
  const who = giftCard && giftCardTitle(giftCard, row?.label) ? giftCard.merchantName : row ? detailWho({ ...row, address: counterparty }) : null;
  const sub = contact && who === contact ? contactHandle(row?.counterparty) : null;
  const fiat = useFiat();
  const now = discreet || noFigure ? null : fiat.text(shown.duffs);
  // A stamp is history, shown while prices are on, today's price or not; off hides every value.
  const stamp = !discreet && !noFigure && fiat.view && fiat.view.state.kind !== "off" ? row?.fiatThen : undefined;
  const recipient = row ? recipientOf({ ...row, address: counterparty }) : null;
  // The decimals past the second are drawn smaller, as Home's balance, and trailing zeros left off.
  const exact = display.full(shown.duffs, shown.signed);
  const digits = phoneDigits(exact);
  const summaryRef = useRef<HTMLDivElement>(null);
  useHeadingFits(summaryRef, `${discreet ? display.masked() : `${estimatedCredit ? "≈ " : ""}${exact}`} ${unit}`);
  return (
    <>
      <div ref={summaryRef} className={held ? "tx-detail-summary is-settling" : "tx-detail-summary"} aria-busy={held || figureHeld || undefined} data-figure-held={figureHeld || undefined} data-testid="tx-detail-summary" data-icon={held || (dexOrder && !isProblem(d.status)) ? undefined : iconKind} data-direction={amount < 0 ? "sent" : isProblem(d.status) ? undefined : "received"}>
        {dexOrder && !isProblem(d.status) ? <AssetIcon symbol={dexOrder.symbol} chain={dexOrder.chain} size={46} /> : giftCard?.logo && !isProblem(d.status) ? <GiftLogo logo={giftCard.logo} size={46} /> : held ? <span className="tx-detail-icon-skeleton" aria-hidden="true" /> : <Icon id={headerIcon} size={50} />}
        <div className="tx-detail-heading">
          <h3 className="tx-detail-title" title={held ? undefined : what} data-testid="tx-detail-title">
            {held ? <span className="tx-detail-title-skeleton" aria-hidden="true">{"\u00a0"}</span> : whatNode}
          </h3>
          {/* A phone's Note row shows the label right below: the hero does not repeat it (A-24). */}
          {who && who !== what && !(compact && d.label && who === d.label) && (
            <p className="tx-detail-who" title={sub ? `${who} ${sub}` : who} data-address={(counterparty !== null && (who === counterparty || who === shortAddress(counterparty))) || undefined} data-testid="tx-detail-who">
              <bdi className="tx-detail-who-name">{who}</bdi>
              {sub && <span className="tx-detail-who-user"> <bdi>{sub}</bdi></span>}
            </p>
          )}
        </div>
        <span className="tx-detail-room" aria-hidden="true" />
        {noFigure && <p className="tx-detail-no-amount" data-testid="tx-detail-no-amount">{t("activity.sourceRow.amountUnknown")}</p>}
        {!noFigure && <AmountText className="tx-detail-amount" testId="tx-detail-amount" text={discreet ? display.masked() : estimatedCredit ? `≈ ${digits.major}` : digits.major} minor={discreet ? "" : digits.minor} unitName={unit} glyphFactor={0.8} />}
        <CompactOnly>
          {!noFigure && <FiatLine fiat={fiat} duffs={shown.duffs} hidden={discreet} className="tx-detail-fiat" testId="tx-detail-fiat" />}
        </CompactOnly>
        <div className="tx-detail-status">
          {stamp && <FiatThen stamp={stamp} duffs={shown.duffs} sent={amount < 0} internal={!shown.signed} locale={backend.locale} />}
          {date && (
            <span className="tx-detail-date" data-testid="tx-detail-when">
              {detailDate(date, backend.locale)}
            </span>
          )}
          <span
            className={isProblem(d.status) ? "tx-detail-state is-problem" : "tx-detail-state"}
            data-state={d.status.dropped ? "dropped" : d.status.kind}
            data-tone={compact ? (pendingFund || unconfirmed ? "progress" : phoneStatus(d.status).tone) : undefined}
            data-testid="tx-detail-status"
          >
            {unconfirmed ? t("transfer.pending.unconfirmed.status") : pendingFund ? t("activity.sourceDetail.status.pending") : compact ? phoneStatus(d.status).text : statusText(d.status)}
          </span>
        </div>
        {d.status.dropped && (
          <p className="tx-detail-dropped" data-testid="tx-detail-dropped">
            {invalidSourceDetail(d.status.dropped) && recipient && amount < 0
              ? t("activity.invalidSource.detail", { recipient })
              : droppedLine(d.status.dropped)}
          </p>
        )}
        {asked && <EarlierAnswer walletId={walletId} payment={asked} amount={(duffs) => <AmountText text={discreet ? display.masked() : display.exact(duffs)} unitName={unit} glyph={false} />} />}
        <CoinLines walletId={walletId} txid={d.txid} />
        <ExplorerButton txid={d.txid} kind={network.kind} />
      </div>
      <dl className="detail-list card-l1" data-testid="tx-detail-facts">
        {pendingFund && <DetailRow label={t("transfer.pools.core")}>{statusText(d.status)}</DetailRow>}
        {noFigure && (
          // What left the Dash wallet is known, and said as that.
          <DetailRow label={t("transfer.pools.core")} testId="tx-detail-left-core">
            <AmountText text={discreet ? display.masked() : display.exact(amount, true)} unitName={unit} glyph={display.phone} />
          </DetailRow>
        )}
        {fund?.state === "done" && (
          <DetailRow label={t("transfer.pools.platform")} testId="tx-detail-platform-credit">
            <AmountText text={discreet ? display.masked() : `${fund.estimated ? "≈ " : ""}${display.exact(creditsToDuffs(fund.credits))}`} unitName={unit} glyph={display.phone} />
          </DetailRow>
        )}
        {unconfirmed?.delivers !== undefined && (
          // Between what left the wallet, above, and what the question says they get.
          <DetailRow label={t("tokens.detail.sendSheet.fee")} testId="tx-detail-shielded-fee">
            <AmountText text={discreet ? display.masked() : display.exact(unconfirmed.duffs - unconfirmed.delivers)} unitName={unit} glyph={display.phone} />
          </DetailRow>
        )}
        {fund?.address && (
          <DetailRow label={t("activity.sourceDetail.platformAddress")}>
            <CopyValue value={fund.address} action={t("activity.sourceDetail.copyAddress")} mono truncate />
          </DetailRow>
        )}
        {dexOrder && (
          <DetailRow label={t("dex.history.rowLabel")} testId="tx-detail-swap">
            <span className="tx-detail-contact">
              <AssetIcon symbol={dexOrder.symbol} chain={dexOrder.chain} size={24} />
              <span className="tx-detail-contact-names">
                <span className="tx-detail-contact-name"><SwapAmounts order={dexOrder} /></span>
                <span className="contact-row-username">
                  {sellUnconfirmed(dexOrder) ? t("dex.sent.unknownTitle") : `${dexOrder.provider === "near" ? t("dex.route.near") : t("dex.route.maya")} · ${t(`dex.order.status.${dexOrder.status}`)}`}
                </span>
              </span>
              <DashButton
                variant="tintedBlue"
                size="small"
                data-testid="tx-detail-view-swap"
                onClick={() => navigate("swap", { dexOrderId: dexOrder.id })}
              >
                {t("dex.history.viewSwap")}
              </DashButton>
            </span>
          </DetailRow>
        )}
        {giftCard && (
          <DetailRow label={t("explore.merchant.giftCard")} testId="tx-detail-gift-card">
            <span className="tx-detail-contact">
              <span className="tx-detail-contact-names">
                <span className="tx-detail-contact-name">{giftCard.merchantName}</span>
                <span className="contact-row-username">
                  {[!discreet && giftCard.minor !== null && orderMoney(giftCard.cards, giftCard.minor, giftCard.currency), sellerName(giftCard.seller)].filter(Boolean).join(" · ")}
                </span>
              </span>
              <DashButton variant="tintedBlue" size="small" data-testid="tx-detail-view-gift-card" onClick={() => navigate("explore", { giftOrder: { seller: giftCard.seller, id: giftCard.orderId } })}>
                {t("giftCards.showCard")}
              </DashButton>
            </span>
          </DetailRow>
        )}
        {contact && row?.counterparty && <ContactFact walletId={walletId} counterparty={row.counterparty} name={contact} sent={amount < 0} onView={onViewContact} />}
        {counterparty && (
          <DetailRow label={amount < 0 ? t("activity.detail.to") : t("activity.detail.receivedWith")}>
            <CopyValue value={counterparty} action={t("activity.sourceDetail.copyAddress")} truncate />
            {/* Money in comes to an own address anyway: a phone says it only for a payment to yourself. */}
            {own && !(compact && amount >= 0) && <span className="detail-note">{` ${t("activity.detail.ownAddress")}`}</span>}
          </DetailRow>
        )}
        {now !== null && (
          <DetailRow label={t("activity.detail.valueNow")} testId="tx-detail-value-now">
            {figureHeld ? <AmountPlaceholder /> : <FiatLine fiat={fiat} duffs={shown.duffs} testId="tx-detail-value-now-text" />}
          </DetailRow>
        )}
        {d.message && <DetailRow label={t("activity.detail.message")}>{d.message}</DetailRow>}
      </dl>
      <div className="tx-notes card-l1">
        <LabelEditor key={`label-${d.txid}`} walletId={walletId} txid={d.txid} label={d.label} />
        {row && <TaxCategoryField key={`tax-${d.txid}`} walletId={walletId} txid={d.txid} row={{ txType: row.txType, amount }} />}
        <NoteEditor key={`note-${d.txid}`} walletId={walletId} txid={d.txid} />
      </div>
      {compact ? (
        // A phone's links and Details are rows of one card, one row style (A-23).
        <DetailLinks txid={d.txid} kind={network.kind}>
          <DetailsSheet label={t("activity.detail.details")} testId="tx-detail-technical" className="tx-detail-link">
            <TxTechnical d={d} network={network} walletId={walletId} />
          </DetailsSheet>
        </DetailLinks>
      ) : (
        <>
          <DetailLinks txid={d.txid} kind={network.kind} />
          <Actions key={`actions-${d.txid}`} walletId={walletId} txid={d.txid} />
          <DetailsSheet label={t("activity.detail.details")} testId="tx-detail-technical" className="card-l1">
            <TxTechnical d={d} network={network} walletId={walletId} />
          </DetailsSheet>
        </>
      )}
    </>
  );
}

/** Raw transaction hex row: truncated preview + copy button, with an expandable selectable block
 * when the hex exceeds 32 characters (issue 452). */
export function RawTransactionRow({ rawHex, defaultExpanded = false }: { rawHex: string; defaultExpanded?: boolean }) {
  const t = useT();
  const compact = useCompact();
  const fullId = useId();
  const [expanded, setExpanded] = useState(defaultExpanded);
  const expandable = rawHex.length > 32;
  return (
    <DetailRow label={t("activity.detail.rawTransaction")} testId="tx-detail-raw">
      <div className="tx-raw-detail">
        <span className="tx-raw-row">
          <CopyValue value={rawHex} action={t("activity.detail.copyRawTransaction")} mono line display={compact || !expandable ? undefined : `${rawHex.slice(0, 32)}…`} />
          {expandable && (
            <DashButton
              type="button"
              variant="tintedBlue"
              size="small"
              data-testid="tx-detail-raw-toggle"
              aria-expanded={expanded}
              aria-controls={expanded ? fullId : undefined}
              onClick={() => setExpanded((v) => !v)}
            >
              {t(expanded ? "activity.detail.hideRawTransaction" : "activity.detail.showRawTransaction")}
            </DashButton>
          )}
        </span>
        {expandable && expanded && (
          <pre id={fullId} className="tx-raw-hex mono" data-testid="tx-detail-raw-full">
            {rawHex}
          </pre>
        )}
      </div>
    </DetailRow>
  );
}

/** What a transaction's Details sheet holds: the fee, confirmations, block, id, size, the raw
 * transaction, inputs and outputs, and on a phone Abandon and Resend. */
export function TxTechnical({ d, network, walletId }: { d: TxDetails; network: NetworkInfo; walletId: string }) {
  const t = useT();
  const backend = useBackend();
  const display = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const compact = useCompact();
  const unit = display.name;
  const confirmations = confirmationDetail(d.status);
  return (
    <>
        <dl className="detail-list">
          {d.fee !== null && (
            <DetailRow label={t("activity.detail.networkFee")}>
              <AmountText text={discreet ? display.masked() : display.exact(d.fee)} unitName={unit} glyph={display.phone} />
            </DetailRow>
          )}
          {confirmations && <DetailRow label={t("activity.detail.confirmations")}>{confirmations}</DetailRow>}
          {d.blockHeight !== null && <DetailRow label={t("activity.detail.block")}>{d.blockHeight.toLocaleString(backend.locale)}</DetailRow>}
          <DetailRow label={t("activity.detail.transactionId")} testId="tx-detail-txid">
            <CopyValue value={d.txid} action={t("activity.detail.copyTransactionId")} mono truncate />
          </DetailRow>
          <DetailRow label={t("activity.detail.size")}>{t("activity.detail.bytes", { count: d.sizeBytes })}</DetailRow>
          {d.rawHex && <RawTransactionRow key={d.txid} rawHex={d.rawHex} />}
        </dl>
        <p className="io-heading">{t("activity.detail.inputs", { number: d.inputs.length })}</p>
        <ul role="list" className="io-list" data-testid="tx-detail-inputs">
          {d.inputs.map((i) => (
            <li key={`${i.previousTxid}:${i.previousVout}`} className="io-row">
              <span className="mono io-ref">
                <CopyValue value={i.previousTxid} suffix={`:${i.previousVout}`} action={t("activity.detail.copyTransactionId")} mono truncate />
              </span>
              <span>{i.address ? <CopyValue value={i.address} action={t("activity.sourceDetail.copyAddress")} truncate /> : "—"}</span>
              {i.amount !== null ? <AmountText text={discreet ? display.masked() : display.exact(i.amount)} unitName={unit} glyph={display.phone} /> : compact ? null : <span title={t("activity.detail.foreignInput")}>—</span>}
            </li>
          ))}
        </ul>
        <p className="io-heading">{t("activity.detail.outputs", { number: d.outputs.length })}</p>
        <ul role="list" className="io-list" data-testid="tx-detail-outputs">
          {d.outputs.map((o) => (
            <li key={o.vout} className="io-row">
              <span className="mono io-ref">#{o.vout}</span>
              {compact ? (
                <span className="io-address">
                  {o.address ? <CopyValue value={o.address} action={t("activity.sourceDetail.copyAddress")} truncate /> : "—"}
                  {(o.isChange || o.isMine) && <span className="io-own">{o.isChange ? t("activity.detail.changeChip") : t("activity.detail.ownChip")}</span>}
                </span>
              ) : (
                <span className="io-address">
                  {o.address ? <CopyValue value={o.address} action={t("activity.sourceDetail.copyAddress")} truncate /> : "—"}
                  {(o.isChange || o.isMine) && <span className="io-marker">{o.isChange ? t("activity.detail.changeAddress") : t("activity.detail.ownAddress")}</span>}
                </span>
              )}
              <AmountText text={discreet ? display.masked() : display.exact(o.amount)} unitName={unit} glyph={display.phone} />
            </li>
          ))}
        </ul>
        {/* A phone keeps Abandon and Resend with the technical details, not as a headline row. */}
        {compact && <Actions key={`actions-${d.txid}`} walletId={walletId} txid={d.txid} problem={isProblem(d.status)} />}
    </>
  );
}

/** How long a phone holds the sheet back for its transaction, so it slides up at its own height
 * rather than as a short loading sheet that then grows; a slower read shows the loading sheet. */
const HOLD_FOR_DETAIL_MS = 400;

export function TxDetailSheet({ walletId, txid, network }: { walletId: string; txid: string; network: NetworkInfo }) {
  const t = useT();
  const detail = useTxDetail(walletId, txid);
  // View contact closed the sheet: its opener (a row) went with the page (D4).
  const viewed = useRef(false);
  const compact = useCompact();
  const [held, setHeld] = useState(compact);
  useEffect(() => {
    if (!held) return;
    const id = setTimeout(() => setHeld(false), HOLD_FOR_DETAIL_MS);
    return () => clearTimeout(id);
  }, [held]);
  if (held && !detail.data && !detail.isError) return null;
  return (
    <Sheet
      title={t("activity.detail.title")}
      width="medium"
      testId="tx-detail"
      onClose={() => ui.set({ detail: null })}
      returnFocus={() => (viewed.current ? contactsFocus() : null)}
    >
      {detail.data ? (
        <Body d={detail.data} network={network} walletId={walletId} onViewContact={() => (viewed.current = true)} />
      ) : detail.isError ? (
        <p role="alert">{errorMessage(detail.error)}</p>
      ) : (
        <LoadingState testId="tx-detail-loading" text={t("activity.detail.loading")} />
      )}
    </Sheet>
  );
}
