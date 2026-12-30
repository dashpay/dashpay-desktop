// Shared masternodes (MG-10 §2, MG-10b S5, S6): Start or join (`sh-start`), the coordinator's setup
// wizard (`sh-setup`, `sh-terms`), and the session sheet (`sh-session`, `sh-join`, `sh-close`) for
// registrations, dissolutions together and key changes. Every session screen renders the engine's
// `next` (D2); Discard shows only while the engine says the session is `discardable`; Abandon only while its recovery read lists it (`abandonCharge`),
// confirming and granting exactly that charge. Sign, Send
// and Send again confirm the exact `debit` and take a `masternodeOp{debit}` grant, where this network
// sends (`sh-sign-confirm`, `sh-send-confirm`, `sh-resend-confirm`). A dissolution together sends
// where this network sends; a key change never sends in this version (D14, MG's ruling).

import { summaryMark } from "../../components/stepSummary";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import type { NetworkInfo, ProTxOperation, SharedImport, SharedSession, UnreadableSession, WalletSummary } from "../../api/generated/types";
import { useBackend, useSyncStatus } from "../../api/queries";
import { runWithSharedGrant } from "../../masternodes/sharedGrant";
import { saveText } from "../../app/files";
import { Said } from "../../api/errorText";
import { openActivity, useUi } from "../../app/ui";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { showToast } from "../../components/toast";
import { chainOf, useDisplay } from "../../format/display";
import { shortDate } from "../../governance/model";
import { formatLocale, useT } from "../../i18n";
import { useMasternodeOperations, useMasternodes, useMasternodesRefresh, useSharedCapability, useSharedSession, useSharedSessions, useSharedUnreadable } from "../../masternodes/queries";
import { rowName } from "../../masternodes/model";
import { handoffRefusedText, togetherOperation } from "../../masternodes/operations";
import {
  abandonNeedsOwnFirst,
  approveMaintenanceCap,
  basisPoints,
  canAbandon,
  canDiscard,
  DEFAULT_FEE,
  isFunder,
  keyChangeLines,
  MAX_SHARED_FEE,
  feeRowValue,
  fundingLine,
  grantCap,
  handoffLine,
  joinEstimate,
  mainnetHoldsBack,
  renderSession,
  reservationNote,
  type SendAction,
  sendOffer,
  sentRowLine,
  sessionsInProgress,
  sharedErrorText,
  setupOff,
  setupSteps,
  signedOutText,
  sliceFor,
  spendBackAction,
  spendBackWayOut,
  spendBackLine,
  stageStep,
  termsDiff,
  togetherReturn,
  unreadableInProgress,
  warningText,
  wayOutShown,
  wayOutTxids,
} from "../../masternodes/shared";
import { sendErrorText } from "../pay/model";
import { CredentialField, CredentialFoot, useCredential } from "./credential";
import { MoreMenu, Notice, useOneStepPerClick } from "./common";
import { SharedSetup } from "./SharedSetup";

const P = "masternodes.shared";
type ImportResult = Extract<SharedImport, { kind: "session" }>;

/** What the Start/Join sheet hands on: a session to open, with the import that opened it. */
export interface OpenSession {
  id: string;
  imported: ImportResult | null;
}

export function useSharedText(network: NetworkInfo) {
  const shown = useDisplay(network);
  /** Exact: what these sheets state is approved, compared (`termsDiff`) or paid. */
  const dash = shown.withUnit;
  const balance = useUi((s) => s.discreet) ? shown.masked : dash;
  const t = useT();
  return { shown, dash, balance, networkName: network.kind === "devnet" ? network.dirName : t(`network.${network.kind}`) };
}

const LANDING = ["choose", "terms", "invitation"] as const;
type LandingStep = (typeof LANDING)[number];

/** `sh-start`: a wizard (§2.1). Choose start or join, with sessions in progress beneath; Start opens
 * the setup; Join shows the terms, then reads a pasted or opened message and opens its session. */
export function SharedStartSheet({ wallet, network, onClose, onOpen }: { wallet: WalletSummary; network: NetworkInfo; onClose: () => void; onOpen: (s: OpenSession) => void }) {
  const t = useT();
  const b = useBackend();
  const refresh = useMasternodesRefresh();
  const { dash, networkName } = useSharedText(network);
  const capability = useSharedCapability(wallet.walletId);
  const sessions = useSharedSessions(wallet.walletId);
  const unreadable = useSharedUnreadable(wallet.walletId);
  const [discarding, setDiscarding] = useState<UnreadableSession | null>(null);
  const [abandoning, setAbandoning] = useState<UnreadableSession | null>(null);
  const [step, setStep] = useState<LandingStep>("choose");
  const [picked, setPicked] = useState<"start" | "join" | null>(null);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notes, setNotes] = useState<string[]>([]);
  const [setup, setSetup] = useState(false);
  const id = useId();
  const prefs = useUi((s) => s.prefs);
  const v24Unseen = !!capability.data && capability.data.v24 !== "active";
  const watchOnly = wallet.watchOnly ? t(`${P}.landing.watchOnly`) : null;
  const setupDisabled = !watchOnly && setupOff(network, prefs) !== null;
  const off = watchOnly ? null : setupDisabled ? "mainnet" : v24Unseen ? "v24" : null;
  const startOff = off
    ? setupDisabled && network.kind !== "mainnet"
      ? t("settings.experimental.disabledInSettings")
      : t(`${P}.landing.startOff.${off}`, { network: networkName })
    : null;
  const joinOff = off
    ? setupDisabled && network.kind !== "mainnet"
      ? t("settings.experimental.disabledInSettings")
      : t(`${P}.landing.joinOff.${off}`, { network: networkName })
    : null;
  const choice = watchOnly ? null : startOff ? "join" : (picked ?? "start");
  const oneStepPerClick = useOneStepPerClick(step);
  const choices = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // Start's radio had focus and is now off: focus moves to the choice that's checked instead.
    const group = choices.current;
    const focused = document.activeElement;
    const lost = focused === null || focused === document.body || (group?.contains(focused) && (focused as HTMLInputElement).disabled);
    if (startOff && lost) group?.querySelector<HTMLInputElement>("input:checked:not(:disabled)")?.focus();
  }, [startOff]);

  const slice = sliceFor(network, prefs);
  /** Routes each import by slice (D14): a session opens its sheet; a standby reads "saved". */
  const route = (results: SharedImport[]) => {
    const lines: string[] = [];
    for (const r of results) {
      if (r.kind === "standby") lines.push(r.stored ? t(`${P}.standbySaved`) : t(`${P}.standbyHeld`));
      else if (r.session.kind !== "registration" && !slice.maintenance) lines.push(t(`${P}.savedReadOnly`));
      else return onOpen({ id: r.session.id, imported: r });
    }
    setNotes(lines);
  };
  const run = async (f: () => Promise<SharedImport[] | null>) => {
    setBusy(true);
    setError(null);
    setNotes([]);
    try {
      const out = await f();
      if (out) route(out);
    } catch (e) {
      setError(sharedErrorText(e, { network: networkName, dash }));
    } finally {
      setBusy(false);
      void refresh();
    }
  };

  if (setup)
    return (
      <SharedSetup
        wallet={wallet}
        network={network}
        onClose={onClose}
        onBack={() => setSetup(false)}
        onCreated={(id) => onOpen({ id, imported: null })}
      />
    );

  const inProgress = sessionsInProgress(sessions.data, slice);
  const lost = unreadableInProgress(unreadable.data);
  if (discarding) return <DiscardUnreadable wallet={wallet} network={network} session={discarding} onDone={() => setDiscarding(null)} />;
  if (abandoning)
    return (
      <AbandonSheet
        wallet={wallet}
        network={network}
        code={abandoning.code}
        charge={abandoning.abandonCharge ?? 0}
        testId="sh-unreadable-abandon-confirm"
        abandon={(grant) => b.mnSharedAbandonUnreadable(wallet.walletId, abandoning.id, grant)}
        onDone={() => setAbandoning(null)}
      />
    );

  const index = LANDING.indexOf(step);
  // Start one leaves for the setup's own steps: until Join is picked, step 1 promises no Terms or Message.
  const path = step === "choose" && choice !== "join" ? LANDING.slice(0, 1) : LANDING;
  const startBlocked = choice === "start" && !capability.data;
  const readBlocked = busy || wallet.watchOnly || text.trim() === "";
  const next = () => {
    if (step === "choose") {
      if (choice === null || startBlocked) return;
      return choice === "start" ? setSetup(true) : setStep("terms");
    }
    if (step === "terms") return setStep("invitation");
    if (!readBlocked) void run(async () => [await b.mnSharedImport(wallet.walletId, text, null)]);
  };
  const back = () => {
    setError(null);
    setNotes([]);
    setStep(LANDING[index - 1]);
  };
  // Each radio is named by its title alone and described by its lines, so a reason is read once.
  const option = (value: "start" | "join", testId: string, lines: { key: string; text: string; testId?: string }[], disabled: boolean) => (
    <label className={disabled ? "mg-choice is-off" : "mg-choice"} data-testid={testId}>
      <input
        type="radio"
        name={`${id}-choice`}
        value={value}
        checked={choice === value}
        disabled={disabled}
        aria-labelledby={`${id}-${value}`}
        aria-describedby={[...lines.map((l) => `${id}-${l.key}`), ...(watchOnly ? [`${id}-watch-only`] : [])].join(" ")}
        data-autofocus={choice === value || undefined}
        onChange={() => setPicked(value)}
      />
      <span className="mg-choice-text">
        <strong id={`${id}-${value}`}>{t(`${P}.landing.${value}`)}</strong>
        {lines.map((l) => (
          <span key={l.key} className="mg-small mg-muted" id={`${id}-${l.key}`} data-testid={l.testId}>
            {l.text}
          </span>
        ))}
      </span>
    </label>
  );

  const body: Record<LandingStep, ReactNode> = {
    choose: (
      <>
        {watchOnly && (
          <div id={`${id}-watch-only`}>
            <Notice tone="info" testId="sh-watch-only">
              {watchOnly}
            </Notice>
          </div>
        )}
        <div className="mg-choices" role="radiogroup" aria-labelledby={`${id}-heading`} ref={choices}>
          {option("start", "sh-start-one", startOff ? [{ key: "start-off", text: startOff, testId: "sh-start-off" }] : [{ key: "start-line", text: t(`${P}.landing.startText`) }], !!watchOnly || !!startOff)}
          {option("join", "sh-join", [{ key: "join-line", text: t(`${P}.landing.joinText`) }, ...(joinOff ? [{ key: "join-off", text: joinOff, testId: "sh-join-off" }] : [])], !!watchOnly)}
        </div>
        {inProgress.length + lost.length > 0 && (
          <section data-testid="sh-in-progress">
            <h4 className="mg-section-title">{t(`${P}.inProgress`)}</h4>
            <ul className="mg-list">
              {inProgress.map((s) => (
                <li key={s.id}>
                  <button type="button" className="mg-row mg-row-wide" data-testid={`sh-session-${s.code}`} onClick={() => onOpen({ id: s.id, imported: null })}>
                    <span className="mg-row-text">
                      <span className="mg-node-name">{t(`${P}.sessionRow`, { code: s.code })}</span>
                      <span className="mg-node-sub">
                        {s.kind !== "registration" && <>{t(`${P}.kind.${s.kind}`)} · </>}
                        {t(`${P}.role.${s.role}`)} · {t(`${P}.sessionStarted`, { date: shortDate(s.createdAt) })}
                      </span>
                    </span>
                  </button>
                </li>
              ))}
              {lost.map((s) => (
                <li key={s.id} className="mg-row mg-row-wide sh-unreadable" data-testid={`sh-unreadable-${s.code}`}>
                  <span className="mg-row-text">
                    <span className="mg-node-name">{t(`${P}.unreadable.title`, { code: s.code })}</span>
                    <span className="mg-node-sub">{t(s.discardable ? `${P}.unreadable.discardable` : `${P}.unreadable.mayBeOut`)}</span>
                  </span>
                  {s.discardable && (
                    <DashButton variant="plainRed" size="small" data-testid={`sh-unreadable-discard-${s.code}`} disabled={wallet.watchOnly} onClick={() => setDiscarding(s)}>
                      {t(`${P}.unreadable.discard`)}
                    </DashButton>
                  )}
                  {s.abandonable && s.abandonCharge !== null && (
                    <DashButton variant="plainRed" size="small" data-testid={`sh-unreadable-abandon-${s.code}`} disabled={wallet.watchOnly} onClick={() => setAbandoning(s)}>
                      {t(`${P}.session.abandon`)}
                    </DashButton>
                  )}
                </li>
              ))}
            </ul>
          </section>
        )}
      </>
    ),
    invitation: <LandingMessage id={id} wallet={wallet} text={text} onText={setText} busy={busy} error={error} notes={notes} onOpenFile={() => void run(() => b.mnSharedImportFile(wallet.walletId, null))} />,
    terms: (
      <dl className="mg-facts" data-testid="sh-facts">
        <dt>{t(`${P}.facts.shares`)}</dt>
        <dd>{t(`${P}.facts.sharesText`)}</dd>
        <dt>{t(`${P}.facts.coins`)}</dt>
        <dd>{t(`${P}.facts.coinsText`)}</dd>
        <dt>{t(`${P}.facts.leaving`)}</dt>
        <dd>{t(`${P}.facts.leavingText`)}</dd>
      </dl>
    ),
  };

  return (
    <Sheet title={t(`${P}.title`)} width="large" stepped testId="sh-start" focusKey={step} onClose={onClose}>
      <form
        className="mg-sheet-body form-stack"
        onSubmit={(e) => {
          e.preventDefault();
          next();
        }}
      >
        <div className="mg-wizard">
          <ol className="mg-steps" aria-label={t(`${P}.stages.label`)}>
            {path.map((s, i) => (
              <li key={s} data-n={i + 1} className={i < index ? "is-done" : undefined} aria-current={s === step ? "step" : undefined}>
                {t(`${P}.landing.steps.${s}`)}
              </li>
            ))}
          </ol>
          <div className="mg-step" data-testid={`sh-start-step-${step}`}>
            <h3 className="mg-step-title" id={`${id}-heading`}>
              {t(`${P}.landing.headings.${step}`)}
            </h3>
            {body[step]}
          </div>
        </div>
        <footer className="mg-sheet-footer mg-sheet-footer-sticky">
          <span className="mg-sheet-footer-note">{path.length > 1 && <span className="mg-step-of">{t(`${P}.setup.stepOf`, { step: String(index + 1), total: String(path.length) })}</span>}</span>
          <span className="mg-actions ph-footer is-pair">
            {index > 0 ? (
              <DashButton variant="tintedGray" size="medium" data-testid="sh-start-back" disabled={busy} onClick={(e) => oneStepPerClick(e) || back()}>
                {t(`${P}.setup.back`)}
              </DashButton>
            ) : (
              <DashButton variant="tintedGray" size="medium" data-testid="sh-start-cancel" onClick={(e) => oneStepPerClick(e) || onClose()}>
                {t(`${P}.setup.cancel`)}
              </DashButton>
            )}
            <DashButton
              type="submit"
              variant="filledBlue"
              size="medium"
              data-testid={step === "invitation" ? "sh-read" : "sh-start-continue"}
              disabled={step === "choose" ? choice === null || startBlocked : step === "invitation" && readBlocked}
              onClick={oneStepPerClick}
            >
              {t(`${P}.setup.next`)}
            </DashButton>
          </span>
        </footer>
      </form>
    </Sheet>
  );
}

/** `sh-start`'s last step: any shared-masternode message is pasted or opened here. A watch-only
 * wallet reads none, and says why. */
export function LandingMessage({ id, wallet, text, onText, busy, error, notes, onOpenFile }: { id: string; wallet: WalletSummary; text: string; onText: (text: string) => void; busy: boolean; error: string | null; notes: string[]; onOpenFile: () => void }) {
  const t = useT();
  return (
    <>
      {wallet.watchOnly ? (
        <Notice tone="info" testId="sh-watch-only">
          {t(`${P}.landing.watchOnly`)}
        </Notice>
      ) : (
        <p className="mg-small mg-muted" data-testid="sh-message-text">
          {t(`${P}.landing.messageText`)}
        </p>
      )}
      <div className="form-field">
        <label htmlFor={`${id}-paste`}>{t(`${P}.pasteLabel`)}</label>
        <textarea
          id={`${id}-paste`}
          data-autofocus
          className="mg-json"
          rows={5}
          spellCheck={false}
          data-testid="sh-paste"
          value={text}
          disabled={busy || wallet.watchOnly}
          onChange={(e) => onText(e.target.value)}
        />
      </div>
      <span className="mg-actions">
        <DashButton variant="tintedBlue" size="small" data-testid="sh-open-file" disabled={busy || wallet.watchOnly} onClick={onOpenFile}>
          {t(`${P}.openFile`)}
        </DashButton>
      </span>
      <p className="form-problem" role="alert" data-testid="sh-import-error">
        {error}
      </p>
      {notes.length > 0 && (
        <p className="mg-muted" role="status" data-testid="sh-import-note">
          {notes.join(" ")}
        </p>
      )}
    </>
  );
}

/** Discard of a session this wallet can't read: the same question as a readable one, without amounts it can't know. */
function DiscardUnreadable({ wallet, network, session, onDone }: { wallet: WalletSummary; network: NetworkInfo; session: UnreadableSession; onDone: () => void }) {
  const t = useT();
  const { dash, networkName } = useSharedText(network);
  const b = useBackend();
  const refresh = useMasternodesRefresh();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const discard = async () => {
    setBusy(true);
    try {
      await b.mnSharedDiscard(wallet.walletId, session.id);
      onDone();
    } catch (e) {
      setError(sharedErrorText(e, { network: networkName, dash }));
    } finally {
      setBusy(false);
      void refresh();
    }
  };
  return (
    <Sheet title={t(`${P}.unreadable.title`, { code: session.code })} width="small" testId="sh-unreadable-confirm" onClose={onDone}>
      <div className="mg-sheet-body form-stack mg-step">
        <p>{t(`${P}.unreadable.discardable`)}</p>
        <p className="form-problem" role="alert" data-testid="sh-unreadable-error">
          {error}
        </p>
        <footer className="mg-sheet-footer">
          <span className="mg-actions">
            <DashButton variant="tintedGray" size="medium" data-testid="sh-unreadable-cancel" data-autofocus onClick={onDone}>
              {t(`${P}.close.cancel`)}
            </DashButton>
            <DashButton variant="plainRed" size="medium" data-testid="sh-unreadable-confirm-discard" disabled={busy} onClick={() => void discard()}>
              {t(`${P}.unreadable.discard`)}
            </DashButton>
          </span>
        </footer>
      </div>
    </Sheet>
  );
}

/** Abandon's confirm (§9.3, MG-10 §2.3.3): the exact fee, "can't be undone" ticked, the
 * passphrase, then one call. The grant's cap is that fee, so the call can charge nothing more. */
function AbandonSheet({ wallet, network, code, charge, again = false, testId, abandon, onDone }: { wallet: WalletSummary; network: NetworkInfo; code: string; charge: number; again?: boolean; testId: string; abandon: (grant: string) => Promise<unknown>; onDone: () => void }) {
  const t = useT();
  const b = useBackend();
  const { dash, balance, networkName } = useSharedText(network);
  const refresh = useMasternodesRefresh();
  const credential = useCredential(wallet.walletId, t(`${P}.abandon.ask`), null);
  const [busy, setBusy] = useState(false);
  const [understood, setUnderstood] = useState(false);
  const [ownFirst, setOwnFirst] = useState(false);
  const [cause, setCause] = useState<unknown>(null);
  const acting = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const run = async () => {
    if (acting.current || !credential.ready || !understood) return;
    acting.current = true;
    setBusy(true);
    setOwnFirst(false);
    setCause(null);
    try {
      const out = await runWithSharedGrant({
        mounted,
        authorize: () => credential.authorize({ kind: "masternodeOp", maxDuffs: charge }),
        call: (grantId) => abandon(grantId),
        revoke: (grantId) => b.revokeGrant(grantId),
      });
      if (out.kind === "done" && mounted.current) onDone();
    } catch (e) {
      if (!mounted.current) return;
      if (abandonNeedsOwnFirst(e)) setOwnFirst(true);
      else setCause(e);
    } finally {
      acting.current = false;
      if (mounted.current) setBusy(false);
      void refresh();
    }
  };
  return (
    <Sheet title={t(`${P}.session.title`, { code })} width="small" testId={testId} closable={!busy} onClose={onDone}>
      <form
        className="mg-sheet-body form-stack mg-step"
        onSubmit={(e) => {
          e.preventDefault();
          void run();
        }}
      >
        <p data-testid={`${testId}-text`} {...summaryMark(t("components.pinStep.abandonShare", { amount: dash(charge) }))}>{t(`${P}.abandon.question`, { charge: dash(charge) })}</p>
        {again && <p data-testid={`${testId}-again`}>{t(`${P}.spendBack.again`, { charge: dash(charge) })}</p>}
        <p className="mg-muted">{t(`${P}.abandon.after`)}</p>
        <label className="mg-choice">
          <input type="checkbox" data-testid={`${testId}-understand`} checked={understood} disabled={busy} onChange={(e) => setUnderstood(e.target.checked)} />
          <span className="mg-choice-text">{t(`${P}.abandon.understand`)}</span>
        </label>
        <CredentialFoot c={credential}>
          <CredentialField c={cause ? { ...credential, error: sharedErrorText(cause, { network: networkName, dash, balance }) } : credential} busy={busy} testId={testId} />
          {ownFirst && (
            <div className="mg-notice mg-notice-info" role="alert" data-testid={`${testId}-own-first`}>
              <span>{t(`${P}.abandon.ownFirst`)}</span>
              <DashButton variant="tintedGray" size="small" data-testid={`${testId}-open-activity`} onClick={() => openActivity()}>
                {t(`${P}.abandon.openActivity`)}
              </DashButton>
            </div>
          )}
          <footer className="mg-sheet-footer">
            <span className="mg-actions">
              <DashButton variant="tintedGray" size="medium" data-testid={`${testId}-cancel`} data-autofocus disabled={busy} onClick={onDone}>
                {t(`${P}.close.cancel`)}
              </DashButton>
              <DashButton type="submit" variant="plainRed" size="medium" data-testid={`${testId}-abandon`} disabled={busy || !understood || !credential.ready || wallet.watchOnly}>
                {t(`${P}.session.abandon`)}
              </DashButton>
            </span>
          </footer>
        </CredentialFoot>
      </form>
    </Sheet>
  );
}

/** D50's Send again: the latest spend back's saved bytes once more, under a grant of exactly its charge. */
function ResendAbandonSheet({ wallet, network, code, charge, resend, onDone }: { wallet: WalletSummary; network: NetworkInfo; code: string; charge: number; resend: (grant: string) => Promise<unknown>; onDone: () => void }) {
  const t = useT();
  const b = useBackend();
  const { dash, balance, networkName } = useSharedText(network);
  const refresh = useMasternodesRefresh();
  const credential = useCredential(wallet.walletId, t(`${P}.abandon.ask`), null);
  const [busy, setBusy] = useState(false);
  const [cause, setCause] = useState<unknown>(null);
  const acting = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const testId = "sh-resend-abandon";
  const run = async () => {
    if (acting.current || !credential.ready) return;
    acting.current = true;
    setBusy(true);
    setCause(null);
    try {
      const out = await runWithSharedGrant({
        mounted,
        authorize: () => credential.authorize({ kind: "masternodeOp", maxDuffs: charge }),
        call: (grantId) => resend(grantId),
        revoke: (grantId) => b.revokeGrant(grantId),
      });
      if (out.kind === "done" && mounted.current) onDone();
    } catch (e) {
      if (mounted.current) setCause(e);
    } finally {
      acting.current = false;
      if (mounted.current) setBusy(false);
      void refresh();
    }
  };
  return (
    <Sheet title={t(`${P}.session.title`, { code })} width="small" testId={testId} closable={!busy} onClose={onDone}>
      <form
        className="mg-sheet-body form-stack mg-step"
        onSubmit={(e) => {
          e.preventDefault();
          void run();
        }}
      >
        <p data-testid={`${testId}-text`} {...summaryMark(t("components.pinStep.sendAgainExact", { amount: dash(charge) }))}>{t(`${P}.spendBack.resendConfirm`, { charge: dash(charge) })}</p>
        <CredentialFoot c={credential}>
          <CredentialField c={cause ? { ...credential, error: sharedErrorText(cause, { network: networkName, dash, balance }) } : credential} busy={busy} testId={testId} />
          <footer className="mg-sheet-footer">
            <span className="mg-actions">
              <DashButton variant="tintedGray" size="medium" data-testid={`${testId}-cancel`} data-autofocus disabled={busy} onClick={onDone}>
                {t(`${P}.close.cancel`)}
              </DashButton>
              <DashButton type="submit" variant="filledBlue" size="medium" data-testid={`${testId}-send`} disabled={busy || !credential.ready || wallet.watchOnly}>
                {t(`${P}.spendBack.sendAgain`)}
              </DashButton>
            </span>
          </footer>
        </CredentialFoot>
      </form>
    </Sheet>
  );
}

const STAGES = ["invite", "collect", "lock", "approvals", "signatures", "send"] as const;

function StageStrip({ s }: { s: SharedSession }) {
  const t = useT();
  const at = stageStep(s);
  return (
    <ol className="sh-stages" aria-label={t(`${P}.stages.label`)} aria-live="polite" data-testid="sh-stages">
      {STAGES.map((k, i) => (
        <li key={k} className={i + 1 < at ? "sh-stage-done" : i + 1 === at ? "sh-stage-now" : undefined} aria-current={i + 1 === at ? "step" : undefined}>
          {i + 1} {t(`${P}.stages.${k}`)}
        </li>
      ))}
    </ol>
  );
}

function rowChip(s: SharedSession, r: SharedSession["rows"][number], t: Tr): string {
  if (r.fundingSigned) return t(`${P}.session.chip.signed`);
  if (r.approved) return t(`${P}.session.chip.approved`);
  if (r.contributed && s.stage.kind === "draft") return t(`${P}.session.chip.contributed`);
  return t(`${P}.session.chip.waiting`);
}

/** `sh-session`: one session, rendered from `next` (§2.3, §2.3.1). */
export function SharedSessionSheet({ wallet, network, open, onClose }: { wallet: WalletSummary; network: NetworkInfo; open: OpenSession; onClose: () => void }) {
  const t = useT();
  const b = useBackend();
  const prefs = useUi((s) => s.prefs);
  const refresh = useMasternodesRefresh();
  const { dash, balance, networkName } = useSharedText(network);
  const capability = useSharedCapability(wallet.walletId);
  const query = useSharedSession(wallet.walletId, open.id);
  /** The record a command returned, shown at once; the event re-reads the rest (§3.5). */
  const [latest, setLatest] = useState<SharedSession | null>(open.imported?.session ?? null);
  const [sentOperation, setSentOperation] = useState<ProTxOperation | null>(null);
  const [imported, setImported] = useState<ImportResult | null>(open.imported);
  const [busy, setBusy] = useState(false);
  const [cause, setCause] = useState<unknown>(null);
  const [reply, setReply] = useState("");
  const [closing, setClosing] = useState(false);
  const [feeOpen, setFeeOpen] = useState(false);
  const [unlocking, setUnlocking] = useState(false);
  const [abandoning, setAbandoning] = useState<false | "first" | "again">(false);
  const [resendingAbandon, setResendingAbandon] = useState(false);
  const [pickedShare, setPickedShare] = useState<number | null>(null);
  const [confirming, setConfirming] = useState<SendAction | null>(null);
  const [wayOut, setWayOut] = useState<boolean | null>(null);
  const [actorFeeAccepted, setActorFeeAccepted] = useState(false);
  const acting = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const replyId = useId();
  const setupOffId = useId();
  const saved = pick(query.data, latest);
  const s: SharedSession | null = saved?.kind === "dissolve_together" && saved.stage.kind === "combined" && sentOperation
    ? { ...saved, stage: { kind: "sent" }, next: "wait", discardable: false, txid: sentOperation.txid }
    : saved;
  const debit = s?.debit ?? 0;
  const credential = useCredential(wallet.walletId, t(`${P}.session.ask`), null);
  const sync = useSyncStatus();
  const nodes = useMasternodes(wallet.walletId, !!s && s.kind !== "registration");
  const ops = useMasternodeOperations(wallet.walletId, s?.kind === "dissolve_together");
  /** A hand-off needs SPV running with a peer (§2.3.3); signing a contribution doesn't. */
  const disconnected = !!sync.data && (!sync.data.running || sync.data.connectedPeers === 0);

  if (!s)
    return (
      <Sheet title={t(`${P}.title`)} width="large" testId="sh-session" onClose={onClose}>
        <div className="mg-sheet-body form-stack mg-step" data-testid="sh-session-state">
          {query.isError ? (
            <>
              <p className="form-problem" role="alert">
                {t(`${P}.session.readFailed`, { reason: sharedErrorText(query.error, { network: networkName, session: null, dash, balance }) })}
              </p>
              <span className="mg-actions">
                <DashButton variant="tintedGray" size="medium" data-testid="sh-session-retry" onClick={() => void query.refetch()}>
                  {t(`${P}.session.retry`)}
                </DashButton>
                <DashButton variant="filledBlue" size="medium" data-testid="sh-session-close" onClick={onClose}>
                  {t(`${P}.close.cancel`)}
                </DashButton>
              </span>
            </>
          ) : (
            <p className="mg-muted" aria-live="polite">
              {t(`${P}.session.loading`)}
            </p>
          )}
        </div>
      </Sheet>
    );
  const v = renderSession(s, sliceFor(network, prefs));
  const offered = sendOffer(s, network, wallet.watchOnly, prefs);
  const handoffHeld = disconnected && (offered === "send" || offered === "resend" || v.primary === "sendMaintenance");
  const maintenance = s.kind !== "registration";
  /** The read holds a pending spend back's Send again while SPV is stopped. */
  const spendBackHeld = !!sync.data && !sync.data.running && v.row === "abandoning" && s.abandonSpend?.state === "uncertain" && s.resendAbandonCharge === null;
  const mainnetOff = mainnetHoldsBack(s, network, prefs);
  const offSetup = setupOff(network, prefs);
  const setupDescribed = offSetup ? setupOffId : undefined;
  // Join waits for v24, as the landing says (issue 1592): the engine would refuse it before then.
  const v24Waits = !!capability.data && capability.data.v24 !== "active" ? t(`${P}.landing.joinOff.v24`, { network: networkName }) : null;
  const steps = setupSteps(s, sliceFor(network, prefs));
  const showWayOut = wayOutShown(s, v.row);
  const wayOutOpen = wayOut ?? showWayOut === "expanded";
  const refusedSentence = (code: string) => sendErrorText({ code, message: "", data: null }, chainOf(network))?.text ?? null;
  const handoff = handoffLine(s, refusedSentence);
  const spendBack = v.row === "abandoning" ? spendBackAction(s) : null;
  const openShares = s.rows.filter((r) => !r.ownerAddress);
  const joinShare = openShares.length === 1 ? openShares[0]!.index : pickedShare;
  const joinRow = s.rows.find((r) => r.index === joinShare) ?? null;
  const ctx = { network: networkName, session: s, dash, balance };
  const error = cause ? sharedErrorText(cause, ctx) : null;
  const coordinatorLabel = s.rows[0]?.label ?? "";
  const act = async (f: () => Promise<{ session: SharedSession } | null>) => {
    if (acting.current) return;
    acting.current = true;
    setBusy(true);
    setCause(null);
    try {
      const out = await f();
      if (mounted.current && out) setLatest(out.session);
    } catch (e) {
      if (mounted.current) setCause(e);
    } finally {
      acting.current = false;
      if (mounted.current) setBusy(false);
      void refresh();
    }
  };
  /** A call under a `masternodeOp` grant capped at `cap`; nothing when the passphrase is refused. */
  const granted = (cap: number, call: (grant: string) => Promise<{ session: SharedSession }>) =>
    act(async () => {
      const out = await runWithSharedGrant({
        mounted,
        authorize: () => credential.authorize({ kind: "masternodeOp", maxDuffs: cap }),
        call,
        revoke: (grantId) => b.revokeGrant(grantId),
      });
      return out.kind === "done" ? out.value : null;
    });
  const signConsent = (call: (grant: string) => Promise<{ session: SharedSession }>) => granted(grantCap(v.primary === "lock" ? "lock" : "approve", s) ?? 0, call);
  /** Approve a dissolution together or a key change (§2.6, §2.7): the actor fee once accepted, else 0. */
  const approveMaintenance = () => granted(approveMaintenanceCap(s, actorFeeAccepted), (grant) => b.mnSharedApproveMaintenance(wallet.walletId, s.id, grant, actorFeeAccepted));
  /** Send a complete dissolution together, charged nothing: the approvals were (§2.7). */
  const sendMaintenance = () =>
    granted(0, async (grant) => {
      const sent = await b.mnSharedSendMaintenance(wallet.walletId, s.id, grant);
      if (sent.kind === "session") return { session: sent.session };
      setSentOperation(sent.operation);
      return { session: s };
    });
  const copyMessage = async () => {
    setCause(null);
    try {
      const m = await b.mnSharedMessage(wallet.walletId, s.id);
      await navigator.clipboard.writeText(m.text);
      showToast(t(`${P}.session.copied`));
    } catch (e) {
      setCause(e);
    }
  };
  const saveMessage = async () => {
    setCause(null);
    try {
      const m = await b.mnSharedMessage(wallet.walletId, s.id);
      await saveText(b, "sharedMasternodeMessage", m.fileName, m.text);
    } catch (e) {
      setCause(e);
    }
  };
  const pasteReply = () =>
    act(async () => {
      const r = await b.mnSharedImport(wallet.walletId, reply, s.id);
      setReply("");
      if (r.kind === "session") {
        if (r.session.id !== s.id) {
          setCause(new Said(t(`${P}.error.other_session`)));
          return { session: s };
        }
        setImported(r);
        return { session: r.session };
      }
      return { session: s };
    });
  const close = () => (canDiscard(s) ? setClosing(true) : onClose());
  const reserved = s.kind === "registration" ? debit : s.kind === "key_change" && isFunder(s) ? (s.fee ?? 0) : 0;

  const funding = fundingLine(s, dash);
  const diff = v.row === "approve" ? termsDiff(s.approvedTerms, s.terms, dash) : [];
  const sessionWarnings = s.warnings.map((w) => warningText(w, s)).filter((x): x is string => !!x);
  const importWarnings = imported ? imported.warnings.map((w) => warningText(w, s)).filter((x): x is string => !!x) : [];
  const counts = { joined: s.rows.filter((r) => r.contributed).length, approved: s.rows.filter((r) => r.approved).length, signed: s.rows.filter((r) => r.fundingSigned).length, total: s.rows.length };
  const togetherOp = togetherOperation(s, ops.data) ?? (sentOperation && togetherOperation(s, [sentOperation]));
  const waitingForTogetherOp = s.kind === "dissolve_together" && s.stage.kind === "sent" && togetherOp === null;
  const refused = togetherOp ? handoffRefusedText(togetherOp) : null;
  const rowText = v.row === "abandoning" ? (spendBackLine(s, refusedSentence) ?? "") : rowCopy(v.row, s, { coordinator: coordinatorLabel, dash, funding, counts, t, mainnet: network.kind === "mainnet" });
  const moreItems = [
    ...(steps.includes("fee") ? [{ id: "fee", title: t(`${P}.session.changeFee`), onSelect: () => setFeeOpen(true), disabled: !!offSetup }] : []),
    ...(steps.includes("unlock") ? [{ id: "unlock", title: t(`${P}.session.unlock`), onSelect: () => setUnlocking(true), disabled: !!offSetup }] : []),
  ];
  const keyLines = s.kind === "key_change" ? keyChangeLines(s) : [];
  const nodeRow = maintenance && s.proTxHash ? nodes.data?.masternodes.find((r) => r.proTxHash === s.proTxHash) : undefined;
  const actorFee = v.row === "togetherApprove" && s.actorFee !== null ? s.actorFee : null;
  const maintenanceCall = v.primary === "approveMaintenance" || v.primary === "sendMaintenance";
  const asks = (!offSetup && (v.primary === "lock" || v.primary === "approve")) || maintenanceCall;
  const title = maintenance ? t(`${P}.maintenanceTitle`, { kind: t(`${P}.kind.${s.kind as "key_change" | "dissolve_together"}`), code: s.code }) : t(`${P}.session.title`, { code: s.code });

  if (closing && canDiscard(s))
    return (
      <Sheet title={t(`${P}.close.title`)} width="small" testId="sh-close" onClose={() => setClosing(false)}>
        <div className="mg-sheet-body form-stack mg-step">
          <p>{reserved > 0 ? t(`${P}.close.text`, { debit: dash(reserved) }) : t(`${P}.close.textNothing`)}</p>
          <p className="form-problem" role="alert" data-testid="sh-close-error">
            {error}
          </p>
          <footer className="mg-sheet-footer">
            <DashButton variant="tintedGray" size="medium" data-testid="sh-close-cancel" onClick={() => setClosing(false)}>
              {t(`${P}.close.cancel`)}
            </DashButton>
            <span className="mg-actions">
              <DashButton
                variant="plainRed"
                size="medium"
                data-testid="sh-close-discard"
                disabled={busy}
                onClick={() =>
                  void (async () => {
                    setBusy(true);
                    try {
                      await b.mnSharedDiscard(wallet.walletId, s.id);
                      onClose();
                    } catch (e) {
                      setCause(e);
                    } finally {
                      setBusy(false);
                      void refresh();
                    }
                  })()
                }
              >
                {reserved > 0 ? t(`${P}.close.discard`, { debit: dash(reserved) }) : t(`${P}.close.discardNothing`)}
              </DashButton>
              <DashButton variant="filledBlue" size="medium" data-testid="sh-close-keep" data-autofocus onClick={onClose}>
                {t(`${P}.close.keep`)}
              </DashButton>
            </span>
          </footer>
        </div>
      </Sheet>
    );

  if (unlocking)
    return (
      <Sheet title={t(`${P}.session.unlock`)} width="small" testId="sh-unlock" onClose={() => setUnlocking(false)}>
        <div className="mg-sheet-body form-stack mg-step">
          <p>{t(`${P}.session.unlockConfirm`)}</p>
          <footer className="mg-sheet-footer">
            <span className="mg-actions">
              <DashButton variant="tintedGray" size="medium" data-testid="sh-unlock-cancel" data-autofocus onClick={() => setUnlocking(false)}>
                {t(`${P}.close.cancel`)}
              </DashButton>
              <DashButton
                variant="plainRed"
                size="medium"
                data-testid="sh-unlock-confirm"
                disabled={busy}
                onClick={() => {
                  setUnlocking(false);
                  void act(() => b.mnSharedUnlock(wallet.walletId, s.id));
                }}
              >
                {t(`${P}.session.unlock`)}
              </DashButton>
            </span>
          </footer>
        </div>
      </Sheet>
    );

  if (abandoning)
    return (
      <AbandonSheet
        wallet={wallet}
        network={network}
        code={s.code}
        charge={s.abandonCharge ?? 0}
        again={abandoning === "again"}
        testId="sh-abandon"
        abandon={async (grant) => setLatest(await b.mnSharedAbandon(wallet.walletId, s.id, grant))}
        onDone={() => setAbandoning(false)}
      />
    );
  if (resendingAbandon)
    return (
      <ResendAbandonSheet
        wallet={wallet}
        network={network}
        code={s.code}
        charge={s.resendAbandonCharge ?? 0}
        resend={async (grant) => setLatest(await b.mnSharedResendAbandon(wallet.walletId, s.id, grant))}
        onDone={() => setResendingAbandon(false)}
      />
    );

  if (confirming && confirming === offered)
    return (
      <SendConfirm
        wallet={wallet}
        network={network}
        session={s}
        action={confirming}
        held={handoffHeld}
        onDone={(next) => {
          if (next) setLatest(next);
          setConfirming(null);
        }}
      />
    );

  if (feeOpen) return <FeeSheet wallet={wallet} network={network} session={s} onDone={(next) => (next && setLatest(next), setFeeOpen(false))} />;

  return (
    <Sheet title={title} width="large" testId="sh-session" onClose={close}>
      <div className="mg-sheet-body form-stack mg-step" data-kind={s.kind}>
        {!maintenance && <StageStrip s={s} />}
        <p className="mg-muted mg-small" data-testid="sh-codes">
          {t(`${P}.session.checkCode`, { code: s.messageCode })} · {t(`${P}.session.sessionCode`, { code: s.code })}
        </p>
        {maintenance && s.proTxHash && (
          <dl className="mg-facts" data-testid="sh-masternode">
            <dt>{t(`${P}.session.masternode`)}</dt>
            <dd>
              {nodeRow && <span data-testid="sh-masternode-name">{rowName(nodeRow)}</span>}
              <span className="mono mg-hash sh-node-hash" data-testid="sh-masternode-hash">
                {s.proTxHash.slice(0, 32)}
                <wbr />
                {s.proTxHash.slice(32)}
              </span>
            </dd>
          </dl>
        )}
        <table className="sh-participants" data-testid="sh-participants">
          <thead>
            <tr>
              <th>{t(`${P}.session.participant`)}</th>
              <th>{t(`${P}.session.share`)}</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {s.rows.map((r) => (
              <tr key={r.index} data-testid={`sh-row-${r.index}`}>
                <td>
                  {r.label}
                  {r.mine && <span className="mg-muted"> ({t(`${P}.session.you`)})</span>}
                  {!maintenance && r.index === 0 && <span className="mg-node-sub">{t(`${P}.session.coordinator`)}</span>}
                </td>
                <td>{dash(r.amount)}</td>
                <td>{rowChip(s, r, t)}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {keyLines.length > 0 && (
          <ul className="sh-lines sh-key-lines mg-small" data-testid="sh-key-lines">
            {keyLines.map((l) => (
              <li key={l.field} data-testid={`sh-key-${l.field}`}>
                {t(l.field === "operator" ? `${P}.row.keyOperator` : `${P}.row.keyVoting`, {
                  from: l.from,
                  to: l.changes ? l.to : t(`${P}.row.keyUnchanged`),
                })}
              </li>
            ))}
          </ul>
        )}
        {!maintenance && (
        <dl className="mg-facts" data-testid="sh-terms">
          <dt>{t(`${P}.session.service`)}</dt>
          <dd>
            {s.terms.service}
            {s.terms.serviceRead && <span className="mg-node-sub">{t(`${P}.session.serviceRead`, { read: s.terms.serviceRead })}</span>}
          </dd>
          <dt>{t(`${P}.session.operator`)}</dt>
          <dd className="mono">{shortKey(s.terms.operatorPublicKey)}</dd>
          <dt>{t(`${P}.session.operatorShare`)}</dt>
          <dd>{t(`${P}.session.operatorShareValue`, { share: basisPoints(s.terms.operatorReward) })}</dd>
          <dt>{t(`${P}.session.voting`)}</dt>
          <dd className="mono">{s.terms.votingAddress}</dd>
          {s.nodeRunBy && (
            <>
              <dt>{t(`${P}.session.runBy`)}</dt>
              <dd>{s.nodeRunBy}</dd>
            </>
          )}
          <dt>{t(`${P}.session.early`)}</dt>
          <dd>{s.terms.earlyPeriodBlocks > 0 ? t(`${P}.session.earlyValue`, { blocks: s.terms.earlyPeriodBlocks, penalty: dash(s.terms.earlyPenalty) }) : t(`${P}.session.earlyNone`)}</dd>
          {s.fee !== null && (
            <>
              <dt>{t(`${P}.session.fee`)}</dt>
              <dd data-testid="sh-fee-value">{feeRowValue(s, dash, coordinatorLabel)}</dd>
            </>
          )}
        </dl>
        )}
        {sessionWarnings.map((w) => (
          <Notice key={w} tone="warning" testId="sh-warning">
            {w}
          </Notice>
        ))}
        {diff.length > 0 && (
          <Notice tone="warning" testId="sh-diff">
            {t(`${P}.row.changedSinceApproved`, { changes: diff.map((d) => `${d.before} → ${d.after}`).join(", ") })}
          </Notice>
        )}
        {refused ? (
          <Notice tone="warning" testId="sh-together-refused">
            {refused}
          </Notice>
        ) : !waitingForTogetherOp && (
          <p className="sh-row-copy" aria-live="polite" data-testid={`sh-row-${v.row}`}>
            {rowText}
          </p>
        )}
        {v.row === "togetherSendOff" && (
          <Notice tone="info" testId="sh-mainnet-note">
            {t(`${P}.mainnetSendNote`)}
          </Notice>
        )}
        {actorFee !== null && (
          <div data-testid="sh-actor-fee">
            <p>{t(`${P}.row.actorFee`, { fee: dash(actorFee) })}</p>
            <label className="mg-choice" data-testid="sh-actor-fee-accept">
              <input type="checkbox" checked={actorFeeAccepted} onChange={(e) => setActorFeeAccepted(e.target.checked)} />
              <span className="mg-choice-text">{t(`${P}.row.acceptActorFee`, { fee: dash(actorFee) })}</span>
            </label>
          </div>
        )}
        {spendBack && (
          <span className="mg-actions">
            {spendBack === "resend" ? (
              <DashButton variant="tintedGray" size="small" data-testid="sh-spend-back-resend" disabled={busy || wallet.watchOnly} onClick={() => setResendingAbandon(true)}>
                {t(`${P}.spendBack.sendAgain`)}
              </DashButton>
            ) : (
              <DashButton variant="plainRed" size="small" data-testid={`sh-spend-back-${spendBack}`} disabled={busy || wallet.watchOnly} onClick={() => setAbandoning("again")}>
                {t(`${P}.spendBack.${spendBack}`)}
              </DashButton>
            )}
          </span>
        )}
        {v.row === "join" && openShares.length > 1 && (
          <div className="mg-choices" role="radiogroup" aria-label={t(`${P}.session.pickShare`)} data-testid="sh-join-pick">
            <p className="mg-muted mg-small">{t(`${P}.session.pickShare`)}</p>
            {openShares.map((r) => (
              <label key={r.index} className="mg-choice" data-testid={`sh-join-pick-${r.index}`}>
                <input type="radio" name={`${replyId}-share`} checked={pickedShare === r.index} onChange={() => setPickedShare(r.index)} />
                <span className="mg-choice-text">{t(`${P}.session.pickShareOption`, { label: r.label, amount: dash(r.amount) })}</span>
              </label>
            ))}
          </div>
        )}
        {v.row === "join" && joinShare !== null && <p className="mg-muted">{joinEstimate(s, joinShare, dash)}</p>}
        {v.primary === "join" && (
          <p className="mg-muted mg-small" data-testid="sh-reservation-note">
            {reservationNote(network, prefs)}
          </p>
        )}
        {handoff && (
          <p className="mg-muted" data-testid="sh-handoff">
            {handoff}
          </p>
        )}
        {showWayOut && (
          <div data-testid="sh-way-out">
            <DashButton variant="tintedBlue" size="small" aria-expanded={wayOutOpen} data-testid="sh-way-out-toggle" onClick={() => setWayOut(!wayOutOpen)}>
              {t(`${P}.wayOut.title`)}
            </DashButton>
            {wayOutOpen && (
              <p className="mg-muted mg-small" data-testid="sh-way-out-text">
                {v.row === "abandoning" ? spendBackWayOut(s) : t(`${P}.abandon.ownFirst`)}{" "}
                <DashButton
                  variant="tintedBlue"
                  size="small"
                  data-testid="sh-way-out-activity"
                  onClick={() => {
                    onClose();
                    openActivity({ activityFilter: { kind: "txids", title: t(`${P}.sessionRow`, { code: s.code }), txids: wayOutTxids(s, v.row) } });
                  }}
                >
                  {t(`${P}.abandon.openActivity`)}
                </DashButton>
                {canAbandon(s) && v.row !== "abandoning" && (
                  <DashButton variant="plainRed" size="small" data-testid="sh-way-out-abandon" disabled={busy || wallet.watchOnly} onClick={() => setAbandoning("first")}>
                    {t(`${P}.session.abandon`)}
                  </DashButton>
                )}
              </p>
            )}
          </div>
        )}
        {(handoffHeld || spendBackHeld) && (
          <p className="mg-muted mg-small" data-testid="sh-spv-stopped">
            {t(`${P}.row.spvStopped`)}
          </p>
        )}
        {mainnetOff && (
          <Notice tone="info" testId="sh-mainnet-note">
            {network.kind === "mainnet" ? t(`${P}.mainnetSignNote`) : t("settings.experimental.disabledInSettings")}
          </Notice>
        )}
        {offSetup && steps.length > 0 && (
          <p className="mg-muted mg-small" id={setupOffId} data-testid="sh-setup-off">
            {offSetup}
          </p>
        )}
        {imported && (
          <div className="mg-notice mg-notice-info" data-testid="sh-import-panel">
            <span>
              {t(`${P}.importPanel.received`, { code: imported.receivedCode })}
              {importWarnings.map((w) => (
                <span key={w} className="sh-import-warning">
                  {" "}
                  {w}
                </span>
              ))}
            </span>
            <DashButton variant="tintedGray" size="small" data-testid="sh-import-dismiss" onClick={() => setImported(null)}>
              {t(`${P}.importPanel.dismiss`)}
            </DashButton>
          </div>
        )}
        {s.next !== "join" && s.stage.kind !== "confirmed" && s.stage.kind !== "dead" && s.stage.kind !== "conflicted" && (
          <div className="form-field">
            <label htmlFor={replyId}>{t(`${P}.session.pasteReply`)}</label>
            <textarea id={replyId} className="settings-textarea" rows={3} spellCheck={false} data-testid="sh-reply" value={reply} disabled={busy} onChange={(e) => setReply(e.target.value)} />
            <DashButton variant="tintedGray" size="small" data-testid="sh-reply-read" disabled={busy || reply.trim() === ""} onClick={() => void pasteReply()}>
              {t(`${P}.readPasted`)}
            </DashButton>
          </div>
        )}
        {/* The reply box stands between a warning and the passphrase: with one to read, a fee to accept or a send that is
            held, the way to it leads past. */}
        <CredentialFoot c={credential} asks={asks && sessionWarnings.length + diff.length + importWarnings.length === 0 && !refused && actorFee === null && !handoffHeld}>
          {asks && <CredentialField c={credential} busy={busy} testId="sh-credential" />}
          <p className="form-problem" role="alert" data-testid="sh-error">
            {error}
          </p>
          <footer className="mg-sheet-footer">
            <span className="mg-actions">
              <DashButton variant="tintedGray" size="medium" data-testid="sh-close-button" onClick={close}>
                {t(`${P}.session.close`)}
              </DashButton>
              {moreItems.length > 0 && <MoreMenu testId="sh-more" items={moreItems} />}
              {canAbandon(s) && v.row !== "abandoning" && (
                <DashButton variant="plainRed" size="medium" data-testid="sh-abandon-button" disabled={busy || wallet.watchOnly} onClick={() => setAbandoning("first")}>
                  {t(`${P}.session.abandon`)}
                </DashButton>
              )}
            </span>
            <span
              className="mg-actions"
              aria-live="polite"
              {...summaryMark(
                v.primary === "lock"
                  ? t("components.pinStep.shared.lock")
                  : v.primary === "approveMaintenance" && approveMaintenanceCap(s, actorFeeAccepted) > 0
                    ? t("components.pinStep.shared.approveFee", { amount: dash(approveMaintenanceCap(s, actorFeeAccepted)) })
                    : v.primary === "approve" || v.primary === "approveMaintenance"
                      ? t("components.pinStep.shared.approve")
                      : v.primary === "sendMaintenance"
                        ? t("components.pinStep.shared.sendDissolution")
                        : "",
              )}
            >
              {v.copy && (
                <>
                  <DashButton variant="tintedGray" size="medium" data-testid="sh-save" onClick={() => void saveMessage()}>
                    {t(`${P}.session.saveFile`)}
                  </DashButton>
                  <DashButton variant="filledBlue" size="medium" data-testid="sh-copy" onClick={() => void copyMessage()}>
                    {copyLabel(v.row, t)}
                  </DashButton>
                </>
              )}
              {v.primary === "join" && (
                <DashButton
                  variant="filledBlue"
                  size="medium"
                  data-testid="sh-join-button"
                  aria-describedby={setupDescribed}
                  why={offSetup ? null : v24Waits}
                  disabled={busy || wallet.watchOnly || !!offSetup || !!v24Waits || joinShare === null}
                  onClick={() => void act(() => b.mnSharedJoin(wallet.walletId, s.id, { shareIndex: joinShare, reward: { kind: "refund" } }))}
                >
                  {t(`${P}.row.joinButton`, { amount: dash(joinRow?.amount ?? 0) })}
                </DashButton>
              )}
              {v.primary === "lock" && (
                <DashButton variant="filledBlue" size="medium" data-testid="sh-lock" aria-describedby={setupDescribed} disabled={busy || !!offSetup || !credential.ready || wallet.watchOnly} onClick={() => void signConsent((g) => b.mnSharedLock(wallet.walletId, s.id, s.revision, g))}>
                  {t(`${P}.row.lockButton`)}
                </DashButton>
              )}
              {v.primary === "approve" && (
                <DashButton
                  variant="filledBlue"
                  size="medium"
                  data-testid="sh-approve"
                  aria-describedby={setupDescribed}
                  disabled={busy || !!offSetup || !credential.ready || wallet.watchOnly || !s.consentHash}
                  onClick={() => void signConsent((g) => b.mnSharedApprove(wallet.walletId, s.id, s.consentHash!, g))}
                >
                  {t(`${P}.row.approveButton`)}
                </DashButton>
              )}
              {v.primary === "approveMaintenance" && (
                <DashButton
                  variant="filledBlue"
                  size="medium"
                  data-testid="sh-approve-maintenance"
                  disabled={busy || !credential.ready || wallet.watchOnly || (actorFee !== null && !actorFeeAccepted)}
                  onClick={() => void approveMaintenance()}
                >
                  {t(`${P}.row.approveButton`)}
                </DashButton>
              )}
              {v.primary === "sendMaintenance" && (
                <DashButton variant="filledBlue" size="medium" data-testid="sh-send-maintenance" disabled={busy || handoffHeld || !credential.ready || wallet.watchOnly} onClick={() => void sendMaintenance()}>
                  {t(`${P}.row.togetherSendButton`)}
                </DashButton>
              )}
              {offered && (
                <DashButton variant={offered === "resend" ? "tintedGray" : "filledBlue"} size="medium" data-testid={`sh-${offered}`} disabled={busy || handoffHeld} onClick={() => setConfirming(offered)}>
                  {t(SEND_LABEL[offered])}
                </DashButton>
              )}
            </span>
          </footer>
        </CredentialFoot>
      </div>
    </Sheet>
  );
}

/** The newer of the query's record and the one a command returned (D4: the copy on screen is
 * the latest the wallet holds). */
function pick(a: SharedSession | undefined, b: SharedSession | null): SharedSession | null {
  if (!a) return b;
  if (!b) return a;
  return b.updatedAt > a.updatedAt || (b.updatedAt === a.updatedAt && b.revision > a.revision) ? b : a;
}

const shortKey = (k: string) => (k.length > 12 ? `${k.slice(0, 4)}…${k.slice(-4)}` : k);

type Tr = ReturnType<typeof useT>;

function copyLabel(row: string, t: Tr): string {
  switch (row) {
    case "waitingReplies":
      return t(`${P}.row.copyInvitation`);
    case "sendReply":
      return t(`${P}.row.copyReply`);
    case "sendApproval":
      return t(`${P}.row.copyApproval`);
    case "approvedCount":
      return t(`${P}.row.copyLocked`);
    case "sendSigned":
      return t(`${P}.row.copySigned`);
    case "waitingSigned":
      return t(`${P}.row.copySigning`);
    case "togetherSendApproval":
    case "keySendApproval":
      return t(`${P}.row.copyApproval`);
    case "keyWaiting":
      return t(`${P}.row.copyRequest`);
    case "keySendSignatures":
    case "togetherSendOff":
      return t(`${P}.row.copySignatures`);
    default:
      return t(`${P}.row.copyInvitation`);
  }
}

function rowCopy(
  row: string,
  s: SharedSession,
  x: { coordinator: string; dash: (d: number) => string; funding: string | null; counts: { joined: number; approved: number; signed: number; total: number }; t: Tr; mainnet?: boolean },
): string {
  const { t, coordinator, dash, funding, counts } = x;
  const debit = dash(s.debit ?? 0);
  const others = Math.max(0, counts.total - 1);
  switch (row) {
    case "join":
      return t(`${P}.row.join`);
    case "waitingReplies":
      return t(`${P}.row.waitingReplies`, { joined: Math.max(0, counts.joined - 1), total: others });
    case "sendReply":
      return [t(`${P}.row.sendReply`, { coordinator }), funding].filter(Boolean).join(" ");
    case "lock":
      return [t(`${P}.row.lockText`), funding].filter(Boolean).join(" ");
    case "approve":
      return funding ? t(`${P}.funding.ifSent`, { line: funding }) : "";
    case "sendApproval":
      return t(`${P}.row.sendApproval`, { coordinator });
    case "approvedCount":
      return t(`${P}.row.approvedCount`, { approved: counts.approved, total: counts.total });
    case "sign":
      return s.debit === null ? "" : t(`${P}.row.signText`, { debit, coordinator });
    case "signLater":
      return t(`${P}.row.signLater`);
    case "signedOut":
      return canAbandon(s) ? signedOutText() : "";
    case "sendSigned":
      return t(`${P}.row.sendSigned`, { coordinator });
    case "waitingSigned":
      return t(`${P}.row.waitingSigned`, { signed: counts.signed, total: others });
    case "send":
      return s.debit === null ? "" : t(`${P}.row.everyoneSigned`, { debit });
    case "sent":
      return sentRowLine(s);
    case "contested":
      return s.confirming ? t(`${P}.row.contested`, { count: s.confirming.confirmations }) : t(`${P}.row.contestedPending`);
    case "confirmed":
      return t(`${P}.row.confirmed`);
    case "dead":
      return t(`${P}.row.dead`);
    case "togetherApprove":
      return t(`${P}.row.togetherApprove`, { amount: dash(togetherReturn(s)) });
    case "togetherSendApproval":
      return t(`${P}.row.togetherSendApproval`);
    case "togetherSend":
    case "togetherSendOff":
      return t(`${P}.row.togetherSend`);
    case "dissolved":
      return t(`${P}.row.dissolved`);
    case "keyApprove":
      return t(`${P}.row.keyApprove`);
    case "keyApproveOff":
      return x.mainnet === false ? t("settings.experimental.disabledInSettings") : t(`${P}.row.keyApproveOff`);
    case "keyWaiting":
      return t(`${P}.row.maintenanceWaiting`, { signed: counts.approved, total: counts.total });
    case "keySendApproval":
      return t(`${P}.row.keySendApproval`);
    case "keySendSignatures":
      return t(`${P}.row.keySendSignatures`);
    case "keySendLater":
      return t(`${P}.row.keySendLater`);
    case "keyStale":
      return t(`${P}.row.keyStale`);
    case "keyStaleOther":
      return `${t(`${P}.row.keyStale`)} ${t(`${P}.row.keyStaleOther`)}`;
    case "keyConfirmed":
      return t(`${P}.row.keyConfirmed`);
    case "keyDead":
      return s.stage.kind === "dead" ? t(`${P}.row.keyDead.${s.stage.reason}`) : "";
    default:
      return "";
  }
}

const SEND_LABEL = { sign: `${P}.row.signButton`, send: `${P}.row.sendButton`, resend: `${P}.row.resendButton` } as const;

/** The confirm before Sign, Send or Send again (§2.3.1, §2.3.3): what leaves this wallet, the exact
 * `debit` that caps the `masternodeOp` grant, the passphrase, then the call. */
function SendConfirm({ wallet, network, session: s, action, held, onDone }: { wallet: WalletSummary; network: NetworkInfo; session: SharedSession; action: SendAction; held: boolean; onDone: (next: SharedSession | null) => void }) {
  const t = useT();
  const b = useBackend();
  const refresh = useMasternodesRefresh();
  const { dash, balance, networkName } = useSharedText(network);
  const cap = grantCap(action, s) ?? 0;
  const ask = t(action === "sign" ? `${P}.row.signAsk` : `${P}.row.sendAsk`);
  // A grant of a share's whole debit always asks on an encrypted vault: the signing window never covers it.
  const credential = useCredential(wallet.walletId, ask, null);
  const [busy, setBusy] = useState(false);
  const [cause, setCause] = useState<unknown>(null);
  const acting = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const text =
    action === "sign"
      ? t(`${P}.row.signText`, { debit: dash(cap), coordinator: s.rows[0]?.label ?? "" })
      : action === "send"
        ? t(`${P}.row.everyoneSigned`, { debit: dash(cap) })
        : t(`${P}.row.resendText`, { charge: dash(cap) });
  const funding = action === "resend" ? null : fundingLine(s, dash);
  const run = async () => {
    if (acting.current) return;
    acting.current = true;
    setBusy(true);
    setCause(null);
    try {
      const out = await runWithSharedGrant({
        mounted,
        authorize: () => credential.authorize({ kind: "masternodeOp", maxDuffs: cap }),
        call: (grantId) => (action === "sign" ? b.mnSharedSign(wallet.walletId, s.id, grantId) : b.mnSharedSend(wallet.walletId, s.id, grantId)),
        revoke: (grantId) => b.revokeGrant(grantId),
      });
      if (out.kind === "done" && mounted.current) onDone(out.value.session);
    } catch (e) {
      if (mounted.current) setCause(e);
    } finally {
      acting.current = false;
      if (mounted.current) setBusy(false);
      void refresh();
    }
  };
  return (
    <Sheet title={t(SEND_LABEL[action])} width="small" testId={`sh-${action}-confirm`} onClose={() => (!busy || (credential.stepOpen && !credential.answering)) && onDone(null)}>
      <div className="mg-sheet-body form-stack mg-step">
        <p data-testid={`sh-${action}-text`} {...summaryMark(t(`components.pinStep.shared.${action}`, { amount: dash(cap) }))}>{text}</p>
        {funding && (
          <p className="mg-muted" data-testid={`sh-${action}-funding`}>
            {funding}
          </p>
        )}
        {credential.prompt === "passphrase" && <p className="mg-muted mg-small">{ask}</p>}
        <CredentialFoot c={credential}>
          <CredentialField c={credential} busy={busy} testId={`sh-${action}-credential`} />
          {held && (
            <p className="mg-muted mg-small" data-testid={`sh-${action}-spv-stopped`}>
              {t(`${P}.row.spvStopped`)}
            </p>
          )}
          <p className="form-problem" role="alert" data-testid={`sh-${action}-error`}>
            {cause ? sharedErrorText(cause, { network: networkName, session: s, dash, balance }) : null}
          </p>
          <footer className="mg-sheet-footer">
            <span className="mg-actions">
              <DashButton variant="tintedGray" size="medium" data-testid={`sh-${action}-cancel`} disabled={busy} onClick={() => onDone(null)}>
                {t(`${P}.close.cancel`)}
              </DashButton>
              <DashButton variant="filledBlue" size="medium" data-testid={`sh-${action}-go`} disabled={busy || held || !credential.ready || credential.waitSecs > 0} onClick={() => void run()}>
                {t(SEND_LABEL[action])}
              </DashButton>
            </span>
          </footer>
        </CredentialFoot>
      </div>
    </Sheet>
  );
}

/** More ▸ Change network fee… (§2.2): only in a draft before any reply. */
function FeeSheet({ wallet, network, session, onDone }: { wallet: WalletSummary; network: NetworkInfo; session: SharedSession; onDone: (s: SharedSession | null) => void }) {
  const t = useT();
  const b = useBackend();
  const { dash, balance, networkName } = useSharedText(network);
  const [fee, setFee] = useState(String(session.fee ?? DEFAULT_FEE));
  const [cause, setCause] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const id = useId();
  const typed = /^\d{1,9}$/.test(fee.trim()) ? Number(fee.trim()) : null;
  const duffs = typed !== null && typed >= 1 && typed <= MAX_SHARED_FEE ? typed : null;
  return (
    <Sheet title={t(`${P}.feeSheet.title`)} width="small" testId="sh-fee" onClose={() => onDone(null)}>
      <div className="mg-sheet-body form-stack mg-step">
        <div className="form-field">
          <label htmlFor={id}>{t(`${P}.feeSheet.label`)}</label>
          <input id={id} inputMode="numeric" data-testid="sh-fee-input" value={fee} onChange={(e) => setFee(e.target.value)} />
          {typed !== null && <span className="mg-field-help" data-testid="sh-fee-dash">{dash(typed)}</span>}
          {duffs === null && <span className="mg-field-help">{t(`${P}.feeSheet.range`, { max: MAX_SHARED_FEE.toLocaleString(formatLocale(undefined)), maxDash: dash(MAX_SHARED_FEE) })}</span>}
        </div>
        <p className="form-problem" role="alert">
          {cause ? sharedErrorText(cause, { network: networkName, session, dash, balance }) : null}
        </p>
        <footer className="mg-sheet-footer">
          <span />
          <DashButton
            variant="filledBlue"
            size="medium"
            data-testid="sh-fee-save"
            disabled={busy || duffs === null}
            onClick={() =>
              void (async () => {
                setBusy(true);
                try {
                  setCause(null);
                  onDone((await b.mnSharedSetFee(wallet.walletId, session.id, duffs!)).session);
                } catch (e) {
                  setCause(e);
                } finally {
                  setBusy(false);
                }
              })()
            }
          >
            {t(`${P}.feeSheet.save`)}
          </DashButton>
        </footer>
      </div>
    </Sheet>
  );
}

