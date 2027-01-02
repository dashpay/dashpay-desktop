// Tools ▸ Repair (QT-117, QT-148, IOS-034, IOS-113, E0-04 C9): rescans with progress and Cancel
// (D10), the wallet's birth height, removing unconfirmed transactions and resetting chain data
// (each asks first, D11), resolving a registration's, a top-up's or a move's stuck
// funding (D12, DP1-10 D16), and finishing stranded asset locks (DP1-09 D10). Unrecorded asset
// locks wait on DP1-02's facade call.

import { useEffect, useId, useRef, useState } from "react";
import type { NetworkInfo, StuckShieldFunding, WalletSummary } from "../../api/generated/types";
import { useQueryClient } from "@tanstack/react-query";
import { keys, useBackend, useKeyless, useShieldedSyncInfo, useSyncStatus, useUnfinishedTransfers } from "../../api/queries";
import { device } from "../../app/device";
import { useCompact } from "../../app/layout";
import { shieldedSpendsKnownOn } from "../../shielded/spends";
import { unreadText } from "../../dashpay/registration";
import { ChoiceOnPhone } from "../../components/adaptive";
import { DashButton } from "../../components/basics";
import { DateField } from "../../components/DateField";
import { returnFocusTo, Sheet } from "../../components/sheet";
import { useDisplay } from "../../format/display";
import { formatLocale, useT } from "../../i18n";
import { numberFormat } from "../../i18n/core";
import { useModel } from "../../onboarding/model";
import type { GrantModel } from "../../tools/grant";
import { dateForHeight, fundingStep, heightForDate, isFund, isPayment, isShield, isStoppable, isTopUp, parseHeight, RepairModel, RepairText, shieldBlockedText, type Confirmation, type StuckTarget, type TipClock } from "../../tools/repair";
import { Outcome, ToolCard, useReloadOnSync } from "./common";

/** The rescan's progress is read this often while one runs (D10). */
const POLL_MS = 1000;

/** The button that settles a stuck payment. Busy it keeps its box and takes no press (`RepairModel.ask`). `asking`: its
 * passphrase is asked for, in a sheet whose opener closed before it: the focus comes back here. */
function StuckButton({ step, label, busy, asking, off, why, onPress }: { step: string; label: string; busy: boolean; asking: boolean; off: boolean; why: string | null; onPress: () => void }) {
  const button = useRef<HTMLButtonElement>(null);
  const asked = useRef(false);
  useEffect(() => {
    if (asking) asked.current = busy;
    else if (asked.current) {
      asked.current = false;
      returnFocusTo(button);
    }
  }, [asking, busy]);
  return (
    <DashButton ref={button} variant="tintedBlue" size="small" className="asks-network" data-testid={`repair-resolve-${step}`} busy={busy} aria-disabled={busy || undefined} disabled={off && !busy} why={why} onClick={onPress}>
      <span>{label}</span>
    </DashButton>
  );
}

export function RepairTab({ grants, wallet, network }: { grants: GrantModel; wallet: WalletSummary; network: NetworkInfo }) {
  const t = useT();
  const b = useBackend();
  const shown = useDisplay(network);
  const amount = (duffs: number) => shown.briefWithUnit(duffs);
  // A question the user confirms states its figures exactly.
  const exactAmount = shown.withUnit;
  const client = useQueryClient();
  const spendsOff = !shieldedSpendsKnownOn(useShieldedSyncInfo(wallet.walletId).data);
  const spendsOffNow = useRef(spendsOff);
  useEffect(() => {
    spendsOffNow.current = spendsOff;
  }, [spendsOff]);
  const [model] = useState(() => new RepairModel(b, grants, wallet.walletId, () => spendsOffNow.current, network.dirName));
  const unfinished = useUnfinishedTransfers(wallet.walletId);
  const keyless = useKeyless(wallet.walletId);
  useModel(model);
  useModel(grants);
  const line = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    // The page comes back where it was scrolled: an answer nobody saw is brought into view.
    const show = () => line.current?.scrollIntoView({ block: "nearest" });
    return model.open(() => {
      show();
      requestAnimationFrame(show);
    });
  }, [model]);
  // A phone picks a rescan start and the wallet's start by date (RescanChoices, BirthChoice); a
  // window keeps its block-height fields.
  const compact = useCompact();
  const sync = useSyncStatus().data;
  const tip: TipClock = { height: sync?.tipHeight ?? null, time: sync?.tipTime ?? null };
  const [from, setFrom] = useState("");
  const [birth, setBirth] = useState("");
  const id = useId();
  useReloadOnSync(() => void model.refresh());
  useEffect(() => {
    if (!model.rescanning) return;
    const timer = setInterval(() => void model.refresh(), POLL_MS);
    return () => clearInterval(timer);
  }, [model, model.rescanning]);

  const questions: Record<Confirmation, { title: string; text: string; action: string }> = {
    resetChainData: { title: RepairText.resetChainData, text: RepairText.resetChainDataQuestion, action: RepairText.resetAction },
    dropUnconfirmed: { title: RepairText.dropUnconfirmed, text: RepairText.dropUnconfirmedQuestion, action: t("tools.repair.dropAction") },
    resolveStuck: { title: RepairText.resolveStuck, text: RepairText.resolveStuckQuestion, action: t("tools.repair.resolveAction") },
  };
  const { state } = model;
  const working = state.kind === "working" ? state : null;
  const outcome = state.kind === "done" ? { ok: true, text: state.text } : state.kind === "failed" ? { ok: false, text: state.text } : null;
  const target = state.kind === "confirming" ? state.target : undefined;
  const question =
    state.kind !== "confirming"
      ? null
      : target && isShield(target) && isStoppable(target)
        ? { title: t("tools.repair.stopPaymentTitle"), text: t("tools.repair.stopPaymentQuestion"), action: t("tools.repair.stopPaymentAction") }
      : target && isShield(target) && target.repair
        ? {
            title: RepairText.resolveStuck,
            text: RepairText.resolveStuckShieldQuestion(target.repair.mixed, target.repair.inputs, exactAmount(target.repair.totalDuffs), exactAmount(target.repair.feeDuffs)),
            action: t("tools.repair.sendBackAndPay", { fee: exactAmount(target.repair.feeDuffs) }),
          }
        : target && isTopUp(target)
          ? { ...questions.resolveStuck, text: RepairText.resolveStuckTopUpQuestion }
          : questions[state.what];
  const fraction = model.progressFraction;
  const stuckFunds = model.stuckShields.filter(isFund);
  const stuckShields = model.stuckShields.filter((f) => !isFund(f));
  const stuckButton = (target: StuckTarget, step: string, off = false) => ({
    busy: working?.step === step,
    asking: grants.pending !== null,
    off: off || model.busy || keyless,
    why: keyless ? t("home.keysFirst") : null,
    onPress: () => model.ask("resolveStuck", target),
  });
  const stuckMove = (f: StuckShieldFunding) => {
    const plain = isFund(f) || spendsOff;
    const stops = isStoppable(f);
    const detail = f.repair
      ? RepairText.shieldRepair(f.repair.mixed, f.repair.inputs, amount(f.repair.totalDuffs), exactAmount(f.repair.feeDuffs), plain)
      : stops
        ? t("tools.repair.ownUnconfirmed")
      : f.blocked
        ? shieldBlockedText(f.blocked, plain)
        : "";
    return (
      <li key={f.step} data-testid={`repair-stuck-${f.step}`}>
        <span>{t("tools.repair.shieldLine", { what: isFund(f) ? RepairText.fund : isPayment(f) ? RepairText.shieldPayment : RepairText.shield(f.repair?.mixed ?? false), detail })}</span>
        <StuckButton step={f.step} label={t(stops ? "tools.repair.stopPayment" : "tools.repair.sendCoinsBack")} {...stuckButton(f, f.step, !f.repair && !stops)} />
      </li>
    );
  };
  return (
    <div className="tool-stack" data-testid="tools-repair">
      <Outcome ref={line} ok={outcome?.ok ?? true} text={outcome?.text ?? working?.text ?? null} testId="repair-outcome" polite reserved running={working !== null} />
      <ToolCard title={t("tools.repair.rescanTitle")} testId="repair-rescan">
        {model.rescanning ? (
          <div className="tool-progress" data-testid="repair-progress">
            <progress max={1} value={fraction ?? undefined} aria-label={t("tools.repair.rescanProgress")} />
            <span role="status">{model.progressText ?? t("tools.repair.rescanning")}</span>
            <DashButton variant="tintedGray" size="small" data-testid="repair-cancel-rescan" onClick={() => void model.cancelRescan()}>
              {t("common.cancel")}
            </DashButton>
          </div>
        ) : compact ? (
          <RescanChoices model={model} network={network} tip={tip} birth={wallet.birthHeight} />
        ) : (
          <div className="tool-actions">
            <DashButton variant="tintedBlue" size="small" data-testid="repair-rescan-birth" disabled={model.busy} onClick={() => void model.rescan({ kind: "walletBirth" })}>
              {t("tools.repair.fromBirth")}
            </DashButton>
            <DashButton variant="tintedBlue" size="small" data-testid="repair-rescan-genesis" disabled={model.busy} onClick={() => void model.rescan({ kind: "genesis" })}>
              {t("tools.repair.fromGenesis")}
            </DashButton>
            <form
              className="tool-inline-form"
              onSubmit={(e) => {
                e.preventDefault();
                void model.rescanFrom(from);
              }}
            >
              <label htmlFor={`${id}-from`}>{t("tools.repair.fromHeight")}</label>
              <input id={`${id}-from`} data-testid="repair-rescan-height" inputMode="numeric" value={from} onChange={(e) => setFrom(e.target.value)} />
              <DashButton type="submit" variant="tintedBlue" size="small" data-testid="repair-rescan-from" disabled={model.busy || from.trim() === ""}>
                {t("tools.repair.rescanButton")}
              </DashButton>
            </form>
          </div>
        )}
      </ToolCard>
      <ToolCard title={t("tools.repair.birthTitle")} testId="repair-birth">
        {compact ? (
          <BirthChoice
            model={model}
            wallet={wallet}
            network={network}
            tip={tip}
            onSaved={() => void client.invalidateQueries({ queryKey: keys.wallets })}
          />
        ) : (
          <>
            <p className="placeholder-note">
              {wallet.birthHeight !== null ? t("tools.repair.birthHintCurrent", { height: String(wallet.birthHeight) }) : t("tools.repair.birthHint")}
            </p>
            <form
              className="tool-inline-form"
              onSubmit={(e) => {
                e.preventDefault();
                // The summary's birth height shows the saved one.
                void model.setBirthHeight(birth).then(() => client.invalidateQueries({ queryKey: keys.wallets }));
              }}
            >
              <label htmlFor={`${id}-birth`}>{t("tools.repair.birthHeight")}</label>
              <input id={`${id}-birth`} data-testid="repair-birth-height" inputMode="numeric" value={birth} onChange={(e) => setBirth(e.target.value)} />
              <DashButton type="submit" variant="tintedBlue" size="small" data-testid="repair-birth-save" disabled={model.busy || birth.trim() === ""}>
                {t("common.save")}
              </DashButton>
            </form>
          </>
        )}
      </ToolCard>
      <ToolCard title={t("tools.repair.walletTitle")} testId="repair-actions">
        <div className="tool-actions">
          <DashButton variant="tintedBlue" size="small" data-testid="repair-drop-unconfirmed" disabled={model.busy} onClick={() => model.ask("dropUnconfirmed")}>
            {t("tools.repair.dropUnconfirmedButton")}
          </DashButton>
          <ResetChainButton busy={model.busy} onReset={() => model.ask("resetChainData")} />
        </div>
      </ToolCard>
      {model.stuck.length > 0 && (
        <ToolCard title={t("tools.repair.stuckTitle")} testId="repair-stuck">
          <p className="placeholder-note">{t("tools.repair.stuckHint")}</p>
          <ul className="tool-list">
            {model.stuck.map((r) => (
              <li key={r.draft} data-testid={`repair-stuck-${r.draft}`}>
                <span>{r.label ? <bdi className="verbatim">{r.label}</bdi> : RepairText.unnamedRegistration}</span>
                <StuckButton step={r.draft} label={t("tools.repair.resolveButton")} {...stuckButton(r, fundingStep(r))} />
              </li>
            ))}
          </ul>
        </ToolCard>
      )}
      {model.stuckTopUps.length > 0 && (
        <ToolCard title={t("tools.repair.stuckTopUpsTitle")} testId="repair-stuck-top-ups">
          <p className="placeholder-note">{t("tools.repair.stuckTopUpsHint")}</p>
          <ul className="tool-list">
            {model.stuckTopUps.map(({ funding, name }) => (
              <li key={funding.step} data-testid={`repair-stuck-${funding.step}`}>
                <span>{RepairText.topUp(name)}</span>
                <StuckButton step={funding.step} label={t("tools.repair.resolveButton")} {...stuckButton(funding, funding.step)} />
              </li>
            ))}
          </ul>
        </ToolCard>
      )}
      {stuckFunds.length > 0 && (
        <ToolCard title={t("tools.repair.stuckFundsTitle")} testId="repair-stuck-funds">
          <p className="placeholder-note">{t("tools.repair.stuckFundsHint")}</p>
          <ul className="tool-list">{stuckFunds.map(stuckMove)}</ul>
        </ToolCard>
      )}
      {stuckShields.length > 0 && (
        <ToolCard title={t("tools.repair.stuckShieldsTitle")} testId="repair-stuck-shields">
          <p className="placeholder-note">{RepairText.stuckShieldsHint(spendsOff)}</p>
          <ul className="tool-list">{stuckShields.map(stuckMove)}</ul>
        </ToolCard>
      )}
      {model.stuckUnreadable && (
        <p className="placeholder-note" data-testid="repair-stuck-unreadable">
          {RepairText.stuckUnreadable}
        </p>
      )}
      {model.stuckShieldsUnreadable && (
        <p className="placeholder-note" data-testid="repair-stuck-shields-unreadable">
          {RepairText.stuckShieldsUnreadable}
        </p>
      )}
      {model.stuckTopUpsUnreadable && (
        <p className="placeholder-note" data-testid="repair-stuck-top-ups-unreadable">
          {RepairText.stuckTopUpsUnreadable}
        </p>
      )}
      <ToolCard title={t("tools.repair.finishTitle")} testId="repair-finish">
        <p className="placeholder-note">{t("tools.repair.finishHint")}</p>
        {unfinished.data && unfinished.data.unread.length > 0 && (
          <p className="placeholder-note" role="status" data-testid="repair-unfinished-unread">
            {unreadText(unfinished.data.unread)}
          </p>
        )}
        <div className="tool-actions">
          <DashButton variant="tintedBlue" size="small" data-testid="repair-finish-transfers" disabled={model.busy || keyless} why={keyless ? t("home.keysFirst") : null} onClick={() => void model.finishTransfers()}>
            {t("tools.repair.finishButton")}
          </DashButton>
        </div>
      </ToolCard>
      {question && (
        <Sheet title={question.title} width="small" testId="repair-confirm" onClose={() => model.dismiss()}>
          <p className="sheet-text">{question.text}</p>
          <div className="sheet-actions">
            <DashButton variant="tintedGray" size="large" data-testid="repair-confirm-cancel" onClick={() => model.dismiss()}>
              {t("common.cancel")}
            </DashButton>
            {/* A resolved funding leaves the stuck lists at once (DP1-10 D3): My Profile reads them again. */}
            <DashButton
              variant="filledBlue"
              size="large"
              data-testid="repair-confirm-ok"
              onClick={() => void model.confirm().then(() => client.invalidateQueries({ queryKey: keys.dashpayAll }))}
            >
              {question.action}
            </DashButton>
          </div>
        </Sheet>
      )}
    </div>
  );
}

type RescanFrom = "birth" | "month" | "year" | "date" | "genesis" | "height";
const RESCAN_FROM: RescanFrom[] = ["birth", "month", "year", "date", "genesis", "height"];
const DAY_MS = 24 * 3600 * 1000;

/** A `YYYY-MM-DD` field's day, read as a local date; `null` for an empty or impossible one. */
function localDate(text: string): Date | null {
  const ymd = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (!ymd) return null;
  const date = new Date(Number(ymd[1]), Number(ymd[2]) - 1, Number(ymd[3]));
  return date.getMonth() === Number(ymd[2]) - 1 && date.getDate() === Number(ymd[3]) ? date : null;
}

function rescanDate(from: RescanFrom, day: string): Date | null {
  if (from === "month") return new Date(Date.now() - 30 * DAY_MS);
  if (from === "year") return new Date(Date.now() - 365 * DAY_MS);
  return from === "date" ? localDate(day) : null;
}

const ymd = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
const today = () => ymd(new Date());

/** "block 1,197,600, around Sep 2026": a height as the phone names it. */
function useBlockLine(network: NetworkInfo, tip: TipClock) {
  const t = useT();
  const locale = formatLocale(undefined);
  const month = new Intl.DateTimeFormat(locale, { month: "short", year: "numeric" });
  return (height: number) => {
    const at = dateForHeight(height, network.kind, tip);
    const block = numberFormat(locale).format(height);
    return at ? t("tools.repair.phone.blockAround", { height: block, date: month.format(at) }) : t("tools.repair.phone.block", { height: block });
  };
}

/** Phone: where a rescan starts, as plain choices (the wallet's start, a month, a year, a day), and
 * the first block or a typed height for the expert; the block it starts at under them. */
function RescanChoices({ model, network, tip, birth }: { model: RepairModel; network: NetworkInfo; tip: TipClock; birth: number | null }) {
  const t = useT();
  const [from, setFrom] = useState<RescanFrom>("birth");
  const [day, setDay] = useState("");
  const dateId = useId();
  const [height, setHeight] = useState("");
  const blockLine = useBlockLine(network, tip);
  const date = rescanDate(from, day);
  const start = from === "height" ? parseHeight(height) : date ? heightForDate(date, network.kind, tip) : null;
  const startBlock = from === "birth" ? birth : start;
  const fromGenesis = from === "genesis" || (from === "birth" && birth === null);
  const ready = from === "birth" || from === "genesis" || start !== null;
  const run = () => {
    device.haptic("light");
    if (from === "birth") void model.rescan({ kind: "walletBirth" });
    else if (from === "genesis") void model.rescan({ kind: "genesis" });
    else if (start !== null) void model.rescan({ kind: "height", height: start });
  };
  return (
    <div className="repair-choices" data-testid="repair-rescan-choices">
      {/* "Start from" is a setting-like choice: one row with its value, opening the choice sheet (audit C-51). */}
      <div className="ph-group">
        <ChoiceOnPhone
          title={t("tools.repair.phone.startFrom")}
          choices={RESCAN_FROM.map((id) => ({ value: id, label: t(`tools.repair.phone.from.${id}`), testId: `repair-from-${id}` }))}
          current={from}
          onPick={setFrom}
          testId="repair-from"
        >
          {null}
        </ChoiceOnPhone>
      </div>
      {from === "date" && (
        <div className="form-field">
          <span className="form-label" id={`${dateId}-rescan`}>{t("tools.repair.phone.day")}</span>
          <DateField label={t("tools.repair.phone.day")} labelledBy={`${dateId}-rescan`} testId="repair-rescan-day" max={today()} value={day} onChange={setDay} />
        </div>
      )}
      {from === "height" && (
        <label className="form-field">
          <span className="form-label">{t("tools.repair.phone.height")}</span>
          <input data-testid="repair-rescan-height" inputMode="numeric" enterKeyHint="go" autoComplete="off" value={height} onChange={(e) => setHeight(e.target.value)} />
        </label>
      )}
      <p className="placeholder-note" data-testid="repair-rescan-start">
        {fromGenesis
          ? t("tools.repair.phone.startsAtGenesis")
          : startBlock !== null
            ? t("tools.repair.phone.startsAt", { block: blockLine(startBlock) })
            : "\u00a0"}
      </p>
      <DashButton variant="filledBlue" size="large" data-testid="repair-rescan-start-button" disabled={model.busy || !ready} onClick={run}>
        {t("tools.repair.rescanButton")}
      </DashButton>
    </div>
  );
}

/** Reset chain data: beside the everyday repair in a window; on a phone behind Advanced, in a sheet. */
function ResetChainButton({ busy, onReset }: { busy: boolean; onReset: () => void }) {
  const t = useT();
  const compact = useCompact();
  const [open, setOpen] = useState(false);
  const reset = (
    <DashButton
      variant="plainRed"
      size={compact ? "large" : "small"}
      data-testid="repair-reset-chain"
      disabled={busy}
      onClick={() => {
        setOpen(false);
        onReset();
      }}
    >
      {RepairText.resetChainDataButton}
    </DashButton>
  );
  if (!compact) return reset;
  return (
    <>
      <DashButton variant="tintedGray" size="large" data-testid="repair-advanced" onClick={() => setOpen(true)}>
        {t("tools.repair.advanced")}
      </DashButton>
      {open && (
        <Sheet title={t("tools.repair.advanced")} width="small" testId="repair-advanced-sheet" onClose={() => setOpen(false)}>
          <div className="sheet-actions">{reset}</div>
        </Sheet>
      )}
    </>
  );
}

/** Phone: the wallet's start as the day it was made, the block that day maps to shown before
 * saving; or, in the same place, a block height for the expert. */
function BirthChoice({ model, wallet, network, tip, onSaved }: { model: RepairModel; wallet: WalletSummary; network: NetworkInfo; tip: TipClock; onSaved: () => void }) {
  const t = useT();
  const [day, setDay] = useState("");
  const dateId = useId();
  const [height, setHeight] = useState("");
  const [byHeight, setByHeight] = useState(false);
  const blockLine = useBlockLine(network, tip);
  // The field shows the day the wallet looks from now, not an empty field the system fills with today.
  const birthDate = wallet.birthHeight !== null ? dateForHeight(wallet.birthHeight, network.kind, tip) : null;
  const shownBirth = birthDate ? ymd(birthDate) : "";
  const date = localDate(day);
  const fromDay = date ? heightForDate(date, network.kind, tip) : null;
  const typed = parseHeight(height);
  const chosen = fromDay ?? typed;
  const save = () => {
    if (chosen === null) return;
    device.haptic("light");
    void model.setBirthHeight(String(chosen)).then(onSaved);
  };
  return (
    <div className="repair-choices" data-testid="repair-birth-choice">
      {byHeight ? (
        <label className="form-field">
          <span className="form-label">{t("tools.repair.phone.height")}</span>
          <input data-testid="repair-birth-height" inputMode="numeric" enterKeyHint="done" autoComplete="off" value={height} onChange={(e) => setHeight(e.target.value)} />
        </label>
      ) : (
        <div className="form-field">
          <span className="form-label" id={`${dateId}-birth`}>{t("tools.repair.phone.madeOn")}</span>
          <DateField label={t("tools.repair.phone.madeOn")} labelledBy={`${dateId}-birth`} testId="repair-birth-day" max={today()} value={day || shownBirth} onChange={setDay} />
        </div>
      )}
      <DashButton
        variant="tintedGray"
        size="small"
        data-testid="repair-birth-by-height"
        onClick={() => {
          setByHeight(!byHeight);
          setDay("");
          setHeight("");
        }}
      >
        {byHeight ? t("tools.repair.phone.byDay") : t("tools.repair.phone.byHeight")}
      </DashButton>
      <p className="placeholder-note" data-testid="repair-birth-start">
        {chosen !== null ? t("tools.repair.phone.startsAt", { block: blockLine(chosen) }) : "\u00a0"}
      </p>
      <DashButton variant="filledBlue" size="large" data-testid="repair-birth-save" disabled={model.busy || chosen === null} onClick={save}>
        {t("common.save")}
      </DashButton>
    </div>
  );
}
