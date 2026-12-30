// The username registration wizard (DASHPAY F2, F4; DP1-09), on the Join page: step 1 the name
// with its live checks, step 2 the cost and Confirm & pay, then the registration's progress or
// result for its row (the design's R1–R11). The view model is dashpay/registration.ts, the flow
// dashpay/wizard.ts; the passphrase prompt is U-05's GrantSheet.

import { summaryMark } from "../../components/stepSummary";
import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from "react";
import { flushSync } from "react-dom";
import type { AppError, NameAvailability, RegistrationQuote } from "../../api/generated/types";
import { hasCode } from "../../api/backend";
import { myQr } from "../../contacts/add";
import { useMyUserLink } from "../../contacts/queries";
import { CLAIM_COPY, claimErrorText } from "../../dashpay/claim";
import { ActionBar } from "../../components/ActionBar";
import { DashButton, SlotLabel } from "../../components/basics";
import { CompactOnly, FoldOnPhone, RegularOnly, useRowFit } from "../../components/adaptive";
import { InfoTip } from "../../components/InfoTip";
import { InsetGroup } from "../../components/InsetGroup";
import { CredentialPlace, focusIsLost, Sheet, useLayeredSheet } from "../../components/sheet";
import { useBackend, usePoolBalances } from "../../api/queries";
import { creditsToDuffs, creditsToDuffsUp } from "../../api/pending";
import { useCoreGapText, useDashElsewhere } from "../../payments/coreGap";
import { SHIELDED_COPY } from "../../shielded/flow";
import { useShieldedWait } from "../../dashpay/shieldedWait";
import { PAY_WITH_COPY, payWithRows, PRIVACY_COPY, privacyHeading, privacyStep, shieldedReason, type PaySource, type PaySourceRow, type PayWithInputs, type PrivacyStep as SourceStep } from "../../dashpay/payWith";
import { FiatLine, timeText, useFiat } from "../../fiat/rates";
import { useCompact } from "../../app/layout";
import { placePageFocus } from "../../app/currentPage";
import { known } from "../../format/homeBalance";
import { useInstantChecks, useLabelQuote, useNameChecks, useNameCredits, usePlatformSource, useShieldedClosed, useShieldedRead, useUsernameCheck, useUsernameQuoteRead, useVote, useVotePrice } from "../../dashpay/queries";
import { useDisplay } from "../../format/display";
import { instantCheck, suggest } from "../../dashpay/instantName";
import { INSTANT_COPY, voteLeft } from "../../dashpay/instantOffer";
import type { NetworkInfo } from "../../api/generated/types";
import { nameAnswers, nameRefusal } from "../../dashpay/nameAnswers";
import { identityShortfall, TOPUP_COPY } from "../../dashpay/topup";
import {
  availabilityLine,
  canChoose,
  confirmModel,
  goneCode,
  MAX_LABEL,
  phoneOffer,
  type PhoneOffer,
  platformRefusalText,
  REG_COPY,
  RULE_TEXT,
  SIGNED_ACTIONS,
  startErrorText,
  voteEntry,
  voteFeeText,
  type GoneCode,
  type ScreenActionKind,
  type ScreenModel,
} from "../../dashpay/registration";
import { isWaitingForSync, READINESS_FAILED, roundedCost, shortfallOf, voteOn, type CardStep, type StatusInputs } from "../../dashpay/status";
import type { IdentitiesModel } from "../../dashpay/identities";
import type { RegistrationWizard } from "../../dashpay/wizard";
import { useModel } from "../../onboarding/model";
import { GrantSheet } from "../tools/common";
import { t, useT } from "../../i18n";
import { navigate, useUi } from "../../app/ui";
import { isExperimentalEnabled } from "../../settings/experimental";
import { transferFor } from "../../transfer/model";
import { VotingInfoSheet } from "./AboutDashPay";
import { ShareSheet } from "./ShareSheet";
import { IdentityTopUp } from "./TopUpSheet";
import { WelcomeSteps } from "./Welcome";
import { IdentityTransfer } from "./IdentityTransfer";
import { OldIdentityOffer, OldIdentitySheet } from "./OldIdentity";

export function StepHeader({ n, title, id, titleRef }: { n: 1 | 2; title: string; id: string; titleRef?: RefObject<HTMLHeadingElement | null> }) {
  useT();
  return (
    <header className="registration-header">
      <p className="registration-step" data-testid="registration-step">
        {REG_COPY.header(n)}
      </p>
      <h2 className="registration-title" id={id} ref={titleRef} tabIndex={titleRef ? -1 : undefined}>
        {title}
      </h2>
    </header>
  );
}

export function ChosenName({ label, ...mark }: { label: string } & Partial<ReturnType<typeof summaryMark>>) {
  return (
    <p className="registration-chosen verbatim" data-testid="registration-chosen" {...mark}>
      <bdi dir="ltr">@{label}</bdi>
    </p>
  );
}

export function InstantConfirmation({ label }: { label: string | null }) {
  useT();
  if (label === null) return null;
  return <p className="registration-line verbatim" data-testid="registration-confirm-instant">{INSTANT_COPY.confirm(label)}</p>;
}

/** The last call's refusal (`error`: another one); a claim's (`claim`, DP5-03 C12) in its own words, and one paid from
 * the Platform balance (`fromPlatform`: the wizard's source, or the row's) in that balance's. */
export function ErrorLine({ wiz, inputs, error = wiz.error, claim = false, fromPlatform = wiz.fromPlatform }: { wiz: RegistrationWizard; inputs: StatusInputs; error?: unknown; claim?: boolean; fromPlatform?: boolean }) {
  useT();
  if (error === null) return null;
  return (
    <p className="registration-error" role="alert" data-testid="registration-error">
      {claim || wiz.mode.kind === "invitation" ? claimErrorText(error, inputs.amount) : startErrorText(error, inputs.amount, inputs.discreet, fromPlatform, wiz.identityOnly)}
    </p>
  );
}

/** The instant username's offer (D4 reversed; iOS `CreateInstantUsernameSheet`), over step 1 once
 * a contested name is chosen: Create instant username is the default, focused, so Enter takes it. */
export function InstantOfferSheet({ wiz, voteFor, returnFocus }: { wiz: RegistrationWizard; voteFor: string | null; returnFocus?: () => HTMLElement | null }) {
  useT();
  const create = () => wiz.createInstant(suggest(wiz.label));
  return (
    <Sheet title={INSTANT_COPY.title} width="small" testId="instant-offer" returnFocus={returnFocus} onClose={() => wiz.dismissOffer()}>
      <form
        className="form-stack"
        onSubmit={(e) => {
          e.preventDefault();
          create();
        }}
      >
        {INSTANT_COPY.offer(wiz.label, voteFor).map((text) => (
          <p key={text} className="sheet-text">
            {text}
          </p>
        ))}
        <div className="sheet-actions">
          <DashButton variant="tintedGray" size="large" data-testid="instant-offer-decline" onClick={() => wiz.declineInstant()}>
            {INSTANT_COPY.decline}
          </DashButton>
          <DashButton variant="filledBlue" size="large" type="submit" data-autofocus data-testid="instant-offer-create">
            {INSTANT_COPY.create}
          </DashButton>
        </div>
      </form>
    </Sheet>
  );
}

function useNameField() {
  const field = useRef<HTMLInputElement>(null);
  const placed = useRef(false);
  useLayoutEffect(() => {
    if (!placed.current) placePageFocus(field.current);
    placed.current = true;
  }, []);
  return field;
}

/** The instant username's form (D4 reversed): iOS's explainer, the suggestion, and one line for
 * the checks in iOS's order (`instantCheck`). */
function InstantStep({ wiz, walletId, network }: { wiz: RegistrationWizard; walletId: string; network: NetworkInfo }) {
  useT();
  // Confirm and Back have the answer about the requested name from it.
  useVote(walletId, wiz.label, network);
  const id = useId();
  const field = useNameField();
  const candidate = (wiz.temporaryLabel ?? "").trim();
  const { check, availability, pending } = useInstantChecks(walletId, wiz.label, candidate);
  const c = instantCheck(wiz.label, candidate, check, availability, pending);
  return (
    <section className="registration card-l1" data-testid="registration-instant" aria-labelledby={`${id}-title`}>
      <StepHeader n={1} title={REG_COPY.name.instantTitle} id={`${id}-title`} />
      <p className="registration-line verbatim" data-testid="registration-instant-explainer">
        {INSTANT_COPY.explainer(wiz.label)}
      </p>
      <form
        className="registration-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (c.ok) wiz.confirmInstant();
        }}
      >
        <label className="form-field">
          {REG_COPY.name.field}
          <input
            className="verbatim"
            data-testid="registration-instant-field"
            value={wiz.temporaryLabel ?? ""}
            maxLength={MAX_LABEL}
            ref={field}
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
            aria-invalid={c.line?.tone === "problem"}
            aria-describedby={`${id}-check`}
            onChange={(e) => wiz.setTemporaryLabel(e.target.value)}
          />
        </label>
        <p className="registration-availability" id={`${id}-check`} role="status" data-testid="registration-instant-check" data-kind={c.kind} data-tone={c.line?.tone}>
          {c.line?.text}
        </p>
        <ActionBar className="registration-actions">
          <DashButton variant="tintedGray" data-testid="registration-back" onClick={() => wiz.back()}>
            {REG_COPY.confirm.back}
          </DashButton>
          <DashButton variant="filledBlue" type="submit" data-testid="registration-next" disabled={!c.ok}>
            {REG_COPY.name.next}
          </DashButton>
        </ActionBar>
      </form>
    </section>
  );
}

/** "Try again", under the line that says the vote could not be read. It keeps its place and the focus while the name is
 * read again; as it goes, a focus it had goes to `field`. */
function Recheck({ busy, field, onPress }: { busy: boolean; field: RefObject<HTMLInputElement | null>; onPress: () => void }) {
  useT();
  const button = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    const [own, name] = [button.current, field.current];
    return () => {
      if (own === document.activeElement) placePageFocus(name);
    };
  }, [field]);
  return (
    <DashButton ref={button} variant="tintedBlue" size="small" className="registration-recheck asks-network" data-testid="registration-recheck" busy={busy} onClick={onPress}>
      <span>{INSTANT_COPY.retry}</span>
    </DashButton>
  );
}

/** Figures as wide as a voted name's fee, in duffs: they hold its room on the name step, never shown. */
const FEE_ROOM = { platform: 22_481_500, credits: 22_000_000, other: 25_000_000 };

/** Step 1 (IOS-066, F4): the checklist as the user types, then the network's answer. */
function NameStep({ wiz, walletId, inputs, network }: { wiz: RegistrationWizard; walletId: string; inputs: StatusInputs; network: NetworkInfo }) {
  useT();
  const id = useId();
  const field = useNameField();
  const focusedOnEntry = useRef(false);
  const layered = useLayeredSheet();
  useEffect(() => {
    if (layered || focusedOnEntry.current) return;
    focusedOnEntry.current = true;
    if (focusIsLost(field.current)) placePageFocus(field.current);
  }, [layered]);
  const [votingInfo, setVotingInfo] = useState(false);
  const waitingForSync = isWaitingForSync(inputs.status);
  // The engine checks the label as given; the host trims it.
  const label = wiz.label.trim();
  const ownIdentity = wiz.mode.kind === "credits" ? wiz.mode.identity : undefined;
  const { check, availability, pending, ask } = useNameChecks(walletId, label, network);
  // An instant username (DP1-10 D13) is never one the network votes on, nor is a name an
  // invitation cannot pay a vote for (DP5-03 D15).
  const instant = wiz.mode.kind === "credits" && wiz.mode.instant === true;
  const extra = wiz.mode.kind === "credits" && wiz.mode.extra === true;
  const returnTo = wiz.mode.kind === "credits" ? wiz.mode.returnTo : undefined;
  const limited = wiz.mode.kind === "invitation" && !wiz.mode.contestedAllowed;
  const refused = (instant || limited) && check?.contested === true;
  const ownVote = inputs.status?.kind === "contestPending" && inputs.status.identity === ownIdentity ? (voteOn(inputs.status, label)?.label ?? null) : null;
  /** Whether `answer` lets this name go on: never into the vote the identity is in already. */
  const goesOn = (answer: NameAvailability | undefined, unread: boolean) => canChoose(check, answer, unread) && !refused && !(answer?.kind === "contestOpen" && ownVote !== null);
  const ok = canChoose(check, availability, pending) && !refused;
  const mayGo = goesOn(availability, pending);
  const voted = ok && check?.contested === true;
  const unchecked = !pending && !refused && check?.valid === true && voteEntry(availability, check.contested) === "unchecked";
  const voteFor = voteLeft(network.kind, availability);
  const price = useVotePrice(wiz, label, voted && ownVote === null);
  // The button that asks about the name once more now, "Try again" or Continue; typing forgets it.
  const [asking, setAsking] = useState<"retry" | "next" | null>(null);
  const turn = useRef(0);
  useEffect(() => () => void turn.current++, []);
  const askAgain = async (from: "retry" | "next") => {
    if (asking !== null) return;
    const mine = ++turn.current;
    setAsking(from);
    const answer = await ask();
    if (mine !== turn.current) return;
    setAsking(null);
    if (from === "next" && goesOn(answer, false)) wiz.next(true);
  };
  // Continue no longer waits then: the instant username's offer would open over this sheet.
  const openVotingInfo = () => {
    turn.current++;
    setAsking(null);
    setVotingInfo(true);
  };
  const next = useRef<HTMLButtonElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  useLayoutEffect(() => {
    if (next.current?.disabled && next.current === document.activeElement) placePageFocus(field.current);
  });
  const voteClosed = check?.contested === true && goneCode(availability) !== null;
  useEffect(() => {
    if (wiz.offer && voteClosed) wiz.dismissOffer();
  }, [wiz, wiz.offer, voteClosed]);
  // The line under it says why this name can't be chosen here at all.
  const line = refused && voteEntry(availability, true) !== "open" && !pending ? null : availabilityLine(check, availability, pending, ownIdentity, voted ? { duration: voteFor, fee: price == null ? null : inputs.amount(price) } : null, ownVote);
  const passed = (rule: keyof typeof RULE_TEXT) => check?.rules.find((r) => r.rule === rule)?.passed;
  const stepTitle = instant ? REG_COPY.name.instantTitle : extra ? REG_COPY.name.addTitle : REG_COPY.name.title;
  const cancel = () => {
    wiz.close();
    if (returnTo === "profile") navigate("profile");
    else if (returnTo === "settings") navigate("settings", { settingsTab: "advanced" });
  };
  return (
    <section className="registration card-l1" data-testid="registration-name" aria-labelledby={`${id}-title`}>
      <StepHeader n={1} title={stepTitle} id={`${id}-title`} titleRef={title} />
      <form
        className="registration-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (!mayGo || waitingForSync) return;
          // Whether a vote still takes anyone new is asked once more. Another name is not asked about, here or by the start.
          if (check?.contested) void askAgain("next");
          else wiz.next();
        }}
      >
        <label className="form-field">
          {REG_COPY.name.field}
          <input
            ref={field}
            className="verbatim"
            data-testid="registration-name-field"
            value={wiz.label}
            maxLength={MAX_LABEL}
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
            aria-invalid={label !== "" && (check?.valid === false || refused || (line?.tone === "problem" && !unchecked))}
            aria-describedby={`${id}-rules ${id}-line${refused ? ` ${id}-refused` : ""}`}
            onChange={(e) => {
              turn.current++;
              setAsking(null);
              wiz.setLabel(e.target.value);
            }}
          />
        </label>
        {/* One line, always there so nothing below moves: the first rule the typed name breaks. */}
        <ul className="registration-rules" id={`${id}-rules`} data-testid="registration-rules">
          {label !== "" &&
            (Object.keys(RULE_TEXT) as (keyof typeof RULE_TEXT)[])
              .filter((rule) => passed(rule) === false)
              .slice(0, 1)
              .map((rule) => (
                <li key={rule} data-passed="false">
                  {RULE_TEXT[rule]}
                </li>
              ))}
        </ul>
        <div className="registration-status" data-testid={voted ? "registration-contested" : undefined}>
          <p className="registration-availability" id={`${id}-line`} role="status" data-testid="registration-availability" data-tone={line?.tone} data-fee-room={voted && ownVote === null && price === undefined ? ` ${voteFeeText(inputs.amount(FEE_ROOM[wiz.fromPlatform ? "platform" : wiz.mode.kind === "credits" ? "credits" : "other"]))}` : undefined}>
            {line?.text}
          </p>
          {voted && (
            <button type="button" className="info-sheet-tip" data-testid="registration-voting-info" aria-label={REG_COPY.name.votingLink} aria-haspopup="dialog" onClick={openVotingInfo}>
              <svg viewBox="0 0 20 20" width="20" height="20" aria-hidden="true">
                <circle cx="10" cy="10" r="7.5" />
                <path d="M10 9v5M10 6.5v.5" />
              </svg>
            </button>
          )}
          {unchecked && <Recheck busy={asking === "retry"} field={field} onPress={() => void askAgain("retry")} />}
        </div>
        <span className="sr-only" role="status" data-testid="registration-asking">
          {asking !== null && t("dashpay.registration.availability.checking")}
        </span>
        {refused && (
          <p className="registration-line registration-problem" id={`${id}-refused`} role="alert" data-testid="registration-instant-only">
            {limited ? CLAIM_COPY.name.contestedRefused : REG_COPY.name.instantOnly}
          </p>
        )}
        {waitingForSync && (
          <p className="registration-line registration-sync-wait" id={`${id}-sync-wait`} role="note" data-testid="registration-sync-wait">
            {REG_COPY.name.syncWait}
          </p>
        )}
        <ActionBar className="registration-actions">
          {wiz.picked && !autoPicked.has(wiz.mode) ? (
            <DashButton variant="tintedGray" data-testid="registration-back" onClick={() => wiz.back()}>
              {REG_COPY.confirm.back}
            </DashButton>
          ) : (
            <DashButton variant="tintedGray" data-testid="registration-cancel" onClick={cancel}>
              {REG_COPY.name.cancel}
            </DashButton>
          )}
          <DashButton
            ref={next}
            variant="filledBlue"
            type="submit"
            className="asks-network"
            data-testid="registration-next"
            aria-describedby={waitingForSync ? `${id}-sync-wait` : undefined}
            disabled={!mayGo || waitingForSync}
            busy={asking === "next"}
          >
            <span>{REG_COPY.name.next}</span>
          </DashButton>
        </ActionBar>
      </form>
      {votingInfo && <VotingInfoSheet onClose={() => setVotingInfo(false)} />}
      {wiz.offer && !waitingForSync && <InstantOfferSheet wiz={wiz} voteFor={voteFor} returnFocus={() => (next.current?.disabled ? title.current : null)} />}
    </section>
  );
}

/** While the wizard runs a call its button is disabled, and once the row shows its progress the
 * button is gone, so focus falls to <body>; a passphrase sheet closing onto a disabled button
 * cannot give it back either. A frame after a render (after the sheet gave focus back itself if it
 * could), focus lost goes to `target` if it was lost on mount, when a call or a passphrase sheet
 * ended, while a call runs, or because this screen's control that had it went away or was
 * disabled. When the passphrase was cancelled meanwhile and nothing runs, focus parked there goes
 * back to that control if it is enabled again. A sheet over it does not count; focus the user moved
 * elsewhere, a click on text included, stays. */
export function useFocusFallback(wiz: RegistrationWizard, target: () => HTMLElement | null | undefined, off = false) {
  useModel(wiz);
  const { pending } = useModel(wiz.grants);
  const busy = wiz.running !== null;
  // This screen's control that had focus last, while it may still lose it to the screen.
  const last = useRef<HTMLButtonElement | null>(null);
  // Not parked, or the control focus was lost from and the grants' cancel count then.
  const parked = useRef<{ from: HTMLButtonElement | null; epoch: number } | undefined>(undefined);
  const seen = useRef<{ busy: boolean; pending: unknown } | null>(null);
  const due = useRef(false);
  useEffect(() => {
    const foreign = (at: HTMLElement, t: HTMLElement | null | undefined) => {
      const sheet = at.closest('[role="dialog"]');
      return sheet !== null && !sheet.contains(t ?? null);
    };
    const into = (e: FocusEvent) => {
      const at = e.target;
      const t = target();
      if (!(at instanceof HTMLElement) || at === t || foreign(at, t)) return;
      parked.current = undefined;
      const scope = t?.closest('[role="dialog"]') ?? t?.closest("section");
      last.current = at instanceof HTMLButtonElement && scope?.contains(at) ? at : null;
    };
    // Judged after the event: Chromium blurs a control as it is removed, before it leaves the page.
    const away = (e: FocusEvent) => {
      const at = last.current;
      if (at === null || e.target !== at) return;
      queueMicrotask(() => {
        if (last.current === at && at.isConnected && !at.matches(":disabled")) last.current = null;
      });
    };
    document.addEventListener("focusin", into);
    document.addEventListener("focusout", away);
    return () => {
      document.removeEventListener("focusin", into);
      document.removeEventListener("focusout", away);
    };
  }, []);
  useEffect(() => {
    if (seen.current === null || seen.current.busy !== busy || seen.current.pending !== pending) due.current = true;
    seen.current = { busy, pending };
    if (off || pending) return;
    const frame = requestAnimationFrame(() => {
      const edge = due.current;
      due.current = false;
      const t = target();
      const p = parked.current;
      const from = p?.from;
      if (!busy && p && p.epoch !== wiz.grants.epoch && from?.isConnected && !from.matches(":disabled") && document.activeElement === t) return from.focus();
      const held = document.activeElement?.matches(":disabled") === true;
      if (!focusIsLost(t) && !held) return;
      const dropped = last.current !== null && (!last.current.isConnected || last.current.matches(":disabled"));
      if (!(edge || busy || held || dropped)) return;
      parked.current = p ?? { from: last.current, epoch: wiz.grants.epoch };
      last.current = null;
      t?.focus();
    });
    return () => cancelAnimationFrame(frame);
  });
}

/** The wedge (m4 §2.2, DEC-197): a start refused behind a registration whose funding is unknown.
 * A refusal of the start past it shows here, over the step. */
function WedgeSheet({ wiz, quote, inputs }: { wiz: RegistrationWizard; quote: RegistrationQuote; inputs: StatusInputs }) {
  const t = useT();
  const text = useRef<HTMLParagraphElement>(null);
  useFocusFallback(wiz, () => text.current?.closest<HTMLElement>('[role="dialog"]'));
  return (
    <Sheet title={REG_COPY.wedge.title} width="small" testId="registration-wedge" grants={wiz.grants} onClose={() => wiz.dismissWedge()}>
      <p className="sheet-text" ref={text} {...summaryMark(t("components.pinStep.startRegistration"))}>{REG_COPY.wedge.text}</p>
      <ErrorLine wiz={wiz} inputs={inputs} />
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-testid="registration-wedge-cancel" onClick={() => wiz.dismissWedge()}>
          {REG_COPY.wedge.cancel}
        </DashButton>
        <DashButton
          variant="filledBlue"
          size="large"
          data-testid="registration-wedge-ok" arm
          disabled={wiz.running !== null}
          onClick={() => void wiz.confirmWedge(quote)}
        >
          {REG_COPY.wedge.confirm}
        </DashButton>
      </div>
    </Sheet>
  );
}

/** Why a Shielded quote cannot be paid now (C-funding F16), its first failing check; `null` for
 * another source's quote or one that can. */
function useShieldedBlock(wiz: RegistrationWizard, walletId: string, quote: RegistrationQuote | undefined, inputs: StatusInputs): string | null {
  const b = useBackend();
  const wait = useShieldedWait(walletId, wiz.identityOnly);
  if (!wiz.fromShielded || !quote) return null;
  return shieldedReason(quote.readiness, inputs.amount, (secs) => timeText(secs, b.locale), wait.hold, wait.balance, wait.arriving, false, wait.toFinish);
}

/** Step 2's cost: the quote in Dash (D2) from the Dash wallet or the Platform balance (C-funding
 * F9), or what the identity's credits may pay (D6). */
function CostLines({
  wiz,
  walletId,
  identity,
  contested,
  voteFor,
  inputs,
}: {
  wiz: RegistrationWizard;
  walletId: string;
  identity: string | null;
  contested: boolean;
  /** How long the network votes on a contested name (`voteLeft`). */
  voteFor: string | null;
  inputs: StatusInputs;
}) {
  useT();
  const pair = identity !== null && wiz.temporaryLabel !== null;
  const quote = useLabelQuote(wiz);
  const credits = useNameCredits(walletId, pair ? null : identity, wiz.label);
  const pools = usePoolBalances(walletId);
  const block = useShieldedBlock(wiz, walletId, quote.data, inputs);
  // Either read failing says so (review r2 L1); a balance quote's refusal says why.
  const failed = identity !== null && !pair ? credits : quote;
  if (failed.isError) {
    const why = pair && hasCode(failed.error, "platform.insufficient_credits")
      ? startErrorText(failed.error, inputs.amount)
      : ((wiz.fromPlatform || wiz.fromShielded) && platformRefusalText(failed.error, inputs.amount, wiz.identityOnly)) || REG_COPY.confirm.quoteFailed;
    return (
      <p className="registration-line registration-problem" data-testid="registration-quote-failed">
        {why}
      </p>
    );
  }
  const read = quote.data && wiz.quoteStands(quote.dataUpdatedAt) ? quote.data : null;
  if (identity !== null) {
    const grant = pair ? read?.grant : credits.data;
    return (
      <CostSummary
        label={t("transfer.review.rows.totalAtMost")}
        duffs={grant ? creditsToDuffsUp(grant.maxCredits) : null}
        from={t("dashpay.credits.title")}
        vote={contested ? REG_COPY.confirm.voteFee(voteFor) : null}
        details={<p className="registration-line">{REG_COPY.confirm.message}</p>}
        inputs={inputs}
      />
    );
  }
  const model = read && confirmModel(read, inputs.amount, wiz.fromShielded && known(pools.shielded) ? pools.shielded : null, inputs.discreet);
  const parts = read && !wiz.identityOnly ? phoneOffer(read, undefined) : null;
  const denomination = read?.readiness?.denomination ?? null;
  const duffs = read && (denomination !== null ? creditsToDuffs(denomination) : read.platform ? creditsToDuffsUp(read.platform.debitCredits) : read.totalDuffs);
  const label = wiz.fromPlatform ? t("transfer.review.rows.totalAtMost") : wiz.identityOnly ? t("dashpay.identityOnly.cost") : REG_COPY.confirm.offer.total;
  return (
    <>
      {/* What a PIN step for this registration approves: its cost and the name. */}
      {model && model.cost !== null && <span hidden {...summaryMark(t("components.pinStep.register", { amount: model.cost }), wiz.identityOnly ? "" : wiz.label, model.cap)} />}
      <CostSummary
        label={label}
        unpriced={model?.cost === null}
        duffs={duffs}
        from={PAY_WITH_COPY[wiz.source ?? "core"]}
        vote={contested ? REG_COPY.confirm.vote(voteFor) : null}
        details={
          wiz.identityOnly && (model ? model.lines.length === 0 : !wiz.fromShielded && !wiz.fromPlatform) ? null : (
            <>
              {wiz.identityOnly && !model && <p className="registration-line">{REG_COPY.confirm.quoting}</p>}
              {parts && <CostParts parts={parts} inputs={inputs} />}
              {model?.lines.map((line) => (
                <p key={line} className="registration-line">
                  {line}
                </p>
              ))}
              {!wiz.identityOnly && <p className="registration-line">{REG_COPY.confirm.message}</p>}
            </>
          )
        }
        inputs={inputs}
      />
      {model?.shortfall && (
        <p className="registration-line registration-problem" data-testid="registration-shortfall">
          {wiz.identityOnly && model.cost !== null ? t("dashpay.identityOnly.short", { amount: model.cost }) : model.shortfall}
        </p>
      )}
      {block !== null && (
        <p className="registration-line registration-problem" data-testid="registration-shielded-block">
          {block}
        </p>
      )}
    </>
  );
}

/** Confirm's cost, one shape for every way of paying, kept while the figure is read (`duffs` is
 * `null`): the total, what pays in a window (a phone's From row says it), a voted name's one line
 * (first on a phone, where the actions could cover it), and the rest behind Details. `unpriced`: nothing can
 * pay it, so there is no total and nothing to detail. */
function CostSummary({ label, unpriced = false, duffs, from, vote, details, inputs }: { label: string; unpriced?: boolean; duffs: number | null; from: string; vote: string | null; details: ReactNode; inputs: StatusInputs }) {
  useT();
  const compact = useCompact();
  const amount = duffs === null ? REG_COPY.confirm.quoting : inputs.amount(duffs);
  const testId = duffs === null ? undefined : "registration-fee";
  const body = details && <div className="registration-cost-details">{details}</div>;
  const voteLine = vote && <VoteLine text={vote} />;
  if (compact && unpriced) return voteLine && <div className="registration-offer">{voteLine}</div>;
  if (compact)
    return (
      <div className="registration-offer" data-testid="registration-offer">
        {voteLine}
        <dl className="registration-offer-price">
          <div className="registration-offer-line">
            <dt className="registration-offer-label detail-label">{label}</dt>
            <dd className="registration-fee-amount detail-value" data-testid={testId} style={{ "--amount-chars": amount.length } as CSSProperties}>
              {amount}
            </dd>
            <dd className="registration-offer-fiat-slot">
              {duffs !== null && <CostFiat duffs={duffs} hidden={inputs.discreet} testId="registration-fee-fiat" />}
            </dd>
          </div>
        </dl>
        {body && (
          <FoldOnPhone title={t("common.details")} testId="registration-cost-details">
            {body}
          </FoldOnPhone>
        )}
      </div>
    );
  return (
    <>
      {!unpriced && <p className="registration-fee">
        <span>
          {label}
          {body && (
            <InfoTip label={t("common.details")} title={t("common.details")} testId="registration-cost-details">
              {body}
            </InfoTip>
          )}
        </span>
        <span className="registration-fee-amount" data-testid={testId}>
          {amount}
        </span>
      </p>}
      <p className="registration-fee">
        <span>{PAY_WITH_COPY.title}</span>
        <span data-testid="registration-from">{from}</span>
      </p>
      {voteLine}
    </>
  );
}

function CostFiat(line: { duffs: number; hidden: boolean; testId: string }) {
  return <FiatLine fiat={useFiat()} className="registration-offer-fiat" {...line} />;
}

/** The one line a voted name's Confirm always shows: the vote, and the money a lost one costs. */
export function VoteLine({ text }: { text: string }) {
  return (
    <p className="registration-vote" data-testid="registration-confirm-contested">
      {text}
    </p>
  );
}

/** The parts of a username paid from the Dash wallet: its price and the network fee, each with its
 * value. */
function CostParts({ parts, inputs }: { parts: PhoneOffer; inputs: StatusInputs }) {
  useT();
  const row = (label: string, duffs: number, testId: string) => (
    <div className="registration-offer-row">
      <dt>{label}</dt>
      <dd data-testid={testId}>{inputs.amount(duffs)}</dd>
      <dd className="registration-offer-row-fiat">
        <CostFiat duffs={duffs} hidden={inputs.discreet} testId={`${testId}-fiat`} />
      </dd>
    </div>
  );
  return (
    <dl className="registration-offer-rows">
      {row(REG_COPY.confirm.fee, parts.priceDuffs, "registration-name-fee")}
      {row(REG_COPY.confirm.offer.networkFee, parts.feeDuffs, "registration-network-fee")}
    </dl>
  );
}

/** The vote on the wizard's name for a step after the name's: how long it runs, and why nobody new gets the name any more,
 * as the network says or a refused start did. A start under way decides itself. */
export function useStepVote(wiz: RegistrationWizard, walletId: string, network: NetworkInfo, label = wiz.label): { voteFor: string | null; closed: GoneCode | null } {
  const refusal = nameRefusal(wiz.error);
  const vote = useVote(walletId, label, network, wiz.mode.kind === "credits" ? wiz.mode.identity : null, refusal);
  const closed = refusal !== null && !nameAnswers.counted(refusal) ? refusal.code : wiz.running === null ? vote.closed : null;
  // The network has said since that the name can be had: the refusal is over, before it is drawn beside the cost.
  const over = refusal !== null && closed === null;
  useLayoutEffect(() => {
    if (over) wiz.clearError();
  }, [wiz, over]);
  return { voteFor: vote.left, closed };
}

/** Why nobody pays for this name any more, with no word of money. An error that may mean a payment stays the one alert
 * beside it. */
export function VoteClosedLine({ wiz, inputs, closed }: { wiz: RegistrationWizard; inputs: StatusInputs; closed: GoneCode }) {
  const refusal = { code: closed, message: "", data: null } satisfies AppError;
  if (wiz.sent === null) return <ErrorLine wiz={wiz} inputs={inputs} error={refusal} />;
  return (
    <p className="registration-error" role="status" data-testid="registration-vote-closed">
      {startErrorText(refusal, inputs.amount)}
    </p>
  );
}

/** The actions then, in place of paying: both lead to the name, never to the instant username beside it, whose Continue
 * would offer the closed one again. A phone shows the one. */
export function VoteClosedActions({ wiz }: { wiz: RegistrationWizard }) {
  useT();
  return (
    <ActionBar className="registration-actions">
      <RegularOnly>
        <DashButton variant="tintedGray" data-testid="registration-back" onClick={() => wiz.chooseAnother()}>
          {REG_COPY.confirm.back}
        </DashButton>
      </RegularOnly>
      <DashButton variant="filledBlue" data-testid="registration-choose-another" onClick={() => wiz.chooseAnother()}>
        {REG_COPY.failed.another}
      </DashButton>
    </ActionBar>
  );
}

/** Step 2 (IOS-067): the cost in Dash (D2) from the wallet's coins, or the identity's credits (D6). */
function ConfirmStep({ wiz, walletId, inputs, network }: { wiz: RegistrationWizard; walletId: string; inputs: StatusInputs; network: NetworkInfo }) {
  useT();
  const id = useId();
  const title = useRef<HTMLHeadingElement>(null);
  const [requestedTopUp, setRequestedTopUp] = useState<bigint | null>(null);
  const compact = useCompact();
  const identity = wiz.mode.kind === "credits" ? wiz.mode.identity : null;
  const extra = wiz.mode.kind === "credits" && wiz.mode.extra === true;
  const pair = identity !== null && wiz.temporaryLabel !== null;
  // The same reads as CostLines (shared through the query cache).
  const quote = useLabelQuote(wiz);
  // F4: a start refused for a changed cost shows the new one; F22: so does a run's.
  const stands = wiz.quoteStands(quote.dataUpdatedAt);
  const { refetch } = quote;
  useEffect(() => {
    if (!stands) void refetch();
  }, [stands, refetch]);
  const credits = useNameCredits(walletId, pair ? null : identity, wiz.label);
  const quoteShortfall = pair && quote.isError ? identityShortfall(quote.error) : null;
  const shortfall = identity === null ? null : requestedTopUp ?? identityShortfall(wiz.error);
  const check = useUsernameCheck(wiz.label);
  const contested = !wiz.identityOnly && ((identity === null ? quote.data?.contested : undefined) ?? check.data?.contested ?? false);
  const { voteFor, closed } = useStepVote(wiz, walletId, network);
  const block = useShieldedBlock(wiz, walletId, quote.data, inputs);
  const waitingForSync = isWaitingForSync(inputs.status);
  // A refetch that fails keeps the last quote: Pay waits for one that stands, and a Shielded one
  // for every readiness check.
  const ready =
    identity !== null && !pair
      ? credits.isSuccess && !credits.isFetching && check.data?.valid === true
      : quote.data !== undefined && !quote.isError && stands && (pair ? !quote.isFetching : confirmModel(quote.data, inputs.amount).shortfall === null && block === null);
  const disabled = waitingForSync || !ready || wiz.running !== null || shortfall !== null;
  // Nor is there anything left to start past.
  useEffect(() => {
    if (closed && wiz.wedge !== null) wiz.dismissWedge();
  }, [wiz, wiz.wedge, closed]);
  // A top-up the user is in stays; one for a closed vote is not opened.
  const toppingUp = useRef(false);
  const topsUp = identity !== null && shortfall !== null && (!closed || toppingUp.current);
  useEffect(() => void (toppingUp.current = topsUp), [topsUp]);
  useFocusFallback(wiz, () => title.current, wiz.wedge !== null || topsUp);
  const pay = async () => {
    if (disabled) return;
    if (identity !== null && !pair && credits.data) {
      await wiz.registerName(identity, credits.data);
    } else if (quote.data) {
      await wiz.confirm(quote.data);
    }
    if (identity !== null && hasCode(wiz.error, "platform.grant_exceeded")) void (pair ? quote.refetch() : credits.refetch());
  };
  return (
    <section className="registration card-l1" data-testid="registration-confirm" aria-labelledby={`${id}-title`}>
      {wiz.identityOnly ? <h2 className="registration-title" id={`${id}-title`} ref={title} tabIndex={-1}>{t("dashpay.identityOnly.confirm")}</h2> : (
        <StepHeader n={2} title={extra ? REG_COPY.confirm.addTitle : REG_COPY.confirm.title} id={`${id}-title`} titleRef={title} />
      )}
      {wiz.identityOnly ? <p className="registration-line verbatim">{t("dashpay.identityOnly.message")}</p> : <ChosenName label={wiz.label} />}
      {!closed && <InstantConfirmation label={wiz.temporaryLabel} />}
      {/* In place of the cost, of what pays and of anything short: nobody pays for this name any more. */}
      {closed ? (
        <VoteClosedLine wiz={wiz} inputs={inputs} closed={closed} />
      ) : (
        <div className="registration-cost" data-testid="registration-cost">
          <CostLines wiz={wiz} walletId={walletId} identity={identity} contested={contested} voteFor={voteFor} inputs={inputs} />
        </div>
      )}
      {compact && !closed && (wiz.mode.kind === "core" ? <PayWithRow wiz={wiz} walletId={walletId} inputs={inputs} network={network} title={title} /> : <FromRow value={t("dashpay.credits.title")} />)}
      {waitingForSync && !closed && (
        <p className="registration-line registration-sync-wait" id={`${id}-sync-wait`} role="note" data-testid="registration-sync-wait">
          {wiz.identityOnly ? t("dashpay.identityOnly.sync") : REG_COPY.confirm.syncWait}
        </p>
      )}
      {(closed || shortfall === null) && <ErrorLine wiz={wiz} inputs={inputs} error={closed ? wiz.sent : wiz.error} />}
      {closed ? (
        <VoteClosedActions wiz={wiz} />
      ) : (
        <ActionBar className="registration-actions" data-gives-way>
          <DashButton variant="tintedGray" data-testid="registration-back" disabled={wiz.running !== null} onClick={() => wiz.back()}>
            {REG_COPY.confirm.back}
          </DashButton>
          {quoteShortfall !== null && (
            <DashButton variant="tintedBlue" data-testid="registration-top-up" disabled={waitingForSync || wiz.running !== null} onClick={() => setRequestedTopUp(quoteShortfall)}>
              {TOPUP_COPY.title}
            </DashButton>
          )}
          <DashButton
            variant="filledBlue"
            data-testid="registration-pay" arm
            aria-describedby={waitingForSync ? `${id}-sync-wait` : undefined}
            disabled={disabled}
            onClick={pay}
          >
            {wiz.running !== null && <span className="spinner" aria-hidden="true" />}
            {identity !== null ? REG_COPY.confirm.register : REG_COPY.confirm.pay}
          </DashButton>
        </ActionBar>
      )}
      {/* Pay's credential step shows here, in place of the actions (tools `GrantSheet`). */}
      <CredentialPlace grants={wiz.grants} />
      {wiz.wedge !== null && !closed && quote.data && <WedgeSheet wiz={wiz} quote={quote.data} inputs={inputs} />}
      {topsUp && (
        <IdentityTopUp
          walletId={walletId}
          identity={identity}
          network={network}
          shortfall={shortfall}
          onClose={(applied) => {
            setRequestedTopUp(null);
            wiz.clearError();
            if (applied) void (pair ? quote.refetch() : credits.refetch());
          }}
        />
      )}
    </section>
  );
}

/** One source to pick: its label, its note or balance, and why it cannot pay. `onPick` follows a pick. */
function SourceChoice({ id, row, note, selected, wiz, onPick, regular = false }: { id: string; row: PaySourceRow; note: string | null; selected: boolean; wiz: RegistrationWizard; onPick?: () => void; regular?: boolean }) {
  return (
    <label className={`${regular ? "pay-from-row" : "topup-choice"} pay-with-source`} data-testid={`pay-with-${row.source}`} data-disabled={row.reason !== null || undefined}>
      <input
        type="radio"
        name={`${id}-source`}
        checked={selected}
        disabled={row.reason !== null}
        aria-describedby={`${id}-${row.source}-note`}
        onChange={() => {
          wiz.setSource(row.source);
          onPick?.();
        }}
      />
      <span className={regular ? "pay-from-name" : "topup-choice-amount"}>{row.label}</span>
      <span className={regular ? "pay-from-source-details" : "topup-choice-buys"} id={`${id}-${row.source}-note`}>
        {note !== null && <span data-testid={`pay-with-${row.source}-note`}>{note}</span>}
        {row.balance !== null && (
          <span className={regular ? "pay-from-balance" : "pay-with-balance"} data-testid={`pay-with-${row.source}-balance`}>
            <bdi dir="ltr">{row.balance}</bdi>
          </span>
        )}
        {row.reason !== null && (
          <span className="pay-with-reason" data-testid={`pay-with-${row.source}-reason`}>
            {row.reason}
          </span>
        )}
        {row.detail && (
          <span className="pay-with-detail" data-testid={`pay-with-${row.source}-detail`}>
            {row.detail}
          </span>
        )}
      </span>
    </label>
  );
}

const SOURCE_NOTE: Partial<Record<PaySource, () => string>> = { shielded: () => PRIVACY_COPY.shieldedNote, core: () => PRIVACY_COPY.coreNote, platform: () => PRIVACY_COPY.platformNote };

type ReadState = "reading" | "read" | "failed";

/** What the source step reads: the step itself, one row per source (balances as a list shows
 * them), and whether the Dash wallet's quote is read yet. `slow`: a read of the Shielded balance that
 * still runs counts as one that failed, until it answers. */
function usePaySources(walletId: string, inputs: StatusInputs, network: NetworkInfo, identityOnly = false, slow = false) {
  const b = useBackend();
  const shown = useDisplay(network);
  const prefs = useUi((s) => s.prefs);
  const platformOn = isExperimentalEnabled(prefs, network, "platformRegistration");
  const shieldedOn = isExperimentalEnabled(prefs, network, "shieldedRegistration");
  const coreRead = useUsernameQuoteRead(walletId, true, identityOnly);
  const core = coreRead.data ?? null;
  const coreState: ReadState = core !== null ? "read" : coreRead.isError ? "failed" : "reading";
  const pools = usePoolBalances(walletId);
  const read = useShieldedRead(walletId, shieldedOn, identityOnly);
  const hangs = slow && read.latest === "reading";
  const shieldedState = hangs ? "failed" : read.latest;
  const readiness = hangs ? read.readiness ?? READINESS_FAILED : read.readiness;
  const shieldedClosed = useShieldedClosed(walletId, shieldedOn);
  const platform = usePlatformSource(walletId, platformOn, identityOnly);
  const platformDuffs = known(pools.platform) ? pools.platform : null;
  const live =
    platformOn && shieldedOn
      ? undefined
      : new Set<PaySource>(["core", ...(platformOn ? ["platform" as const] : []), ...(shieldedOn ? ["shielded" as const] : [])]);
  const wait = useShieldedWait(walletId, identityOnly);
  const elsewhere = useDashElsewhere(walletId, network, core && core.availableDuffs < core.totalDuffs ? core.availableDuffs : null);
  const pay: PayWithInputs = {
    mixed: elsewhere?.mixed,
    identityOnly,
    core,
    platformDuffs,
    platform,
    shieldedDuffs: wait.balance,
    readiness,
    shieldedClosed,
    shieldedHold: wait.hold,
    shieldedArriving: wait.arriving,
    shieldedToFinish: wait.toFinish,
    amount: inputs.amount,
    clock: (secs) => timeText(secs, b.locale),
    discreet: inputs.discreet,
    live,
  };
  // A balance reads as everywhere else on the device (a phone's two decimals); what a source needs stays exact.
  const held: Record<PaySource, number | null> = { core: core?.availableDuffs ?? null, platform: platformDuffs, shielded: wait.balance };
  const coreGap = useCoreGapText(walletId, network, core?.availableDuffs ?? null);
  const brief = (r: PaySourceRow): PaySourceRow => {
    const said = r.source === "core" && coreGap ? { ...r, detail: coreGap } : r;
    return said.balance === null || held[said.source] === null ? said : { ...said, balance: `${shown.brief(held[said.source]!)} ${shown.name}` };
  };
  const step = privacyStep(pay);
  const briefStep: SourceStep =
    step.kind === "sources"
      ? { ...step, rows: step.rows.map(brief), platform: step.platform && brief(step.platform) }
      : { ...step, platform: step.platform && brief(step.platform) };
  return { step: briefStep, elsewhere, rows: payWithRows(pay).map(brief), coreState, shieldedState, core, platform, readiness, finish: wait.finish };
}

/** A phone does not ask where a new username is paid from (owner: no user action needed for it):
 * Shielded when it can pay now, else the Dash wallet when it can. `"wait"` while one is still being
 * read; `null` when neither can pay, so the step shows why, or Platform for the user to pick: its
 * payment is public. So is the Dash wallet's, so it is the user's pick too when the latest read of
 * the Shielded balance (`shieldedState`) failed: it may have enough by now. An
 * earlier answer that Shielded can pay stands: it pays privately, and the fee screen asks for a quote of
 * its own before it can. The fee screen's "Pay with" row changes it. */
export function autoSource(step: SourceStep, core: PaySourceRow, coreState: ReadState, shieldedState: ReadState): PaySource | "wait" | null {
  if (step.kind === "loading") return "wait";
  if (step.kind === "sources" && step.preselect === "shielded") return "shielded";
  if (coreState === "reading") return "wait";
  if (coreState === "failed" || core.reason !== null || shieldedState === "failed") return null;
  return shieldedState === "reading" ? "wait" : "core";
}

/** The wizard sessions (their `mode`) a phone moved past the source step: Back from the name
 * leaves instead of landing on a step it never showed. */
const autoPicked = new WeakSet<object>();

/** The sessions whose source step a phone showed because the Shielded balance could not be read: a
 * later read that answers changes what it offers, and the pick stays the user's. */
const asked = new WeakSet<object>();

/** How long the source step waits for a read of the Shielded balance: one can hang while a Shielded pass runs. */
const READ_LASTS_MS = 5_000;

/** "Make your username private" (C-funding F19; the iOS and Android wallets' step): Shielded first
 * when it can pay, Dash wallet always, Platform behind Advanced when it can pay.
 * While Shielded cannot pay, a tip card replaces the sources, with "Shield your funds
 * first" (Transfer to Shielded) and "Continue without privacy". With no balance that can pay it says
 * what to add and offers Receive Dash. A phone skips it (`autoSource`). */
function PrivacyStep({ wiz, walletId, inputs, network, onCore }: { wiz: RegistrationWizard; walletId: string; inputs: StatusInputs; network: NetworkInfo; onCore: () => void }) {
  useT();
  const id = useId();
  const b = useBackend();
  const compact = useCompact();
  const [advanced, setAdvanced] = useState(false);
  const [slow, setSlow] = useState(false);
  const { step, elsewhere, rows, coreState, shieldedState, core, platform, readiness, finish } = usePaySources(walletId, inputs, network, wiz.identityOnly, slow);
  // Only a source step after the name is about one.
  const { closed } = useStepVote(wiz, walletId, network, wiz.sourceDeferred ? wiz.label : "");
  const shown = useDisplay(network);
  const shortfall = step.kind === "short" && core !== null && elsewhere ? shortfallOf(inputs, core.totalDuffs, core.availableDuffs, elsewhere, wiz.identityOnly) : null;
  const waitingForSync = isWaitingForSync(inputs.status);
  const asksForDash = !waitingForSync && (shortfall === null || shortfall.kind === "add");
  const receiveDash = t("dashpay.topUp.shortfall.receive");
  const skips = compact && !wiz.sourceDeferred && !waitingForSync;
  const leaving = skips && autoPicked.has(wiz.mode);
  // Only a step arrived at with nothing chosen picks: one the user chose (mid-sync, or a retry's) shows.
  const auto = skips && !leaving && wiz.source === null && !asked.has(wiz.mode) ? autoSource(step, rows[0], coreState, shieldedState) : null;
  const waits = auto === "wait" || (step.kind === "loading" && shieldedState === "reading" && !waitingForSync);
  useEffect(() => {
    if (!waits) return;
    const timer = setTimeout(() => setSlow(true), READ_LASTS_MS);
    return () => clearTimeout(timer);
  }, [waits]);
  const asks = skips && !leaving && auto === null && shieldedState === "failed";
  useEffect(() => {
    if (asks) asked.add(wiz.mode);
  }, [asks, wiz]);
  useEffect(() => {
    if (leaving) return void wiz.close();
    if (auto === null || auto === "wait") return;
    autoPicked.add(wiz.mode);
    wiz.setSource(auto);
    wiz.pickSource();
  }, [wiz, leaving, auto]);
  if (leaving || auto !== null)
    return (
      <section className="registration card-l1" data-testid="registration-pay-with" data-kind="auto" aria-busy="true">
        <p className="registration-line registration-auto-source" role="status">
          <span className="spinner" aria-hidden="true" />
          <span className="sr-only">{t("transfer.loading")}</span>
        </p>
        <ActionBar className="registration-actions">
          <DashButton variant="tintedGray" data-testid="registration-cancel" onClick={() => wiz.close()}>
            {REG_COPY.name.cancel}
          </DashButton>
        </ActionBar>
      </section>
    );
  if (closed) return <ClosedSource wiz={wiz} inputs={inputs} closed={closed} />;
  const offered = step.kind === "sources" ? [...step.rows, ...(advanced && step.platform ? [step.platform] : [])] : advanced && step.platform ? [step.platform] : [];
  const chosen = offered.find((r) => r.source === (wiz.source ?? (step.kind === "sources" ? step.preselect : null)));
  // The only way to pay says its price before it is picked, so the pick moves nothing.
  const priced = chosen ?? (step.kind === "sources" && step.rows.length === 1 ? step.rows[0] : undefined);
  const platformQuote = platform && "quote" in platform ? platform.quote.platform : null;
  const sourceTotal =
    priced?.source === "shielded"
      ? readiness?.denomination !== null && readiness?.denomination !== undefined
        ? creditsToDuffs(readiness.denomination)
        : null
      : priced?.source === "platform"
        ? platformQuote !== null
          ? creditsToDuffsUp(platformQuote.debitCredits)
          : null
        : rows[0].reason === null || priced?.source === "core"
          ? core?.totalDuffs ?? null
          : null;
  const shieldFirst = () => {
    if (waitingForSync) return;
    wiz.close();
    navigate("home");
    transferFor(b, walletId).start("coreToShielded");
  };
  const heading = wiz.identityOnly ? { title: t("dashpay.identityOnly.source"), body: t("dashpay.identityOnly.privacy") } : privacyHeading(step);
  return (
    <section className="registration card-l1" data-testid="registration-pay-with" data-kind={step.kind} aria-labelledby={`${id}-title`}>
      <header className="registration-header">
        <h2 className="registration-title" id={`${id}-title`}>
          {heading.title}
        </h2>
      </header>
      <form
        className="registration-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (waitingForSync || chosen?.reason !== null) return;
          if (chosen.source === "core") onCore();
          else {
            wiz.setSource(chosen.source);
            wiz.pickSource();
          }
        }}
      >
        {step.kind === "loading" && <p className="registration-line">{t("transfer.loading")}</p>}
        {step.kind === "tip" && (
          <div className="privacy-tip" role="note" data-testid="privacy-tip" data-kind={step.tip.kind} data-tone={step.tip.kind === "pool" ? "warning" : undefined}>
            <p className="privacy-tip-title">{step.tip.title}</p>
            <p className="privacy-tip-text">{step.tip.text}</p>
          </div>
        )}
        {step.kind === "short" && core !== null && (
          <p className="registration-line" data-testid="registration-no-funds">
            {waitingForSync ? (wiz.identityOnly ? t("dashpay.identityOnly.sync") : REG_COPY.name.syncWait)
              : shortfall === null ? t("transfer.loading")
              : wiz.identityOnly && !elsewhere?.mixed && shortfall.kind === "add" ? t("dashpay.identityOnly.short", { amount: inputs.amount(roundedCost(core.totalDuffs)) })
              : wiz.identityOnly && shortfall.kind === "arriving" ? t("common.fundsConfirming", { amount: inputs.discreet ? shown.masked() : inputs.amount(elsewhere!.arriving) })
              : shortfall.text}
          </p>
        )}
        {offered.length > 0 && (
          <fieldset className={`${compact ? "topup-choices" : "pay-from"} pay-with-sources`} aria-labelledby={`${id}-title`}>
            {offered.map((r) => (
              <SourceChoice key={r.source} id={id} row={r} note={wiz.identityOnly && r.source !== "platform" ? null : SOURCE_NOTE[r.source]?.() ?? null} selected={chosen === r} wiz={wiz} regular={!compact} />
            ))}
          </fieldset>
        )}
        {step.kind !== "loading" && sourceTotal !== null && (
            <div className="registration-cost" data-testid="registration-source-cost">
              <p className="registration-fee">
                <span>{wiz.identityOnly ? t("dashpay.identityOnly.cost") : REG_COPY.confirm.offer.total}</span>
                <span className="registration-fee-amount" data-testid="registration-source-total">{inputs.amount(sourceTotal)}</span>
              </p>
              <p className="registration-line">{wiz.identityOnly ? t("dashpay.identityOnly.sourceEstimate") : REG_COPY.confirm.sourceEstimate}</p>
            </div>
        )}
        {step.platform !== null && !advanced && (
          <DashButton variant="tintedBlue" size="small" data-testid="privacy-advanced" onClick={() => setAdvanced(true)}>
            {PRIVACY_COPY.advanced}
          </DashButton>
        )}
        <ActionBar className="registration-actions">
          {wiz.sourceDeferred ? (
            <DashButton variant="tintedGray" data-testid="registration-back" onClick={() => wiz.back()}>
              {REG_COPY.confirm.back}
            </DashButton>
          ) : (
            <DashButton variant="tintedGray" data-testid="registration-cancel" onClick={() => wiz.close()}>
              {REG_COPY.name.cancel}
            </DashButton>
          )}
          {step.kind === "tip" ? (
            <>
              {step.corePays && (
                <DashButton variant="tintedGray" data-testid="privacy-without" disabled={waitingForSync} onClick={onCore}>
                  {PRIVACY_COPY.withoutPrivacy}
                </DashButton>
              )}
              {chosen && (
                <DashButton variant="tintedGray" type="submit" data-testid="registration-next" disabled={waitingForSync || chosen.reason !== null}>
                  {REG_COPY.name.next}
                </DashButton>
              )}
              {step.tip.kind === "finish" ? (
                <DashButton variant="filledBlue" data-testid="privacy-finish" onClick={() => { wiz.close(); finish(); }}>
                  {SHIELDED_COPY.card.finish}
                </DashButton>
              ) : step.corePays && (
                <DashButton variant="filledBlue" data-testid="privacy-shield-first" disabled={waitingForSync || !step.shieldFirst} onClick={shieldFirst}>
                  {PRIVACY_COPY.shieldFirst}
                </DashButton>
              )}
            </>
          ) : step.kind === "short" && !waitingForSync && shortfall?.kind === "move" ? (
            <DashButton variant="filledBlue" data-testid="registration-move" onClick={() => {
              wiz.close();
              navigate("home");
              transferFor(b, walletId).startAt("mixed", "core");
            }}>
              {t("dashpay.join.move")}
            </DashButton>
          ) : step.kind === "short" ? (
            <DashButton variant="filledBlue" data-testid={asksForDash ? "registration-receive" : "registration-next"} disabled={asksForDash && shortfall === null} aria-disabled={!asksForDash || undefined} onClick={() => asksForDash && navigate("receive")}>
              <SlotLabel label={asksForDash ? receiveDash : REG_COPY.name.next} other={asksForDash ? REG_COPY.name.next : receiveDash} />
            </DashButton>
          ) : (
            <DashButton variant="filledBlue" type="submit" data-testid="registration-next" disabled={waitingForSync || chosen === undefined || chosen.reason !== null}>
              {REG_COPY.name.next}
            </DashButton>
          )}
        </ActionBar>
      </form>
    </section>
  );
}

/** What pays, on a phone, where there is nothing to choose. */
function FromRow({ value }: { value: string }) {
  const row = useRef<HTMLDivElement>(null);
  useRowFit(row, useCompact());
  return (
    <InsetGroup className="registration-pay-with-row ph-group">
      <div ref={row} className="fold-row ph-item ph-row" data-testid="registration-from">
        <span className="fold-row-text ph-item-title">
          <span className="fold-row-title">{PAY_WITH_COPY.title}</span>
        </span>
        <span className="fold-row-value ph-item-value">{value}</span>
      </div>
    </InsetGroup>
  );
}

/** The source step once nobody new gets the name: nothing to pick, and the focus a source had goes to the title. */
function ClosedSource({ wiz, inputs, closed }: { wiz: RegistrationWizard; inputs: StatusInputs; closed: GoneCode }) {
  useT();
  const id = useId();
  const title = useRef<HTMLHeadingElement>(null);
  useFocusFallback(wiz, () => title.current);
  return (
    <section className="registration card-l1" data-testid="registration-pay-with" data-kind="closed" aria-labelledby={`${id}-title`}>
      <h2 className="registration-title" id={`${id}-title`} ref={title} tabIndex={-1}>{REG_COPY.name.title}</h2>
      <ChosenName label={wiz.label} />
      <VoteClosedLine wiz={wiz} inputs={inputs} closed={closed} />
      <VoteClosedActions wiz={wiz} />
    </section>
  );
}

/** The fee screen's "Pay with" on a phone, which skipped the source step: the source chosen, and a
 * sheet to change it. Platform is offered only when it can pay; a source this network lacks is not shown. `title`: where
 * the focus goes when the vote closes under the sheet and takes the row with it. */
function PayWithRow({ wiz, walletId, inputs, network, title }: { wiz: RegistrationWizard; walletId: string; inputs: StatusInputs; network: NetworkInfo; title: RefObject<HTMLElement | null> }) {
  useT();
  const id = useId();
  const { rows } = usePaySources(walletId, inputs, network, wiz.identityOnly);
  const offered = rows.filter((r) => r.reason !== PAY_WITH_COPY.notOffered && (r.source !== "platform" || r.reason === null));
  const chosen = offered.find((r) => r.source === (wiz.source ?? "core"));
  const paidFrom = PAY_WITH_COPY[wiz.source ?? "core"];
  const row = useRef<HTMLElement>(null);
  const drawn = offered.length >= 2;
  useRowFit(row, useCompact() && drawn);
  if (!drawn) return <FromRow value={paidFrom} />;
  return (
    <InsetGroup className="registration-pay-with-row ph-group">
      <FoldOnPhone title={PAY_WITH_COPY.title} value={paidFrom} testId="registration-source" rowRef={row} returnFocus={() => (row.current ? null : title.current)} disabled={wiz.running !== null}>
        {(close) => (
          <fieldset className="topup-choices pay-with-sources" aria-label={PAY_WITH_COPY.title}>
            {offered.map((r) => (
              <SourceChoice
                key={r.source}
                id={id}
                row={r}
                note={SOURCE_NOTE[r.source]?.() ?? null}
                selected={chosen === r}
                wiz={wiz}
                onPick={() => {
                  wiz.clearError();
                  close();
                }}
              />
            ))}
          </fieldset>
        )}
      </FoldOnPhone>
    </InsetGroup>
  );
}

/** Steps 1 and 2 (after the source step when it was opened), and the passphrase prompt their grants
 * ask for. */
export function WizardSteps({ wiz, walletId, inputs, network, onCore }: { wiz: RegistrationWizard; walletId: string; inputs: StatusInputs; network: NetworkInfo; onCore: () => void }) {
  useT();
  useModel(wiz);
  return (
    <>
      {wiz.step === "source" && <PrivacyStep wiz={wiz} walletId={walletId} inputs={inputs} network={network} onCore={onCore} />}
      {wiz.step === "name" && <NameStep wiz={wiz} walletId={walletId} inputs={inputs} network={network} />}
      {wiz.step === "instant" && <InstantStep wiz={wiz} walletId={walletId} network={network} />}
      {wiz.step === "confirm" && <ConfirmStep wiz={wiz} walletId={walletId} inputs={inputs} network={network} />}
      <GrantSheet grants={wiz.grants} />
    </>
  );
}

const STEP_STATE: Partial<Record<ScreenModel["kind"], "failed" | "waiting">> = { retry: "failed", failed: "failed", stopped: "failed", paused: "waiting", unlock: "waiting", repair: "waiting", held: "waiting" };

/** The three steps of a registration as a phone's stepper: those passed ticked, the one under way
 * running (or waiting on the user, or stopped), the rest to come. */
function RegistrationStepper({ step, claim, kind }: { step: CardStep; claim: boolean; kind: ScreenModel["kind"] }) {
  const tr = useT();
  const names = [claim ? tr("dashpay.step.checkingInvitation") : tr("dashpay.step.payment"), tr("dashpay.step.identity"), tr("dashpay.step.username")];
  return (
    <ol className="registration-stepper" data-testid="registration-stepper" aria-label={tr("dashpay.step.progress")}>
      {names.map((name, i) => {
        const n = i + 1;
        const state = n < step.n ? "done" : n > step.n ? "todo" : (STEP_STATE[kind] ?? "current");
        return (
          <li key={name} data-state={state} aria-current={n === step.n ? "step" : undefined}>
            {name}
          </li>
        );
      })}
    </ol>
  );
}

/** A registration's progress or result (R1–R11), or a name's from credits (D6). `data-kind` is
 * the screen, `data-phase` and `data-waiting` the row's. */
export function RegistrationScreen({
  wiz,
  model,
  phase,
  waiting,
  claim = false,
  fromPlatform = false,
  unsigned = false,
  onAction,
  inputs,
  share = null,
  search = null,
}: {
  wiz: RegistrationWizard;
  model: ScreenModel;
  phase?: string;
  waiting?: string | null;
  /** The row is an invitation's claim (DP5-03): its refusals in the claim's words. */
  claim?: boolean;
  /** The row is paid from the Platform balance: its refusals in that balance's words. */
  fromPlatform?: boolean;
  /** Its Continue asks for no approval (`continuesUnsigned`). */
  unsigned?: boolean;
  onAction: (kind: ScreenActionKind) => void;
  inputs: StatusInputs;
  /** Whose username the welcome's Share my username shows, once known. */
  share?: { walletId: string; identity: string; username: string | null } | null;
  /** The search `findIdentity` runs: what it came to, and its passphrase prompt. */
  search?: Pick<IdentitiesModel, "running" | "result" | "grants"> | null;
}) {
  const tr = useT();
  useModel(wiz);
  const id = useId();
  const [votingInfo, setVotingInfo] = useState(false);
  const [movingTo, setMovingTo] = useState<string | null>(null);
  const oldKey = useRef<HTMLButtonElement>(null);
  const [sharing, setSharing] = useState(false);
  // As on My Profile, sharing follows the engine's link for the name shown. An open sheet closes
  // once that link is refused or the name is gone, and waits for another click.
  const link = useMyUserLink(share?.walletId ?? "", share?.identity ?? "", share !== null);
  const linkKind = share ? myQr(link, share.username).kind : null;
  const sheetOpen = linkKind === "link" || linkKind === "loading";
  useEffect(() => {
    if (!sheetOpen) setSharing(false);
  }, [sheetOpen]);
  const prompt = search?.grants;
  // The search is over once the identity is found another way: its prompt goes with it.
  useEffect(() => (prompt ? () => prompt.cancel() : undefined), [prompt]);
  const { step } = model;
  const busy = wiz.running !== null || (search?.running ?? null) !== null;
  const keyless = (kind: ScreenActionKind) => inputs.keyless === true && SIGNED_ACTIONS.has(kind) && !(unsigned && kind === "continue");
  const welcome = model.kind === "done";
  const compact = useCompact();
  // A phone's stepper says the payment is confirming and the run goes on without the screen.
  const quiet = compact && step !== null && model.kind === "progress" ? [tr("dashpay.wait.payment"), REG_COPY.progress.close] : [];
  const lines = model.lines.filter((line) => !quiet.includes(line));
  const section = useRef<HTMLElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const [announced, setAnnounced] = useState("");
  const shown = useRef<boolean | null>(null);
  const latest = useRef(model);
  latest.current = model;
  // The progress screen's controls go when it turns into the welcome, and focus with them; start
  // keyboard users at the title then, and on any screen that appears with focus lost. Focus still
  // somewhere else stays, and the welcome is announced instead, as it is when the title already
  // has focus and so does not take it anew.
  useFocusFallback(wiz, () => title.current, welcome);
  useEffect(() => {
    const from = shown.current;
    shown.current = welcome;
    if (!welcome) return setAnnounced("");
    // `kept`: the title may hold focus from before, with no new focus event to read it.
    // `late`: from a frame, where the text is committed at once, before a sheet can cover it again.
    const announce = (kept: boolean, late = false) => {
      const active = document.activeElement;
      if (active !== title.current && (focusIsLost(title.current) || section.current?.contains(active))) title.current?.focus();
      else if (active !== title.current || kept) {
        const say = () => setAnnounced(REG_COPY.announced(latest.current.title, latest.current.lines));
        if (late) flushSync(say);
        else say();
      }
    };
    // Behind a sheet the screen is inert, so neither reaches a reader: once it is not, a frame
    // later (after the sheet gave focus back).
    const covered = () => section.current?.closest("[inert]") != null;
    if (!covered()) return announce(from === false);
    let frame = 0;
    const watch = new MutationObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (covered()) return;
        watch.disconnect();
        announce(false, true);
      });
    });
    watch.observe(document.body, { attributes: true, attributeFilter: ["inert"], subtree: true });
    return () => {
      watch.disconnect();
      cancelAnimationFrame(frame);
    };
    // Only the switch to the welcome moves focus or speaks, not a later change of its text.
  }, [welcome]);
  return (
    <section
      ref={section}
      className={welcome ? "registration registration-welcome card-l1" : "registration card-l1"}
      data-testid="registration-screen"
      data-kind={model.kind}
      data-phase={phase}
      data-waiting={waiting ?? undefined}
      aria-labelledby={welcome ? undefined : `${id}-title`}
    >
      <p role="status" className="sr-only" data-testid="registration-announced">
        {announced}
      </p>
      {/* Changes as the run moves on, announced politely, as the Home card (DP1-08 D25). The
          welcome is announced by its focused title instead, so it is not read twice. */}
      <div role={welcome ? undefined : "status"} className="registration-live">
        <h2
          className="registration-title verbatim"
          id={`${id}-title`}
          ref={title}
          tabIndex={-1}
          aria-describedby={welcome ? `${id}-lines` : undefined}
        >
          {model.title}
          {model.busy && <span className="spinner registration-spinner" aria-hidden="true" />}
        </h2>
        {/* A phone's stepper below names every step: the line would say the current one again. */}
        {step && (
          <RegularOnly>
            <div className="dashpay-card-step" data-testid="registration-progress-step">
              <span>{tr("dashpay.step.shown", { step: `${step.n}/3`, text: step.text })}</span>
              <progress className="dashpay-card-progress" max={3} value={step.n} aria-label={tr("dashpay.step.progress")} />
            </div>
          </RegularOnly>
        )}
        <div data-testid="registration-lines" id={`${id}-lines`}>
          {lines.map((line) => (
            <p key={line} className="registration-line verbatim">
              {line}
            </p>
          ))}
        </div>
      </div>
      {step && (
        <CompactOnly>
          <RegistrationStepper step={step} claim={claim} kind={model.kind} />
        </CompactOnly>
      )}
      {model.identity && (
        <>
          <IdentityTransfer key={model.identity} walletId={wiz.walletId} identity={model.identity} />
          <OldIdentityOffer walletId={wiz.walletId} buttonRef={oldKey} onOpen={() => setMovingTo(model.identity ?? null)} />
        </>
      )}
      {/* Beside the offer, not in it: the first username to arrive takes the offer away, and the result stays. */}
      {movingTo !== null && <OldIdentitySheet walletId={wiz.walletId} identity={movingTo} returnFocus={() => oldKey.current ?? title.current} onClose={() => setMovingTo(null)} />}
      {wiz.finished && (
        <p className="registration-line verbatim" role="status" data-testid="registration-finished">
          {REG_COPY.finished(wiz.finished)}
        </p>
      )}
      {search?.result && (
        <p className={search.result.ok ? "registration-line" : "form-problem"} role={search.result.ok ? "status" : "alert"} data-testid="registration-search-result">
          {search.result.text}
        </p>
      )}
      <ErrorLine wiz={wiz} inputs={inputs} claim={claim} fromPlatform={fromPlatform} />
      {welcome && (
        <WelcomeSteps
          disabled={wiz.running !== null}
          canEdit={inputs.main !== undefined}
          canShare={linkKind === "link"}
          onStep={(kind) => (kind === "share" ? setSharing(true) : onAction(kind))}
        />
      )}
      {model.actions.some((a) => keyless(a.kind)) && (
        <p className="registration-line" id={`${id}-keyless`} data-testid="registration-keyless">
          {tr("home.keysFirst")}
        </p>
      )}
      <ActionBar className="registration-actions">
        {model.actions.map((a, i) => (
          <DashButton
            key={a.kind}
            // A window's welcome leads with its next steps; a phone's one way on is its primary.
            variant={i === 0 && (!welcome || compact) ? "filledBlue" : "tintedBlue"}
            data-testid={`registration-${a.kind}`}
            disabled={busy || keyless(a.kind)}
            why={keyless(a.kind) ? tr("home.keysFirst") : null}
            whyId={`${id}-keyless`}
            onClick={() => (a.kind === "votingInfo" ? setVotingInfo(true) : onAction(a.kind))}
          >
            {busy && i === 0 && <span className="spinner" aria-hidden="true" />}
            {a.label}
          </DashButton>
        ))}
      </ActionBar>
      <GrantSheet grants={wiz.grants} />
      {search && <GrantSheet grants={search.grants} />}
      {votingInfo && <VotingInfoSheet onClose={() => setVotingInfo(false)} />}
      {sharing && share && sheetOpen && (
        <ShareSheet
          walletId={share.walletId}
          identity={share.identity}
          who={share.username ? { name: null, username: share.username } : null}
          testId="welcome-share-sheet"
          returnFocus={() => {
            const button = document.getElementById("welcome-share");
            return button instanceof HTMLButtonElement && !button.disabled ? button : title.current;
          }}
          onClose={() => setSharing(false)}
        />
      )}
    </section>
  );
}
