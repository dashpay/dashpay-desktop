// "Mix an amount" (coinjoin/mixAmount.ts): the amount form shared by
// Transfer (Dash wallet → Mixing) and the CoinJoin page. The bounds
// are said plainly under the amount before anything starts; Start
// mixing sets the target to cover the amount and starts the mixer,
// after the first-use explainer when the wallet has not seen it.

import { useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { NetworkInfo } from "../../api/generated/types";
import { keys, useBackend, useWallets } from "../../api/queries";
import { useUi } from "../../app/ui";
import { ActionBar } from "../../components/ActionBar";
import { AmountInput, useKeepsKeypad } from "../../components/AmountInput";
import { useCompact } from "../../app/layout";
import { DashButton, drawsGlyph, Glyph } from "../../components/basics";
import { FiatLine, useFiat } from "../../fiat/rates";
import { fieldAmount, useDisplay } from "../../format/display";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { MIX_AMOUNT_COPY, mixAmountCheck, mixLineWidest, mixAmountMax, otherWalletsMixing, type MixAmountFlow } from "../../coinjoin/mixAmount";
import { useCoinJoinLimits, useCoinJoinSettings, useCoinJoinStatus, useOneMixButton } from "../../coinjoin/queries";
import { TRANSFER_COPY as T } from "../../transfer/model";
import { CoinJoinExplainer, markExplainerSeen, useExplainerSeen } from "./CoinJoinExplainer";

const DUFFS_PER_DASH = 100_000_000;

export function MixAmountForm({
  flow: model,
  walletId,
  network,
  coreDuffs,
  pending = 0,
  intro,
  onStarted,
  onCancel,
  level,
  idleAction,
  keepIdleAction = false,
  idleNote,
  caveat,
  upTo = false,
  saysStarted = true,
}: {
  flow: MixAmountFlow;
  walletId: string;
  network: NetworkInfo;
  /** The spendable Core figure the amount is bounded by; `null` while it is not read. */
  coreDuffs: number | null;
  pending?: number;
  intro?: string;
  onStarted?: () => void;
  onCancel?: () => void;
  /** The mixing level, chosen before Start (the CoinJoin page). */
  level?: ReactNode;
  /** The page's own action (Start, Stop, Try again), shown in Start's place while no amount is
   * typed, so the page has one primary button. Told whether an amount's Start is running. */
  idleAction?: (busy: boolean) => ReactNode;
  /** Keep the page's action beside Start even with an amount typed (Stop, while mixing). */
  keepIdleAction?: boolean;
  /** Under the page's action while it stands in for Start (what an empty Start does). */
  idleNote?: ReactNode;
  /** One line under the button: what stops mixing, when it applies. */
  caveat?: ReactNode;
  /** The page's one button: empty, it mixes the most it can ("Mix" on a phone, said in the line under the amount;
   * "Mix up to 5" in a window), typed, the amount ("Mix 2" in a window). */
  upTo?: boolean;
  /** On a phone, say "Mixing started." under the amount; false where the page's status says it. A window always does. */
  saysStarted?: boolean;
}) {
  const tr = useT();
  const b = useBackend();
  const flow = useModel(model);
  const client = useQueryClient();
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const fmt = (duffs: number) => (discreet ? shown.masked() : shown.briefWithUnit(duffs));
  // A target and a cap ("up to"), every duff: a cap never reads below itself.
  const capText = (duffs: number) => (discreet ? shown.masked() : `${shown.exact(duffs)} ${shown.name}`);
  // The phone's form (its amount row, the line cell sized for the widest figures, the money line, the button's words)
  // is CoinJoin's page's. Transfer's sheet (`onCancel`) fits itself round its own form: there the form is drawn as in a
  // window, box for box.
  const phone = useCompact() && !onCancel;
  const fiat = useFiat();
  const id = useId();
  // Max fills the amount without closing the keypad under it.
  const keepsKeypad = useKeepsKeypad();
  const read = useCoinJoinStatus(walletId).data;
  // On a phone CoinJoin is off until its Mix: wherever this form is, Mix turns it on first, so it checks as if on.
  // Not for a watch-only wallet: it cannot mix, and the engine reports Disabled before WatchOnly.
  const watchOnly = useWallets().data?.find((w) => w.walletId === walletId)?.watchOnly ?? true;
  const oneMix = useOneMixButton();
  const mayTurnOn = oneMix && !watchOnly;
  const coinjoin = mayTurnOn && read?.unavailable?.kind === "disabled" ? { ...read, unavailable: null } : read;
  const settings = useCoinJoinSettings().data;
  const limits = useCoinJoinLimits().data;
  // A hint only: Start reads it again before anything changes, so an old or failed read never holds Start.
  const otherMixers = useQuery({ queryKey: [...keys.coinjoinOthersMixing, walletId], queryFn: () => otherWalletsMixing(b, walletId), staleTime: 0, refetchOnMount: "always" });
  const others = otherMixers.data ?? false;
  const seen = useExplainerSeen(walletId);
  const [explaining, setExplaining] = useState(false);
  const startButton = useRef<HTMLButtonElement>(null);
  const text = flow.text.trim();
  const most = coreDuffs !== null && coinjoin && settings && limits && !otherMixers.isPending
    ? mixAmountMax(coreDuffs, coinjoin, settings, limits, others)
    : null;
  const [maxProblem, setMaxProblem] = useState<string | null>(null);
  const fillMax = () => {
    if (most === null || coreDuffs === null || !coinjoin || !settings || !limits) return;
    const result = mixAmountCheck(most, coreDuffs, coinjoin, settings, limits, fmt, others);
    if ("ok" in result) {
      setMaxProblem(null);
      flow.setText(fieldAmount(shown, most), true);
    } else {
      setMaxProblem(result.text);
    }
  };
  // Max's figure is what the mixer can take from Core: in discreet mode it shows masked until it is typed over.
  const mask = shown.masked();
  const hidden = discreet && flow.text !== "" && flow.maxText === flow.text;
  const parsed = useQuery({ queryKey: ["parseAmount", shown.unit, text], queryFn: () => b.parseAmount(text, shown.unit), enabled: text !== "", staleTime: Infinity });
  const typed = text === "" ? null : parsed.isPending ? undefined : typeof parsed.data === "number" && parsed.data > 0 ? parsed.data : null;
  const amount = upTo && text === "" ? (most !== null && most > 0 ? most : null) : typed;
  const check = amount != null && coinjoin && settings && limits && coreDuffs !== null ? mixAmountCheck(amount, coreDuffs, coinjoin, settings, limits, fmt, others, pending) : null;
  const plan = check && "ok" in check ? check.ok : null;
  // What the check accepts, for Transfer's To: it says what arrives only for an amount this form takes. Before paint,
  // so To never shows a "+" the form has just stopped taking.
  const accepted = plan !== null && amount != null ? text : null;
  useLayoutEffect(() => model.accept(accepted), [model, accepted]);
  const problem = maxProblem ?? (text !== "" && typed === null ? T.invalidAmount : check && !("ok" in check) ? check.text : flow.problem);
  const ready = amount != null && plan !== null && !flow.busy && maxProblem === null;
  const startWhy = problem ?? (amount == null ? T.why.amount : null);
  // A phone's line under the amount says the problem when there is one; otherwise Start's reason is apart.
  const whyApart = phone && !ready && !problem && startWhy !== null;
  const phoneLine = (p: { targetDash: number; maxCoreDuffs: number }) => MIX_AMOUNT_COPY.phoneLine(p, capText);
  // A phone's line sits over two sentences kept hidden in the same cell: the one for the most it can mix,
  // and the same sentence at the widest figures that keep an ordinary wallet's line count (mixLineWidest),
  // there from the first frame before anything is read. The cell is as tall as the tallest at any text size, so a
  // first read, a key or a refusal moves nothing. A wallet past that bound sees the cell grow by a line
  // once its balance is read.
  const restCheck = phone && most !== null && coinjoin && settings && limits && coreDuffs !== null ? mixAmountCheck(most, coreDuffs, coinjoin, settings, limits, fmt, others, pending) : null;
  const rest = restCheck && "ok" in restCheck ? phoneLine(restCheck.ok) : "";
  // At rest, empty: the page mixes the most it can (its sentence); Transfer, whose Start needs an amount,
  // says the most it takes; nothing to mix, the check's own reason; not read yet, that it is reading.
  // While mixing (the page's Stop is there) the cell keeps the stop note instead.
  const resting = !phone || text !== "" || idleAction ? null : most === null ? T.loading : restCheck && !("ok" in restCheck) ? restCheck.text : upTo ? null : MIX_AMOUNT_COPY.restUpTo(capText(most));
  const line =
    problem ??
    (flow.started && coinjoin?.state !== "idle"
      ? saysStarted || !phone
        ? MIX_AMOUNT_COPY.started
        : ""
      : !phone && upTo && text === ""
        ? ""
        : plan
        ? phone
          ? phoneLine(plan)
          : `${MIX_AMOUNT_COPY.targetLine(fmt(plan.targetDash * DUFFS_PER_DASH))} ${MIX_AMOUNT_COPY.maxCore(capText(plan.maxCoreDuffs))}`
        : most === null
          ? T.loading
          : "");
  // Between keys the typed text is read again: the line keeps the last sentence rather than blank out.
  const lastLine = useRef("");
  const settledLine = phone && typed === undefined ? lastLine.current : (resting ?? line);
  lastLine.current = settledLine;
  // While mixing with nothing to say, the stop note takes the line's place, not a blank band above it.
  const caveatInCell = phone && settledLine === "" && caveat ? caveat : null;
  const start = () => {
    if (!ready || amount == null || coreDuffs === null) return;
    if (text === "") flow.setText(fieldAmount(shown, amount), true);
    void flow.start(amount, coreDuffs, capText, mayTurnOn).then(async (ok) => {
      await client.invalidateQueries({ queryKey: keys.coinjoinAll });
      if (ok && flow.started) onStarted?.();
    });
  };
  const showStart = upTo || !idleAction || text !== "" || flow.busy;
  // On a phone's page the button is "Mix" whatever the field holds: the amount is the field's (empty, the most it can,
  // said with what it may take in the line under it). A window's names it: empty, the most it may take; typed, the amount.
  const startLabel = !upTo
    ? MIX_AMOUNT_COPY.start
    : phone || amount == null || !plan
      ? MIX_AMOUNT_COPY.mix
      : text === ""
        ? MIX_AMOUNT_COPY.mixUpTo(capText(plan.maxCoreDuffs))
        : MIX_AMOUNT_COPY.mixAmount(discreet ? shown.masked() : `${shown.brief(amount)} ${shown.name}`);
  const Actions = onCancel ? PlainActions : ActionBar;
  return (
    <div className="topup-form">
    <form
      id={`${id}-form`}
      className="mix-amount-fields"
      onSubmit={(e) => {
        e.preventDefault();
        if (!ready) return;
        if (seen) start();
        else setExplaining(true);
      }}
    >
      {explaining && (
        <CoinJoinExplainer
          arm={oneMix}
          returnFocus={() => startButton.current}
          onClose={() => {
            markExplainerSeen(walletId);
            setExplaining(false);
          }}
          onStart={() => {
            markExplainerSeen(walletId);
            setExplaining(false);
            start();
          }}
        />
      )}
      {intro && (
        <p className="sheet-text" data-testid="mix-amount-intro">
          {intro}
        </p>
      )}
      <div className={phone ? "transfer-amount-row ph-amount-row" : "transfer-amount-row"}>
        <label className={phone ? "form-field ph-amount-track" : "form-field"}>
          {tr("transfer.amountIn", { unit: shown.name })}
          <AmountInput
            data-testid="mix-amount-amount"
            unit={phone ? (drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name) : undefined}
            data-autofocus
            placeholder={phone && upTo && most !== null && most > 0 ? (discreet ? shown.masked() : fieldAmount(shown, most)) : shown.placeholder}
            value={hidden ? mask : flow.text}
            disabled={flow.busy}
            aria-invalid={problem !== null}
            aria-describedby={`${id}-line`}
            onFocus={(e) => hidden && e.target.select()}
            onValue={(next) => {
              setMaxProblem(null);
              flow.setText(hidden ? next.split(mask).join("") : next);
            }}
          />
        </label>
        {!discreet && (
          <DashButton
            {...keepsKeypad}
            variant="tintedBlue"
            size="medium"
            className={phone ? "ph-amount-max" : undefined}
            aria-pressed={phone ? flow.text !== "" && flow.maxText === flow.text : undefined}
            data-testid="mix-amount-max"
            disabled={flow.busy || most === null || coreDuffs === 0}
            why={most === null ? T.loading : null}
            whyId={problem ? `${id}-loading` : `${id}-line`}
            onClick={fillMax}
          >
            {T.max}
          </DashButton>
        )}
        {phone && <FiatLine fiat={fiat} duffs={typed ?? 0} hidden={discreet} className="ph-amount-sub" testId="mix-amount-fiat" />}
      </div>
      {phone ? (
        <div className="mix-amount-slot">
          <p className="field-hint mix-amount-sizer" aria-hidden="true">
            {MIX_AMOUNT_COPY.phoneLine(mixLineWidest(shown.unit), capText)}
          </p>
          <p className="field-hint mix-amount-sizer" aria-hidden="true">
            {rest}
          </p>
          <p className={problem || (resting !== null && restCheck !== null && !("ok" in restCheck)) ? "form-problem" : "field-hint"} id={`${id}-line`} role="status" data-testid="mix-amount-line">
            {settledLine}
          </p>
          {caveatInCell && <div className="mix-amount-caveat">{caveatInCell}</div>}
        </div>
      ) : (
        <p className={problem ? "form-problem" : "field-hint"} id={`${id}-line`} role="status" data-testid="mix-amount-line">
          {line}
        </p>
      )}
      {problem && most === null && (
        <span className="sr-only" id={`${id}-loading`}>
          {T.loading}
        </span>
      )}
    </form>
      {/* Outside the form, so Enter on a level never submits it; Start submits it by `form`. */}
      {level}
      {/* On the CoinJoin page (no Cancel) the start or stop pins above the tab bar on a phone. */}
      <Actions className="sheet-actions">
        {onCancel && (
          <DashButton variant="tintedGray" size="large" type="button" data-testid="mix-amount-cancel" disabled={flow.busy} onClick={onCancel}>
            {T.cancel}
          </DashButton>
        )}
        {idleAction && (keepIdleAction || !showStart) && idleAction(flow.busy)}
        {/* On a phone the button shows no line of its own (it came and went between keys and moved the
            screen): it is described by the line under the amount, and by its reason, unseen, where that
            line says something else. */}
        {showStart && (
          <DashButton ref={startButton} variant="filledBlue" size="large" type="submit" form={`${id}-form`} data-testid="mix-amount-start" disabled={!ready} why={startWhy} whyId={problem ? `${id}-line` : phone ? (whyApart ? `${id}-why ${id}-line` : `${id}-line`) : undefined}>
            {startLabel}
          </DashButton>
        )}
        {showStart && whyApart && (
          <span className="sr-only" id={`${id}-why`}>
            {startWhy}
          </span>
        )}
      </Actions>
      {!showStart && idleNote}
      {!phone && caveat}
    </div>
  );
}

function PlainActions({ className, children }: { className: string; children: ReactNode }) {
  return <div className={className}>{children}</div>;
}
