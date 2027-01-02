// The CoinJoin page (U-06), after Android's CoinJoin screens: the wallet's mixing state with Start
// and Stop Mixing, the mixing level (D2), what keeps mixing running (the lock, D5/D6), and dash-qt's
// panel and advanced view in a collapsed "Session details" (QT-042, D10). The numbers behind the
// level are on Settings ▸ CoinJoin. "How CoinJoin works" is dash-qt's CoinJoin information.

import { useId, useRef, useState, type ReactNode } from "react";
import type { CoinJoinStatus, NetworkInfo } from "../../api/generated/types";
import { pendingCoreDuffs } from "../../format/spendable";
import { useBackend, useBalance, useConfirmedPlainSpendable, useLockStatus, useShieldedStatus } from "../../api/queries";
import { MIX_AMOUNT_COPY, mixAmountFor, mixCore } from "../../coinjoin/mixAmount";
import { MOVE_COPY, moveMixedFor, moveShieldWait, RETURN_COPY, returnToCoreFor, showsMoveCard } from "../../coinjoin/move";
import { device } from "../../app/device";
import { navigate, ui } from "../../app/ui";
import { DashButton, Icon } from "../../components/basics";
import { ActionOnPhone } from "../../components/adaptive";
import { COINJOIN_FREE_ACTION, coinJoinMoney, inCoinJoinText } from "../../payments/coinJoinMoney";
import { DataList } from "../../components/DataList";
import { Sheet } from "../../components/sheet";
import { DetailRow } from "../../components/detail";
import { CoinJoinText, LEVELS, lockLine, levelOf, pageFacts, poolMessageText, POOL_STATE_TEXT, settingsFailureText } from "../../coinjoin/model";
import { useCoinJoinAmount, useCoinJoinExact, useCoinJoinSettings, useCoinJoinView, useMaskedAmount, useOneMixButton, useSaveCoinJoinSettings } from "../../coinjoin/queries";
import { useT } from "../../i18n";
import { failureText, useModel } from "../../onboarding/model";
import { SHIELDED_SPENDS_COPY, shieldedSpendsOff } from "../../shielded/spends";
import { Page } from "../Routes";
import { useViewAction, ViewFacts } from "./CoinJoinCard";
import { MixAmountForm } from "./MixAmountForm";
import { MoveMixedSheet } from "./MoveMixedSheet";
import { ReturnToCoreSheet } from "./ReturnToCoreSheet";
import { CoinJoinExplainer, markExplainerSeen, useExplainerSeen } from "./CoinJoinExplainer";

export function CoinJoinPage({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  return useOneMixButton() ? <PhoneCoinJoinPage walletId={walletId} network={network} /> : <WindowCoinJoinPage walletId={walletId} network={network} />;
}

/** A phone's CoinJoin (screen-level phone branch): what mixing is in one line, one button that turns
 * it on and says what it mixes, what CoinJoin holds once with the way back, and the knobs under
 * Advanced. Mixing stays off until that button (off by default on a phone). */
function PhoneCoinJoinPage({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const t = useT();
  const { view, status, retry } = useCoinJoinView(walletId, network);
  const act = useViewAction(walletId, network, retry);
  const lock = useLockStatus();
  const balance = useBalance(walletId).data;
  const spendable = useConfirmedPlainSpendable(walletId);
  const b = useBackend();
  const id = useId();
  const [explainer, setExplainer] = useState(false);
  const explainerOpener = useRef<HTMLButtonElement>(null);
  const amount = useCoinJoinAmount(network);
  const masked = useMaskedAmount(network);
  const running = status !== undefined && status.state !== "idle";
  // A phone is off whenever nothing runs: its guard turns CoinJoin off too (`coinjoin/phoneGuard`).
  const off = view.state === "disabled" || (device.info.mobile && status?.state === "idle" && view.state !== "watchOnly");
  const lockNote = running ? lockLine(lock.data?.state) : null;
  const stop = view.action?.kind === "stop" ? view.action : null;
  return (
    <Page route="coinJoin">
      {explainer && <CoinJoinExplainer returnFocus={() => explainerOpener.current} onClose={() => (markExplainerSeen(walletId), setExplainer(false))} />}
      <section className="coinjoin-status card-l1" data-testid="coinjoin-status" data-state={view.state} aria-labelledby={`${id}-title`}>
        {/* A change under way shows in the icon's place, so the title stays alone on the centre line. */}
        <span className="coinjoin-status-mark">
          {view.busy ? (
            <span className="coinjoin-status-icon coinjoin-status-busy" aria-hidden="true">
              <span className="spinner coinjoin-spinner" />
            </span>
          ) : (
            <Icon id="coinjoin" size={56} className="coinjoin-status-icon" />
          )}
        </span>
        <div className="coinjoin-card-body">
          <div className="coinjoin-card-live">
            <h2 className="coinjoin-status-title" id={`${id}-title`} data-testid="coinjoin-status-title">
              {view.state === "loading" ? t("coinjoin.loading") : off || view.title === CoinJoinText.notStarted ? t("coinjoin.page.off") : view.title}
            </h2>
            {running && <ViewFacts view={view} testId="coinjoin-status" />}
            {/* Not running, the room its progress takes: starting a mix moves nothing under the card. */}
            {!running && (off || !view.line) && (
              <div className="coinjoin-facts-room" aria-hidden="true" data-testid="coinjoin-facts-room">
                <div className="coinjoin-progress-row">
                  <progress className="coinjoin-progress" max={100} value={0} />
                  <span>{"\u00a0"}</span>
                </div>
                <p className="coinjoin-mixed">{"\u00a0"}</p>
              </div>
            )}
            {!running && !off && view.line && (
              <p className="coinjoin-line" data-testid="coinjoin-status-line">
                {view.line}
              </p>
            )}
          </div>
          {act.problem && (
            <p className="form-problem" role="alert" data-testid="coinjoin-problem">
              {act.problem}
            </p>
          )}
        </div>
      </section>
      {status && <InCoinJoinRow walletId={walletId} network={network} status={status} shown={(d) => masked ?? amount(d)} />}
      {view.state !== "watchOnly" && view.state !== "readFailed" && (
        <section className="coinjoin-mix-amount card-l1" data-testid="coinjoin-mix-amount" aria-labelledby={`${id}-mix`}>
          <h2 className="card-title" id={`${id}-mix`}>
            {MIX_AMOUNT_COPY.title}
          </h2>
          <MixAmountForm
            flow={mixAmountFor(b, walletId, "coinjoin")}
            walletId={walletId}
            network={network}
            coreDuffs={mixCore(balance, status, spendable)}
            pending={pendingCoreDuffs(balance)}
            upTo={!running}
            idleAction={stop ? (busy) => (
              <>
                <DashButton variant="tintedBlue" size="large" className="coinjoin-status-action" data-testid="coinjoin-action" disabled={stop.disabled || act.busy || busy} onClick={() => act.press("stop")}>
                  {stop.label}
                </DashButton>
                {act.sheet}
              </>
            ) : undefined}
            keepIdleAction={stop !== null}
            saysStarted={false}
            caveat={
              running && lockNote && (
                <div className="coinjoin-caveats">
                  <p className="field-hint coinjoin-caveat" data-testid="coinjoin-lock-line">
                    {lockNote}
                  </p>
                </div>
              )
            }
          />
        </section>
      )}
      {view.state === "readFailed" && view.action && (
        <DashButton variant="filledBlue" size="large" data-testid="coinjoin-action" onClick={() => act.press("retry")}>
          {view.action.label}
        </DashButton>
      )}
      <ul className="ph-group coinjoin-more-rows" role="list" data-testid="coinjoin-more">
        <li>
          <ActionOnPhone ref={explainerOpener} variant="tintedGray" icon="info" tone="blue" data-testid="coinjoin-explainer-open" onClick={() => setExplainer(true)}>
            {t("coinjoin.explainer.link")}
          </ActionOnPhone>
        </li>
        {status && (running || view.progressed) && (
          <li>
            <SessionDetails status={status} network={network} />
          </li>
        )}
        <li>
          <ActionOnPhone variant="tintedGray" icon="sliders" tone="gray" data-testid="coinjoin-open-settings" onClick={() => navigate("settings", { settingsTab: "coinjoin" })}>
            {t("coinjoin.page.advanced")}
          </ActionOnPhone>
        </li>
      </ul>
    </Page>
  );
}

/** Dash in CoinJoin once, under the name and with the figure every screen uses (`payments/coinJoinMoney`), and
 * the way back beside it: held coins come back by Return, free ones by Move to the wallet. */
function InCoinJoinRow({ walletId, network, status, shown }: { walletId: string; network: NetworkInfo; status: CoinJoinStatus; shown: (duffs: number) => string }) {
  const b = useBackend();
  const move = moveMixedFor(b, walletId);
  const back = returnToCoreFor(b, walletId);
  useModel(move);
  useModel(back);
  const money = coinJoinMoney(status, true);
  // The figure on a line of its own and the words around it under it, so neither wraps beside the button.
  const figure = money ? shown(money.duffs) : "";
  const sentence = inCoinJoinText(figure);
  const at = sentence.indexOf(figure);
  const label = at < 0 ? sentence : `${sentence.slice(0, at)}${sentence.slice(at + figure.length)}`.trim();
  if (!money) return (
    <>
      <MoveMixedSheet flow={move} network={network} />
      <ReturnToCoreSheet flow={back} network={network} />
    </>
  );
  return (
    <section className="coinjoin-in card-l1" data-testid="coinjoin-in">
      <p className="coinjoin-in-amount" data-testid="coinjoin-in-amount">
        <span className="coinjoin-in-figure">{figure}</span> <span className="coinjoin-in-label">{label}</span>
      </p>
      {money.free + money.held > 0 && (
        <DashButton variant="tintedBlue" size="small" data-testid="coinjoin-return-open" onClick={() => (money.held > 0 ? back.begin() : move.begin("wallet"))}>
          {COINJOIN_FREE_ACTION.label}
        </DashButton>
      )}
      <MoveMixedSheet flow={move} network={network} />
      <ReturnToCoreSheet flow={back} network={network} />
    </section>
  );
}

function WindowCoinJoinPage({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const t = useT();
  const { view, status, retry } = useCoinJoinView(walletId, network);
  const act = useViewAction(walletId, network, retry);
  const lock = useLockStatus();
  const id = useId();
  const { action } = view;
  const lockNote = lockLine(lock.data?.state);
  const [explainer, setExplainer] = useState<"help" | "start" | null>(null);
  const seenExplainer = useExplainerSeen(walletId);
  const closeExplainer = () => {
    markExplainerSeen(walletId);
    setExplainer(null);
  };
  // WebKit can press a button without focusing it: focus goes back to the opener by ref.
  const explainerOpener = useRef<HTMLButtonElement>(null);
  const actionButton = useRef<HTMLButtonElement>(null);
  const canStartFromExplainer = explainer === "start" && action?.kind === "start" && !action.disabled;
  const startFromExplainer = () => {
    closeExplainer();
    act.press("start");
  };
  const amount = useCoinJoinAmount(network);
  const masked = useMaskedAmount(network);
  const facts = pageFacts(view, status ? (masked ?? amount(status.balances.fullyMixed)) : null);
  const caveat = lockNote && (
    <div className="coinjoin-caveats">
      <p className="field-hint coinjoin-caveat" data-testid="coinjoin-lock-line">
        {lockNote}
      </p>
    </div>
  );
  const primary = action && ((amountBusy: boolean) => (
    <>
      <DashButton
        ref={actionButton}
        variant={action.kind === "stop" ? "tintedBlue" : "filledBlue"}
        size="large"
        className="coinjoin-status-action"
        data-testid="coinjoin-action"
        disabled={action.disabled || act.busy || amountBusy}
        onClick={() => action.kind === "start" && !seenExplainer ? setExplainer("start") : act.press(action.kind)}
      >
        {action.label}
      </DashButton>
      {act.sheet}
    </>
  ));
  return (
    <Page route="coinJoin">
      {explainer && (
        <CoinJoinExplainer
          returnFocus={() => (explainer === "start" ? actionButton.current : explainerOpener.current)}
          onClose={closeExplainer}
          onStart={canStartFromExplainer ? startFromExplainer : undefined}
        />
      )}
      <section className="coinjoin-status card-l1" data-testid="coinjoin-status" data-state={view.state} aria-labelledby={`${id}-title`}>
        <Icon id="coinjoin" size={56} className="coinjoin-status-icon" />
        <div className="coinjoin-card-body">
          <div className="coinjoin-card-live">
            <h2 className="coinjoin-status-title" id={`${id}-title`} data-testid="coinjoin-status-title">
              {view.state === "loading" ? t("coinjoin.loading") : view.title}
              {view.busy && <span className="spinner coinjoin-spinner" aria-hidden="true" />}
            </h2>
            {view.state === "disabled" ? null : <ViewFacts view={facts} testId="coinjoin-status" />}
          </div>
          {view.state === "disabled" && (
            <div className="coinjoin-disabled-actions">
              {primary && primary(false)}
              <DashButton ref={explainerOpener} variant="tintedGray" size="large" data-testid="coinjoin-explainer-open" onClick={() => setExplainer("help")}>
                {t("coinjoin.explainer.link")}
              </DashButton>
            </div>
          )}
          {act.problem && (
            <p className="form-problem" role="alert" data-testid="coinjoin-problem">
              {act.problem}
            </p>
          )}
        </div>
      </section>
      {view.state !== "disabled" && <MixAmountCard
        walletId={walletId}
        network={network}
        level={<LevelCard />}
        primary={primary}
        keepPrimary={action?.kind === "stop"}
        // Start with no amount typed mixes toward the settings' target: said beside it.
        primaryNote={action?.kind === "start" && !action.disabled && status ? (
          <p className="field-hint coinjoin-start-toward" data-testid="coinjoin-start-toward">
            {CoinJoinText.startToward(masked ?? amount(status.amountAndRounds.amount))}
          </p>
        ) : null}
        caveat={caveat}
      />}
      {status && <MoveMixedCard walletId={walletId} network={network} status={status} />}
      {view.state !== "disabled" && <section className="coinjoin-more card-l1" data-testid="coinjoin-more" aria-labelledby={`${id}-more`}>
        <h2 className="card-title" id={`${id}-more`}>
          {CoinJoinText.more}
        </h2>
        <p className="field-hint" data-testid="coinjoin-keep-open">{CoinJoinText.keepOpen}</p>
        <div className="coinjoin-more-actions">
          <DashButton ref={explainerOpener} variant="tintedGray" size="small" data-testid="coinjoin-explainer-open" onClick={() => setExplainer("help")}>
            {t("coinjoin.explainer.link")}
          </DashButton>
          {status && <SessionDetails status={status} network={network} />}
          <DashButton variant="tintedGray" size="small" className="coinjoin-settings-link" data-testid="coinjoin-open-settings" onClick={() => navigate("settings", { settingsTab: "coinjoin" })}>
            {t("coinjoin.settingsButton")}
          </DashButton>
        </div>
      </section>}
    </Page>
  );
}

/** Mix an amount from the Dash wallet: the same move Transfer offers as Dash wallet → Mixing. */
function MixAmountCard({ walletId, network, level, primary, keepPrimary, primaryNote, caveat }: { walletId: string; network: NetworkInfo; level: ReactNode; primary: ((busy: boolean) => ReactNode) | null | undefined; keepPrimary: boolean; primaryNote: ReactNode; caveat: ReactNode }) {
  const balance = useBalance(walletId).data;
  const { status } = useCoinJoinView(walletId, network);
  const spendable = useConfirmedPlainSpendable(walletId);
  const b = useBackend();
  const core = mixCore(balance, status, spendable);
  const id = useId();
  return (
    <section className="coinjoin-mix-amount card-l1" data-testid="coinjoin-mix-amount" aria-labelledby={`${id}-title`}>
      <h2 className="card-title" id={`${id}-title`}>
        {MIX_AMOUNT_COPY.title}
      </h2>
      <MixAmountForm flow={mixAmountFor(b, walletId, "coinjoin")} walletId={walletId} network={network} coreDuffs={core} pending={pendingCoreDuffs(balance)} level={level} idleAction={primary ?? undefined} keepIdleAction={keepPrimary} idleNote={primaryNote} caveat={caveat} />
    </section>
  );
}

/** "Move mixed coins" (IOS-057) to the wallet, or into Shielded where the network has it: the sheet
 * reads the plan and asks for the grant. */
function MoveMixedCard({ walletId, network, status }: { walletId: string; network: NetworkInfo; status: CoinJoinStatus }) {
  const t = useT();
  const b = useBackend();
  const flow = moveMixedFor(b, walletId);
  const returnFlow = returnToCoreFor(b, walletId);
  useModel(flow);
  useModel(returnFlow);
  const plain = useCoinJoinAmount(network);
  const masked = useMaskedAmount(network);
  const shownAmount = (duffs: number) => masked ?? plain(duffs);
  const id = useId();
  const shieldedStatus = useShieldedStatus(walletId);
  const shielded = shieldedStatus.data?.active === true;
  const spendsOff = shieldedSpendsOff(shieldedStatus.data);
  const wait = moveShieldWait(shieldedStatus.data);
  // The plan itself says what there is to move.
  if (!showsMoveCard(status, flow, returnFlow)) return null;
  const hasFree = status.balances.coinjoinMovable > 0 || flow.open || flow.running || flow.step === "done";
  const hasHeld = status.balances.heldReturnable > 0 || returnFlow.open || returnFlow.running || returnFlow.step === "done";
  return (
    <section
      className="coinjoin-move card-l1"
      data-testid="coinjoin-move"
      data-shielded={shieldedStatus.isPending ? "loading" : String(shielded)}
      aria-labelledby={`${id}-title`}
    >
      <h2 className="card-title" id={`${id}-title`}>
        {hasFree ? MOVE_COPY.card.title : RETURN_COPY.settingsTitle}
      </h2>
      {status.balances.heldReturnable > 0 && (
        <p className="field-hint" data-testid="coinjoin-held-note">
          {RETURN_COPY.cardHeld(shownAmount(status.balances.heldReturnable))}
        </p>
      )}
      <div className="coinjoin-move-actions">
        {hasFree && (
          <DashButton variant="tintedBlue" data-testid="coinjoin-move-open" onClick={() => flow.begin("wallet")}>
            {MOVE_COPY.card.open}
          </DashButton>
        )}
        {hasFree && shielded && (
          <DashButton variant="tintedBlue" data-testid="coinjoin-move-shield" disabled={spendsOff || wait !== null} why={spendsOff ? SHIELDED_SPENDS_COPY.shieldIn : wait?.why} onClick={() => flow.begin("shielded")}>
            {MOVE_COPY.card.shield}
          </DashButton>
        )}
        {hasFree && shielded && !spendsOff && wait?.unlock && (
          <DashButton variant="tintedBlue" data-testid="coinjoin-move-unlock" onClick={() => ui.set({ dialog: "unlock" })}>
            {wait.unlock === "unlock" ? t("transfer.shielded.receive.unlock") : t("shell.status.unlockFully")}
          </DashButton>
        )}
        {hasHeld && (
          <DashButton variant="tintedBlue" data-testid="coinjoin-return-open" onClick={() => returnFlow.begin()}>
            {RETURN_COPY.open}
          </DashButton>
        )}
      </div>
      <MoveMixedSheet flow={flow} network={network} />
      <ReturnToCoreSheet flow={returnFlow} network={network} />
    </section>
  );
}

/** Intermediate or Advanced (D2): writes the network's `rounds`; any other value shows as Custom,
 * set on Settings ▸ CoinJoin. */
function LevelCard() {
  useT();
  const settings = useCoinJoinSettings();
  const save = useSaveCoinJoinSettings();
  /** The level as clicked, until the engine has answered (U-04 D36). */
  const [chosen, setChosen] = useState<number | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const id = useId();
  const current = settings.data;
  const rounds = chosen ?? current?.rounds;
  const pick = async (n: number) => {
    if (!current || chosen !== null) return;
    setChosen(n);
    setProblem(null);
    try {
      await save({ ...current, rounds: n });
    } catch (e) {
      setProblem(settingsFailureText(e));
    } finally {
      setChosen(null);
    }
  };
  return (
    <section className="coinjoin-levels" data-testid="coinjoin-levels" aria-labelledby={`${id}-title`}>
      <h3 className="coinjoin-levels-title" id={`${id}-title`}>
        {CoinJoinText.levelTitle}
      </h3>
      {settings.isError && (
        <p className="form-problem" role="alert" data-testid="coinjoin-levels-error">
          {failureText(settings.error)}
        </p>
      )}
      {current && (
        <fieldset className="radio-group coinjoin-level-group">
          <legend className="sr-only">{CoinJoinText.levelTitle}</legend>
          {LEVELS.map((l) => (
            <label key={l.id} className="coinjoin-level" data-testid={`coinjoin-level-${l.id}`}>
              <input
                type="radio"
                name={`${id}-level`}
                checked={rounds === l.rounds}
                // Not `disabled` while a level saves: that would drop the keyboard focus out of
                // the group; `pick` takes one write at a time.
                aria-disabled={chosen !== null || undefined}
                onChange={() => void pick(l.rounds)}
              />
              <Icon id={l.id === "intermediate" ? "coinjoinShuffle" : "coinjoinProtected"} size={24} className="coinjoin-level-icon" />
              <span className="coinjoin-level-text">
                <span className="coinjoin-level-title">{l.title}</span>
                <span className="coinjoin-level-time">
                  {CoinJoinText.roundsOf(l.rounds)} · {l.time}
                </span>
              </span>
            </label>
          ))}
          {rounds !== undefined && levelOf(rounds) === "custom" && (
            <label className="coinjoin-level" data-testid="coinjoin-level-custom">
              <input type="radio" name={`${id}-level`} checked readOnly disabled />
              <span className="coinjoin-level-text">
                <span className="coinjoin-level-title">{CoinJoinText.custom(rounds)}</span>
                <span className="field-hint">{CoinJoinText.customHint}</span>
              </span>
            </label>
          )}
        </fieldset>
      )}
      {problem && (
        <p className="form-problem" role="alert" data-testid="coinjoin-level-problem">
          {problem}
        </p>
      )}
    </section>
  );
}

/** dash-qt's panel, its progress tooltip and the advanced view's session table (QT-042, QT-047), in a
 * sheet so the page never moves under it. Exact amounts: a denomination is its digits. */
function SessionDetails({ status, network }: { status: CoinJoinStatus; network: NetworkInfo }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <ActionOnPhone variant="tintedGray" size="small" icon="list" tone="gray" data-testid="coinjoin-details-open" onClick={() => setOpen(true)}>
        {CoinJoinText.details}
      </ActionOnPhone>
      {open && (
        <Sheet title={CoinJoinText.details} width="large" testId="coinjoin-details" onClose={() => setOpen(false)}>
          <SessionDetailsBody status={status} network={network} />
        </Sheet>
      )}
    </>
  );
}

function SessionDetailsBody({ status, network }: { status: CoinJoinStatus; network: NetworkInfo }) {
  const t = useT();
  const amount = useCoinJoinExact(network);
  const masked = useMaskedAmount(network);
  const shown = (duffs: number) => masked ?? amount(duffs);
  const { progress, amountAndRounds: ar } = status;
  const pct = (n: number) => `${Math.floor(n)}%`;
  return (
    <div className="coinjoin-details">
      <dl className="coinjoin-details-list">
        <DetailRow label={CoinJoinText.overallProgress} testId="coinjoin-detail-progress">
          {pct(progress.overallPercent)}
          <span className="field-hint coinjoin-detail-note">
            {CoinJoinText.denominated} {pct(progress.denominatedPercent)} · {CoinJoinText.partiallyMixed} {pct(progress.partiallyMixedPercent)} ·{" "}
            {CoinJoinText.mixed} {pct(progress.mixedPercent)}
          </span>
          <span className="field-hint coinjoin-detail-note">{CoinJoinText.averageRounds(progress.averageRounds.toFixed(2), ar.rounds)}</span>
        </DetailRow>
        <DetailRow label={CoinJoinText.amountAndRounds} testId="coinjoin-detail-amount">
          <bdi dir="ltr">{shown(ar.amount)}</bdi> / {CoinJoinText.roundsOf(ar.rounds)}
          {ar.insufficientInputs && <span className="field-hint coinjoin-detail-note">{CoinJoinText.notEnoughInputs}</span>}
        </DetailRow>
        <DetailRow label={CoinJoinText.submittedDenominations} testId="coinjoin-detail-denoms">
          {status.submittedDenominations.length === 0 ? "—" : <bdi dir="ltr">{status.submittedDenominations.map(shown).join(", ")}</bdi>}
        </DetailRow>
        <DetailRow label={CoinJoinText.queueSize} testId="coinjoin-detail-queue">
          {status.queueSize}
        </DetailRow>
      </dl>
      <div className="table-card coinjoin-sessions" data-testid="coinjoin-sessions">
        {status.sessions.length === 0 ? (
          <p className="field-hint">{CoinJoinText.noSessions}</p>
        ) : (
          <DataList
            testId="coinjoin-sessions-table"
            caption={CoinJoinText.sessions}
            rows={status.sessions.map((s, i) => ({ s, key: s.proTxHash ?? `${s.service ?? ""}#${i}` }))}
            rowKey={(r) => r.key}
            columns={[
              { id: "masternode", header: t("coinjoin.sessionColumns.masternode"), className: "mono", cell: ({ s }) => (s.service ? <bdi>{s.service}</bdi> : "—"), phone: "title" },
              { id: "denomination", header: t("coinjoin.sessionColumns.denomination"), cell: ({ s }) => (s.denomination === null ? "—" : <bdi dir="ltr">{shown(s.denomination)}</bdi>), phone: "trailing" },
              { id: "state", header: t("coinjoin.sessionColumns.state"), cell: ({ s }) => POOL_STATE_TEXT[s.state], phone: "subtitle" },
              { id: "entries", header: t("coinjoin.sessionColumns.entries"), numeric: true, cell: ({ s }) => s.entries },
              { id: "lastMessage", header: t("coinjoin.sessionColumns.lastMessage"), cell: ({ s }) => (s.lastMessage === null ? "—" : poolMessageText(s.lastMessage)) },
            ]}
          />
        )}
      </div>
    </div>
  );
}
