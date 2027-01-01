// The DashPay status surfaces' view model (DASHPAY §4 `DashPayStatusModel` and
// `JoinDashPayViewModel`, F1; DP1-08): the Home card for each banner state, the Join page's
// readiness, and their copy. Plain TypeScript over the generated types, no React; the queries are
// in queries.ts and the screens in screens/dashpay. Copy follows the mobile wallets (iOS
// `JoinDashPayView.swift`, `JoinDashPayScreen.swift`, `VotingInfoScreen.swift`; Android
// `strings-dashpay.xml`), adapted where the desktop differs (DP1-08 D-rows).

import type { DashPayStatus, IdentitySummary, LockStateName, RegistrationFailure, RegistrationPhaseName, RegistrationRequest, RegistrationStatus, RegistrationWaitName, ShieldedCheckName, ShieldedReadiness, StartupStatus } from "../api/generated/types";
import { type FundingDisplay, fundingMask, fundingSetAside, heldText } from "../api/errorText";
import { CREDITS_PER_DUFF } from "../api/pending";
import type { ShieldedHold } from "../api/queries";
import { stoppedText } from "../api/stoppedText";
import { RESCAN_TEXT } from "../app/rescan";
import { wholePercent } from "../format/sync";
import { messageTable, t } from "../i18n";
import { homographSafe, INSTANT_COPY, instantOffer, nameDuringVote, VOTE_COPY, type AskedTemporary, type InstantInputs } from "./instantOffer";


/** Each rendered state of the Home card (the design's state inventory, S2–S17; DP1-10's S19, S20). */
export type CardState =
  | "error"
  | "looking"
  | "notStarted"
  | "unlockToLook"
  | "waitsForNetwork"
  | "lookFailed"
  | "join"
  | "joinWaiting"
  | "watchOnly"
  | "registering"
  | "creating"
  | "creatingUnlock"
  | "creatingPaused"
  | "creatingRepair"
  | "creatingHeld"
  | "voting"
  | "noUsername"
  | "lowCredits"
  | "emptyCredits";

/** What a card's button does: the screen maps each to its navigation or call. */
export type CardActionKind =
  | "join"
  | "sync"
  | "retry"
  | "unlock"
  | "continue"
  | "moveToCore"
  | "repair"
  | "votingInfo"
  | "chooseName"
  | "buyCredits"
  /** D13's instant username from the identity's credits; `instantRetry` prefilled with the
   * temporary name its registration could not register (`CardModel.retryLabel`). */
  | "instantName"
  | "instantRetry";

export interface CardAction {
  kind: CardActionKind;
  label: string;
  disabled: boolean;
}

/** The card's look: `pending` for a registration or a vote under way, `problem` when the user has
 * something to fix, `quiet` for the rest. */
export type CardTone = "quiet" | "pending" | "problem";

/** A registration's step (D4): Android's three, as iOS's Home row counts them. */
export interface CardStep {
  n: 1 | 2 | 3;
  text: string;
}

export interface CardModel {
  state: CardState;
  tone: CardTone;
  title: string;
  /** Lines under the title, each its own paragraph. */
  lines: string[];
  step: CardStep | null;
  /** A spinner beside the title: DashPay is busy and nothing waits for the user. */
  busy: boolean;
  /** The pill under the card (iOS "Available after sync finishes"). */
  note: string | null;
  /** Accessible name for the pill button when `note` opens Sync progress. */
  noteLabel?: string;
  action: CardAction | null;
  /** A second button beside `action` (a held Platform payment's Move to Dash wallet). */
  secondary: CardAction | null;
  /** The temporary name `instantRetry` tries again. */
  retryLabel?: string;
}

export interface StatusInputs {
  display?: FundingDisplay;
  status: DashPayStatus | undefined;
  /** The status read failed. */
  statusError: boolean;
  /** The main identity's summary, `undefined` while unread. */
  main: IdentitySummary | undefined;
  /** The status names a main identity whose summary has no answer yet (a failed read is not unread). */
  mainUnread?: boolean;
  /** The main identity's summary read failed. */
  mainFailed?: boolean;
  /** The registration the `registering` status names, `undefined` while unread or missing. */
  registration: RegistrationStatus | undefined;
  lock: LockStateName | undefined;
  deviceUnlocked?: boolean;
  syncing?: boolean;
  /** Sync progress (0–100) while syncing, else `null`. */
  syncPercent: number | null;
  /** The Dash network does not run, and DashPay looks again only while it does. */
  networkStopped: boolean;
  /** A contest's end (UNIX s) as the screen shows a date. */
  date: (secs: number) => string;
  /** Duffs with the unit. */
  amount: (duffs: number) => string;
  /** Discreet mode: the card leaves out the wallet's balance. */
  discreet: boolean;
  /** Why the identity has no username yet, for one paid for whose vote closed first (registration.ts `closedVoteLine`). */
  closedVote?: string | null;
  /** The registrations that say so are not read yet. */
  closedVoteUnread?: boolean;
  /** While the own contest is open: what the instant username's offer reads (D4 reversed). */
  instant?: InstantInputs;
  /** The wallet's keys are not on this device (api/queries.ts `useKeyless`). */
  keyless?: boolean;
}

/** `table` with `rest`'s members, its getters kept (a spread would read them once). */
export const withTable = <A extends object, B extends object>(table: A, rest: B): A & B => Object.defineProperties(rest, Object.getOwnPropertyDescriptors(table)) as A & B;

const at = <K extends string>(prefix: string, keys: readonly K[]) => messageTable(`dashpay.card.${prefix}`, keys);

export const COPY = {
  error: at("error", ["title", "message", "action"]),
  looking: at("looking", ["title"]),
  notStarted: at("notStarted", ["title", "message"]),
  unlockToLook: at("unlockToLook", ["title", "message"]),
  lookFailed: at("lookFailed", ["title", "message"]),
  unverified: at("unverified", ["title", "message"]),
  join: at("join", ["title", "message", "action"]),
  joinWaiting: at("joinWaiting", ["note", "openSync"]),
  watchOnly: at("watchOnly", ["title", "message"]),
  registering: at("registering", ["title", "message"]),
  creating: (label: string) => t("dashpay.card.creating", { username: `@${label}` }),
  get paused() {
    return t("dashpay.card.paused");
  },
  repair: at("repair", ["unknown", "finish", "message", "action"]),
  voting: {
    title: (label: string) => t("dashpay.card.voting.title", { username: `@${label}` }),
    get deciding() {
      return t("dashpay.card.voting.deciding");
    },
    endsOn: (date: string) => t("dashpay.card.voting.endsOn", { date }),
    get notify() {
      return t("dashpay.card.voting.notify");
    },
    get noResult() {
      return t("dashpay.card.voting.noResult");
    },
    temporary: (name: string) => t("dashpay.card.voting.temporary", { username: `@${name}` }),
    get action() {
      return t("dashpay.card.voting.action");
    },
  },
  noUsername: at("noUsername", ["title", "message", "action"]),
  // DP1-10 D8: m4 item 44's copy (Android's, its swapped titles corrected).
  lowCredits: at("lowCredits", ["title", "message"]),
  emptyCredits: at("emptyCredits", ["title", "message"]),
  get buyCredits() {
    return t("dashpay.card.buyCredits");
  },
  get unlock() {
    return t("dashpay.card.unlock");
  },
  get continue() {
    return t("dashpay.card.continue");
  },
  get moveToCore() {
    return t("dashpay.card.moveToCore");
  },
};

/** D4: the step a phase is in. `failed` counts as the phase it stopped in. An invitation's claim
 * (`claim`) pays nothing: its first steps are the check and the claim (DP5-03 D10). */
export function stepOf(phase: RegistrationPhaseName, failure: RegistrationFailure | null, claim = false): CardStep {
  const at = phase === "failed" && failure ? failure.phase : phase;
  if (claim) {
    if (at === "draft") return { n: 1, text: t("dashpay.step.checkingInvitation") };
    if (at === "keysPrepared") return { n: 2, text: t("dashpay.step.identity") };
    return { n: 3, text: t("dashpay.step.username") };
  }
  switch (at) {
    case "draft":
    case "keysPrepared":
    case "fundingSent":
      return { n: 1, text: t("dashpay.step.payment") };
    case "proofWaiting":
      return { n: 2, text: t("dashpay.step.identity") };
    default:
      return { n: 3, text: t("dashpay.step.username") };
  }
}

/** What a running registration waits for, as a line under its step (the wizard's progress
 * screen shows the same lines, DP1-09 D11). */
export const WAITS = {
  get instantSend() {
    return t("dashpay.wait.payment");
  },
  get chainLock() {
    return t("dashpay.wait.payment");
  },
  get network() {
    return t("dashpay.wait.network");
  },
  get sync() {
    return t("dashpay.wait.sync");
  },
  get startup() {
    return t("dashpay.wait.startup");
  },
  get unlock() {
    return t("dashpay.wait.unlock");
  },
  get authorize() {
    return t("dashpay.wait.authorize");
  },
  get paymentUnknown() {
    return t("dashpay.wait.paymentUnknown");
  },
  get paymentHeld() {
    return t("dashpay.wait.paymentHeld");
  },
  // These two have their own card (S14).
  fundingUnknown: null,
  needsFinish: null,
} satisfies Record<RegistrationWaitName, string | null>;

/** A Shielded payment of unknown outcome that no run is checking (the app reopened since): Continue
 * checks it again, with no grant. */
export function checksAgain(r: Pick<RegistrationStatus, "waiting" | "fromShielded" | "running" | "failure">): boolean {
  return r.waiting === "paymentUnknown" && r.fromShielded && !r.running && !r.failure;
}

/** What `r` waits for, as a line (`null`: nothing to say, or its own card): a payment whose outcome
 * is unknown names the balance it left. */
export function waitLine(r: Pick<RegistrationStatus, "waiting" | "fromShielded" | "running" | "failure">): string | null {
  if (checksAgain(r)) return t("dashpay.wait.paymentUnknownShieldedIdle");
  if (r.waiting === "paymentUnknown" && r.fromShielded) return t("dashpay.wait.paymentUnknownShielded");
  return r.waiting ? WAITS[r.waiting] : null;
}

/** A held Platform payment's line where Continue and Move to Dash wallet are both offered: it
 * names them, so nothing else shows it. */
export function heldWithBoth() {
  return t("dashpay.wait.paymentHeldActions");
}

/** DP1-09 D21/D26: the row waits for Continue's grant. It says `authorize`, or nothing runs it
 * (`running`) and it waits for a proof or the network: the engine reports an idle row's first
 * missing piece (`idle_wait`) whether or not a run waits for it, and nothing resumes such a row
 * alone (D12). An idle row held for sync or the DashPay start shows progress: once the hold
 * lifts it reads `authorize` or `unlock` and pauses, which D15's poll sees. */
export function awaitsContinue(r: RegistrationStatus): boolean {
  if (r.phase === "done" || r.phase === "failed" || r.phase === "contested" || r.failure) return false;
  return r.waiting === "authorize" || (!r.running && (r.waiting === "chainLock" || r.waiting === "network"));
}


/** DP5-03: an invitation claim's refusals, on its row (`failureText`) and on the claim screen
 * (claim.ts's `CLAIM_COPY`). */
export const CLAIM_REFUSAL = {
  get hasIdentity() {
    return t("dashpay.refusal.hasIdentity");
  },
  claimed: messageTable("dashpay.refusal.claimed", ["title", "text"]),
  expired: messageTable("dashpay.refusal.expired", ["title", "text"]),
  get invalid() {
    return t("dashpay.refusal.invalid");
  },
};

/** D5: why a registration stopped, by its failure's code. */
export function failureText(failure: RegistrationFailure, amount: (duffs: number) => string, discreet = false, fromPlatform = false, fromShielded = false, identityOnly = false, display?: FundingDisplay): string {
  switch (failure.code) {
    // C-funding F10, F12: a create that executed as a paid failure, from either balance.
    case "registration.refunded":
      if (fromShielded && identityOnly) return t("dashpay.identityOnly.refunded");
      if (fromShielded) return t("dashpay.failure.refundedShielded");
      return fromPlatform ? t("dashpay.failure.refundedPlatform") : t("dashpay.failure.stoppedWith", { code: failure.code });
    case "registration.payment_consumed":
      return identityOnly ? t("dashpay.identityOnly.consumed") : t("dashpay.failure.consumedShielded");
    case "registration.registered_elsewhere":
      return t("dashpay.failure.registeredElsewhere");
    case "registration.shielded_not_ready":
      return identityOnly ? t("dashpay.identityOnly.shieldedNotReady") : t("dashpay.failure.shieldedNotReady");
    case "shielded.spend_refused":
      return t("dashpay.failure.shieldedRefused");
    // A run that stopped when its Platform plan changed: a re-plan refused, or an exit to the Dash wallet.
    case "registration.quote_changed":
      return t("dashpay.failure.quoteChanged");
    case "registration.funding_insufficient":
      if (identityOnly) {
        const base = failure.needed === null
          ? t("dashpay.identityOnly.insufficient")
          : t("dashpay.identityOnly.short", { amount: amount(Number(failure.needed)) });
        const held = heldText(failure.held === null ? null : Number(failure.held), failure.heldReason, amount, fundingMask(discreet, display));
        return held === null ? base : `${base} ${held}`;
      }
      if (failure.needed === null) return t("dashpay.failure.fundingShort");
      // What the wallet holds stays hidden in discreet mode.
      const base = failure.available === null || discreet
        ? t("dashpay.failure.fundingNeeded", { needed: amount(Number(failure.needed)) })
        : t("dashpay.failure.fundingNeededAvailable", { needed: amount(Number(failure.needed)), available: amount(Number(failure.available)) });
      const held = heldText(failure.held === null ? null : Number(failure.held), failure.heldReason, amount, fundingMask(discreet, display));
      return held === null ? base : `${base} ${held}`;
    case "registration.coins_locked":
      return fundingSetAside(display?.chain);
    case "registration.coins_changed":
      return t("errors.changed");
    case "registration.islock_timeout":
      return t("dashpay.failure.islockTimeout");
    case "registration.not_synced":
      return t("dashpay.failure.notSynced");
    case "rescan_interrupted":
      return RESCAN_TEXT.interrupted;
    // A funding budget below the lock and its fee; Continue asks for a new approval.
    case "platform.grant_exceeded":
      return t("dashpay.failure.grantExceeded");
    case "platform.insufficient_credits":
      return identityOnly ? t("dashpay.identityOnly.insufficient") : t("dashpay.failure.insufficientCredits");
    case "platform.unavailable":
    case "platform.timeout":
      return t("dashpay.failure.unavailable");
    case "platform.proof_invalid":
    case "platform.trust_mismatch":
      return t("errors.platform.unverified");
    // Asked for just before the row pays: a name refused here is not paid for.
    case "name.contest_open":
      return t("dashpay.registration.startError.contestOpen");
    case "name.taken":
      return t("dashpay.failure.nameTaken");
    case "name.locked":
      return t("dashpay.failure.nameLocked");
    case "registration.identity_found":
      return t("dashpay.registration.startError.identityFound");
    case "registration.identity_out_of_reach":
      return t("dashpay.registration.startError.identityOutOfReach");
    case "invitation.already_has_identity":
      return identityOnly ? t("dashpay.identityOnly.existing") : CLAIM_REFUSAL.hasIdentity;
    case "invitation.claimed":
      return t("dashpay.refusal.claimedSentence");
    case "invitation.expired":
      return t("dashpay.refusal.expiredSentence");
    case "invitation.invalid":
      return CLAIM_REFUSAL.invalid;
    default:
      return stoppedText("dashpay.failure.stoppedWith", failure.code);
  }
}

const card = (state: CardState, tone: CardTone, title: string, lines: string[] = [], rest: Partial<CardModel> = {}): CardModel => ({
  state,
  tone,
  title,
  lines,
  step: null,
  busy: false,
  note: null,
  action: null,
  secondary: null,
  ...rest,
});

const action = (kind: CardActionKind, label: string, disabled = false): CardAction => ({ kind, label, disabled });

function unlockAction(lock: LockStateName | undefined, deviceUnlocked?: boolean): CardAction | null {
  if (deviceUnlocked) return action("unlock", t("dashpay.card.enterPassphrase"));
  return lock === "unlockedMixingOnly" ? action("unlock", COPY.unlock) : null;
}

/** S3–S6: DashPay has not said whether the wallet has an identity (BL-153 D2, D16). */
function startupCard(startup: StartupStatus, lock: LockStateName | undefined, networkStopped: boolean, deviceUnlocked = false): CardModel {
  const waits = () => card("waitsForNetwork", "quiet", COPY.looking.title, [t("shell.sync.items.network")]);
  switch (startup) {
    case "notRun":
      return card("notStarted", "quiet", COPY.notStarted.title, [COPY.notStarted.message]);
    case "identityUnsettled":
      return card("unlockToLook", "quiet", COPY.unlockToLook.title, [deviceUnlocked ? t("dashpay.card.scanPassphrase") : COPY.unlockToLook.message], {
        action: unlockAction(lock, deviceUnlocked),
      });
    // The identity's keys do not check against the seed: a restart does not change that.
    case "seedBindingUnverified":
      return card("lookFailed", "problem", COPY.unverified.title, [COPY.unverified.message]);
    case "waitingForNetwork":
      return waits();
    case "discoveryFailed":
    case "identityScanIncomplete":
    case "partialNoIdentity":
      return networkStopped
        ? waits()
        : card("lookFailed", "problem", COPY.lookFailed.title, [t("dashpay.card.looksAgainShortly")]);
    case "partialAccountsPending":
      return card("lookFailed", "problem", COPY.lookFailed.title, [COPY.lookFailed.message]);
    // Running, or an outcome read from a snapshot (D16): the pass will say.
    case "starting":
    case "ready":
    case "noIdentity":
      return card("looking", "quiet", COPY.looking.title, [], { busy: true });
  }
}

/** S10–S14: the registration the status names, by its row. */
function registeringCard(r: RegistrationStatus | undefined, i: StatusInputs): CardModel {
  if (!r) return card("registering", "pending", COPY.registering.title, [COPY.registering.message], { busy: true });
  const step = r.identityOnly ? null : stepOf(r.phase, r.failure, r.invitation !== null);
  const title = r.identityOnly ? t("dashpay.identityOnly.creating") : COPY.creating(r.label);
  if (r.waiting === "fundingUnknown" || r.waiting === "needsFinish") {
    // Unknown: the lock may or may not have gone out; needsFinish: it did.
    const what = r.waiting === "fundingUnknown" ? COPY.repair.unknown : COPY.repair.finish;
    return card("creatingRepair", "problem", title, [what, COPY.repair.message], { step, action: action("repair", COPY.repair.action) });
  }
  // F22: a Platform payment that may still go through: Continue retries it, Move to Dash
  // wallet frees the balance instead.
  if (r.waiting === "paymentHeld" && !r.failure)
    return card("creatingHeld", "problem", title, [heldWithBoth()], {
      step,
      action: action("continue", COPY.continue),
      secondary: action("moveToCore", COPY.moveToCore),
    });
  if (checksAgain(r)) return card("creatingPaused", "problem", title, [t("dashpay.wait.paymentUnknownShieldedIdle")], { step, action: action("continue", COPY.continue) });
  if (r.failure || awaitsContinue(r)) {
    const why = r.failure ? failureText(r.failure, i.amount, i.discreet, r.fromPlatform, r.fromShielded, r.identityOnly, i.display) : WAITS.authorize;
    return card("creatingPaused", "problem", title, [COPY.paused, why], { step, action: action("continue", COPY.continue) });
  }
  if (r.waiting === "unlock") {
    const message = i.deviceUnlocked ? t("lock.passphraseRequired") : WAITS.unlock;
    return card("creatingUnlock", "problem", title, [message], { step, action: unlockAction(i.lock, i.deviceUnlocked) });
  }
  const wait = waitLine(r);
  return card("creating", "pending", title, wait ? [wait] : [], { step, busy: true });
}

/** The temporary name's line while the vote runs: iOS's success line when it is the one the
 * registration asked for and a names read says it is owned, else "Until then you are". */
export function temporaryLine(temporary: string, requested: string, asked: AskedTemporary | null | undefined): string {
  return asked?.outcome === "owned" && asked.label === temporary ? INSTANT_COPY.success(temporary, requested) : COPY.voting.temporary(temporary);
}

/** A username the network still votes on. */
export interface ContestRef {
  label: string;
  endsAt: number | null;
}

/** Every open vote on the main identity's names: the status's own first. */
export const openVotes = (status: DashPayStatus | undefined): ContestRef[] =>
  status?.kind === "contestPending" ? [{ label: status.label, endsAt: status.endsAt }, ...status.others] : [];

/** The main identity's open vote on `label`, in any spelling DPNS takes as the same name. */
export const voteOn = (status: DashPayStatus | undefined, label: string): ContestRef | undefined =>
  openVotes(status).find((v) => homographSafe(v.label) === homographSafe(label));

/** The last second a date can say. Platform leaves a vote whose winner it could not settle open until a time beyond it. */
const LAST_DATE_SECS = 8_640_000_000_000;

export const leftOpen = (endsAt: number | null) => endsAt !== null && endsAt > LAST_DATE_SECS;

/** When a vote is decided; one Platform left open for good has ended without a result. */
export const resultLine = (endsAt: number | null, date: StatusInputs["date"]) =>
  endsAt === null ? COPY.voting.notify : leftOpen(endsAt) ? COPY.voting.noResult : COPY.voting.endsOn(date(endsAt));

/** What is said of an open vote: who decides, when, and the name `until` then. Of one left open for good, that it ended. */
export const votingLines = (endsAt: number | null, date: StatusInputs["date"], until: string | null): string[] =>
  leftOpen(endsAt) ? [resultLine(endsAt, date)] : [COPY.voting.deciding, resultLine(endsAt, date), ...(until ? [until] : [])];

/** What the main identity's names say (D23): it has a name; they are not known yet (unread, a
 * sync pass holds them, or the engine's names pass has not ended); they could not be fetched; or
 * it owns none. Only the last asks for a username. */
export type NamesState = "named" | "updating" | "unknown" | "none";

export function namesState(main: IdentitySummary | undefined): NamesState {
  if (main?.mainName) return "named";
  if (!main || main.namesUpdating || main.namesCheck === "pending") return "updating";
  return main.namesCheck === "failed" ? "unknown" : "none";
}

/** Whether the wallet is still syncing before a DashPay registration can spend or create an identity. */
export function isWaitingForSync(status: DashPayStatus | undefined): boolean {
  return status?.kind === "noIdentity" && status.reason === "waitingForSync";
}

/** The card while the wallet's DashPay state is still being found: a phone shows it from the first
 * frame, so the card that follows takes its place rather than arriving. */
export const lookingCard = (): CardModel => card("looking", "quiet", COPY.looking.title, [], { busy: true });

/** An identity known to have no username, while it is not known yet whether a closed vote is why. */
const whyUnread = (i: StatusInputs): boolean => i.status?.kind === "ready" && namesState(i.main) === "none" && i.closedVoteUnread === true;

/** Whether Home's DashPay row is still being found: the status unread, a startup pass still looking,
 * or a ready identity whose summary or names, or why it has none, are not read yet. A failed read is not pending. */
export function homeCardPending(i: StatusInputs): boolean {
  if (i.statusError) return false;
  switch (i.status?.kind) {
    case undefined:
      return true;
    case "startupIncomplete":
      return homeCard(i)?.state === "looking";
    case "ready":
      return !!i.mainUnread || (i.main !== undefined && namesState(i.main) === "updating") || whyUnread(i);
    default:
      return false;
  }
}

/**
 * The Home card for the wallet's DashPay state (S1–S18), or `null` where Home shows none (D2):
 * the status unread, a `ready` identity with a name, or one whose names, or why it has none, are not known yet. A named
 * identity whose credits are low or depleted has DP1-10's card (S19, S20, D8).
 */
export function homeCard(i: StatusInputs): CardModel | null {
  const c = cardFor(i);
  return c && i.keyless ? withoutKeys(c) : c;
}

/** Home's cards for the main identity's further votes, below `homeCard`'s: which name, and when it is decided. */
export function furtherVoteCards(i: StatusInputs): CardModel[] {
  if (i.statusError) return [];
  return openVotes(i.status)
    .slice(1)
    .map((v) => card("voting", "pending", COPY.voting.title(v.label), [resultLine(v.endsAt, i.date)]));
}

/** What the wallet's keys must sign: off until they are back, and the card says so. */
const NEEDS_KEYS = new Set<CardActionKind>(["join", "continue", "moveToCore", "chooseName", "buyCredits", "instantName", "instantRetry"]);

function withoutKeys(c: CardModel): CardModel {
  const off = (a: CardAction | null) => (a && NEEDS_KEYS.has(a.kind) ? { ...a, disabled: true } : a);
  const held = [c.action, c.secondary].some((a) => a !== null && NEEDS_KEYS.has(a.kind));
  return held ? { ...c, lines: [...c.lines, t("home.keysFirst")], action: off(c.action), secondary: off(c.secondary) } : c;
}

function cardFor(i: StatusInputs): CardModel | null {
  if (i.statusError) return card("error", "problem", COPY.error.title, [COPY.error.message], { action: action("retry", COPY.error.action) });
  const s = i.status;
  switch (s?.kind) {
    case undefined:
      return null;
    case "startupIncomplete":
      return startupCard(s.startup, i.lock, i.networkStopped, i.deviceUnlocked);
    case "noIdentity":
      if (s.reason === "watchOnly") return card("watchOnly", "quiet", COPY.watchOnly.title, [COPY.watchOnly.message]);
      if (s.reason === "waitingForSync") {
        const percent = i.syncPercent === null ? null : wholePercent(i.syncPercent);
        return card("joinWaiting", "quiet", COPY.join.title, [COPY.join.message], {
          note: percent === null ? COPY.joinWaiting.note : t("dashpay.card.joinWaiting.notePercent", { percent }),
          noteLabel: percent === null ? COPY.joinWaiting.openSync : t("dashpay.card.joinWaiting.openSyncPercent", { percent }),
          action: action("join", COPY.join.action, false),
        });
      }
      return card("join", "quiet", COPY.join.title, [COPY.join.message], { action: action("join", COPY.join.action) });
    case "registering":
      return registeringCard(i.registration?.draft === s.draft ? i.registration : undefined, i);
    case "contestPending": {
      // The temporary name shows on a live read only (DASHPAY F5).
      const candidate = i.main && !i.main.namesUpdating && i.main.mainName !== s.label ? i.main.mainName : null;
      const temporary = nameDuringVote(candidate, null, i.instant);
      const lines = votingLines(s.endsAt, i.date, temporary && temporaryLine(temporary, s.label, i.instant?.asked));
      const title = COPY.voting.title(s.label);
      const info = action("votingInfo", COPY.voting.action);
      const offer = instantOffer(i.main, temporary, i.instant);
      switch (offer?.kind) {
        case "create":
          return card("voting", "pending", title, leftOpen(s.endsAt) ? lines : [...lines, VOTE_COPY.instantHint(s.label)], { action: action("instantName", VOTE_COPY.instantAction), secondary: info });
        case "short":
          return card("voting", "pending", title, [...lines, VOTE_COPY.instantShort], { action: action("buyCredits", VOTE_COPY.topUp), secondary: info });
        case "failed":
          // Credits short of the name: Top up first, as for a new one.
          if (offer.short)
            return card("voting", "problem", title, [...lines, INSTANT_COPY.failure(offer.label, leftOpen(s.endsAt)), VOTE_COPY.instantShort], {
              action: action("buyCredits", VOTE_COPY.topUp),
              secondary: info,
            });
          return card("voting", "problem", title, [...lines, INSTANT_COPY.failure(offer.label, leftOpen(s.endsAt))], {
            action: action("instantRetry", INSTANT_COPY.retry),
            secondary: info,
            retryLabel: offer.label,
          });
        default:
          return card("voting", "pending", title, lines, { action: info });
      }
    }
    case "ready": {
      const names = namesState(i.main);
      if (whyUnread(i)) return null;
      if (names === "none")
        return card("noUsername", "quiet", COPY.noUsername.title, [i.closedVote ?? COPY.noUsername.message], { action: action("chooseName", COPY.noUsername.action) });
      const level = names === "named" ? i.main?.creditLevel : null;
      if (level !== "low" && level !== "empty") return null;
      const copy = level === "low" ? COPY.lowCredits : COPY.emptyCredits;
      return card(level === "low" ? "lowCredits" : "emptyCredits", "problem", copy.title, [copy.message], { action: action("buyCredits", COPY.buyCredits) });
    }
  }
}

// ---------------------------------------------------------------------------------------------
// The Join page (`JoinDashPayViewModel`)

/** D6: a valid, non-contested label (20 characters, a digit 2–9). A non-contested name's cost does
 * not depend on its label, so its quote is the cost of any such username. */
export const QUOTE_LABEL = "dashpaydesktopquote2";

export const QUOTE_REQUEST: RegistrationRequest = {
  label: QUOTE_LABEL,
  temporaryLabel: null,
  funding: { kind: "coreBalance" },
  initialProfile: null,
};

/** What one more coin adds to a lock's fee bound (dw-engine fees.rs `LOCK_INPUT_FEE`). */
export const COIN_FEE_DUFFS = 14_900;

/** The quote's figure: its total, with the fee of the coin that brings it, rounded up to 0.001 Dash, so
 * "about" never undersells it. */
export const roundedCost = (totalDuffs: number) => Math.ceil((totalDuffs + COIN_FEE_DUFFS) / 100_000) * 100_000;

const JOIN_FEATURES = ["usernames", "friends", "profile"] as const;

export const JOIN_COPY = withTable(messageTable("dashpay.join", ["headline", "create", "watchOnly", "faqLink"]), {
  get features() {
    return JOIN_FEATURES.map((kind) => ({ kind, title: t(`dashpay.join.features.${kind}.title`) }));
  },
  shortfall: (amount: string) => t("dashpay.join.shortfall", { amount }),
  shortfallMore: (amount: string) => t("dashpay.join.shortfallMore", { amount }),
  shortfallHeld: (parts: string) => t("dashpay.join.shortfallHeld", { parts }),
  unmixed: (identityOnly = false) => identityOnly ? t("dashpay.identityOnly.unmixed") : t("dashpay.join.unmixed"),
  shortfallDiscreet: (amount: string) => t("dashpay.join.shortfallDiscreet", { amount }),
  get shortfallArriving() {
    return t("dashpay.join.shortfallArriving");
  },
  get shortfallFinish() {
    return t("dashpay.registration.payWith.finish");
  },
  get waiting() {
    return COPY.joinWaiting.note;
  },
  joined: (name: string | null) => (name ? t("dashpay.join.joinedAs", { username: `@${name}` }) : t("dashpay.join.joined")),
});

/** What the Join page shows under its intro (J1–J7). */
export type JoinModel =
  /** J1, J2, J7: Create username (disabled until synced), or Receive Dash under a shortfall. The fee shows where it is paid. */
  | {
      kind: "join";
      shortfall: Shortfall | null;
      waiting: boolean;
      /** `reading`: a first read that decides is out, so the button waits; `unknown`: Dash wallet
       * short, and another balance may still pay. */
      open: "reading" | "unknown" | null;
    }
  /** J3 */
  | { kind: "watchOnly" }
  /** J4–J6: the Home card for the state, with its action. */
  | { kind: "card"; card: CardModel }
  /** An identity with a name, or one whose names are not known yet. */
  | { kind: "joined"; username: string | null };

/** Whether a balance has what the registration takes: `unread` while its first read is out,
 * `unknown` when the read failed or the balance may still turn out to have it, `finish` when it will
 * once the user finishes their move into it. */
export type Funds = "yes" | "no" | "unread" | "unknown" | "finish";

/** Dash of the wallet its funding cannot spend now (payments/coreGap.ts). */
export interface DashElsewhere {
  /** Confirming, and spendable once it has. */
  arriving: number;
  /** Funds the wallet already holds but cannot use yet. */
  held: { duffs: number; text: string } | null;
  mixed?: boolean;
  /** What a transfer adds to the funding balance after the sweep and new input fees. */
  moveDuffs?: number;
}

/** What a wallet with no balance that can pay is told: to add Dash, that what is arriving will do,
 * where the Dash it has is, or to finish its move into Shielded. */
export interface Shortfall {
  kind: "add" | "move" | "arriving" | "held" | "finish";
  text: string;
}

/** The checks that say the network takes no Shielded registration. */
export const NOT_OFFERED: readonly ShieldedCheckName[] = ["poolActive", "featureOn", "denomination"];

/** A network that takes no Shielded registration (`platform.feature_off`). */
export const SHIELDED_NOT_OFFERED: ShieldedReadiness = { denomination: null, checks: [{ check: "poolActive", ready: false }], readyAt: null, poolNotes: null, poolRequired: 0, change: null };

/** A readiness quote that failed: this one object, compared as itself. The source step then offers the Dash wallet
 * when it can pay, rather than waiting on it. It says nothing of the balance, which may be enough. */
export const READINESS_FAILED: ShieldedReadiness = { ...SHIELDED_NOT_OFFERED };

/** Why a Shielded balance that reads too small may still have enough: an earlier payment's hold
 * covers the rest, Dash on its way there does by itself (`arrivingDuffs`), or does together with a move the
 * user has to finish (`toFinishDuffs`, both), the first scan has not found its notes yet, or a spend of unknown size is still
 * being checked. `null` when it is too small. */
export function shieldedWaits(readiness: ShieldedReadiness, hold: ShieldedHold | null, balanceDuffs: number | null, arrivingDuffs: number | null = null, toFinishDuffs: number | null = null): "held" | "finish" | "arriving" | "syncing" | "unsettled" | null {
  const failed = (check: ShieldedCheckName) => readiness.checks.some((c) => c.check === check && !c.ready);
  if (readiness.denomination === null || !failed("balance")) return null;
  const short = BigInt(readiness.denomination) - BigInt(balanceDuffs ?? 0) * CREDITS_PER_DUFF - BigInt(hold?.credits ?? 0);
  if (hold !== null && short <= 0n) return "held";
  if (arrivingDuffs !== null && short <= BigInt(arrivingDuffs) * CREDITS_PER_DUFF) return "arriving";
  if (toFinishDuffs !== null && short <= BigInt(toFinishDuffs) * CREDITS_PER_DUFF) return "finish";
  if (failed("synced")) return "syncing";
  return hold === null && failed("noUnsettledSpend") ? "unsettled" : null;
}

/** The Shielded balance as the Join page's shortfall reads it: enough when a member of the
 * network's set fits and the notes cover it, whether or not they may be spent yet. */
export function shieldedFunds(readiness: ShieldedReadiness | null, hold: ShieldedHold | null = null, balanceDuffs: number | null = null, arrivingDuffs: number | null = null, toFinishDuffs: number | null = null): Funds {
  if (readiness === null) return "unread";
  if (readiness === READINESS_FAILED) return "unknown";
  if (readiness.denomination === null || readiness.checks.some((c) => !c.ready && NOT_OFFERED.includes(c.check))) return "no";
  if (readiness.checks.some((c) => c.check === "balance" && c.ready)) return "yes";
  const wait = shieldedWaits(readiness, hold, balanceDuffs, arrivingDuffs, toFinishDuffs);
  return wait === null ? "no" : wait === "finish" ? "finish" : "unknown";
}

export function shortfallOf(i: Pick<StatusInputs, "amount" | "discreet">, costDuffs: number, available: number, elsewhere: DashElsewhere, identityOnly = false): Shortfall {
  if (available + elsewhere.arriving >= costDuffs) return { kind: "arriving", text: JOIN_COPY.shortfallArriving };
  const why = elsewhere.mixed ? JOIN_COPY.unmixed(identityOnly) + " " : "";
  if (available + (elsewhere.moveDuffs ?? 0) >= costDuffs) return { kind: "move", text: why + t("dashpay.join.moveMixed") };
  if (elsewhere.held && available + elsewhere.held.duffs >= costDuffs) return { kind: "held", text: why + JOIN_COPY.shortfallHeld(elsewhere.held.text) };
  const have = available + elsewhere.arriving;
  const amount = i.amount(roundedCost(i.discreet ? costDuffs : costDuffs - have));
  if (elsewhere.mixed) return { kind: "add", text: why + (i.discreet ? t("dashpay.join.needUnmixed", { amount }) : t("dashpay.join.addUnmixed", { amount })) };
  if (i.discreet) return { kind: "add", text: JOIN_COPY.shortfallDiscreet(amount) };
  return { kind: "add", text: have > 0 ? JOIN_COPY.shortfallMore(amount) : JOIN_COPY.shortfall(amount) };
}

/** Every wording the line may change between while the page is open: it keeps the longest one's room. */
export function shortfallRoom(i: Pick<StatusInputs, "amount" | "discreet">, costDuffs: number, mixed = false): string[] {
  const price = i.amount(roundedCost(costDuffs));
  const room = i.discreet ? [JOIN_COPY.shortfallDiscreet(price)] : [JOIN_COPY.shortfall(price), JOIN_COPY.shortfallMore(price)];
  const held = JOIN_COPY.shortfallHeld(t("home.core.gap.locked", { amount: price }));
  if (mixed) room.push(JOIN_COPY.unmixed() + " " + t("dashpay.join.moveMixed"), JOIN_COPY.unmixed() + " " + held);
  return [...room, JOIN_COPY.shortfallArriving, JOIN_COPY.shortfallFinish, held];
}

export function joinModel(
  i: StatusInputs,
  /** The quote's total (duffs), `null` while unread or when it failed. */
  costDuffs: number | null,
  /** What the funding can spend now (duffs, the quote's `availableDuffs`, DP1-09 D5), `null`
   * while unread. */
  available: number | null,
  /** The other balances (C-funding F16): no shortfall unless neither has enough. */
  others: { shielded: Funds; platform: Funds },
  /** `undefined` while unread: never a default, which would stand in for it. */
  elsewhere: DashElsewhere | undefined,
  /** The quote was answered or failed. */
  quoteRead: boolean,
): JoinModel {
  const s = i.status;
  if (!i.statusError && s?.kind === "noIdentity") {
    if (s.reason === "watchOnly") return { kind: "watchOnly" };
    const waiting = s.reason === "waitingForSync";
    const join = (shortfall: Shortfall | null, open: "reading" | "unknown" | null = null): JoinModel => ({ kind: "join", shortfall, waiting, open });
    // D18, as DP1-09 D5 measures it: the coins a start can spend, and no shortfall while the
    // balance is still syncing in.
    if (waiting) return join(null);
    if (costDuffs === null || available === null) return join(null, quoteRead ? null : "reading");
    const { shielded, platform } = others;
    if (available >= costDuffs || shielded === "yes" || platform === "yes") return join(null);
    if (shielded === "unread" || ((shielded === "no" || shielded === "finish") && platform === "unread")) return join(null, "reading");
    if (shielded === "unknown" || platform === "unknown") return join(null, "unknown");
    if (shielded === "finish") return join({ kind: "finish", text: JOIN_COPY.shortfallFinish });
    if (elsewhere === undefined) return join(null, "reading");
    return join(shortfallOf(i, costDuffs, available, elsewhere));
  }
  // The credits cards are My Profile's business: the Join page says the user has joined.
  const c = homeCard(i);
  if (i.syncing && c?.state === "notStarted") return { kind: "card", card: lookingCard() };
  if (c && c.state !== "lowCredits" && c.state !== "emptyCredits") return { kind: "card", card: c };
  // Unread: the intro alone, its button held until the status says.
  if (!s || whyUnread(i)) return { kind: "join", shortfall: null, waiting: true, open: null };
  return { kind: "joined", username: i.main?.mainName ?? null };
}

// ---------------------------------------------------------------------------------------------
// Voting info (IOS-134, AND-071) and the FAQ (IOS-129)

const VOTING_ITEMS = ["someCases", "blocked", "second", "notified", "phrase", "masternodes"] as const;

export const VOTING_INFO = withTable(messageTable("dashpay.votingInfo", ["title", "intro"]), {
  get items() {
    return VOTING_ITEMS.map((k) => ({ title: t(`dashpay.votingInfo.items.${k}.title`), text: t(`dashpay.votingInfo.items.${k}.text`) }));
  },
});

const FAQ_ITEMS = ["what", "cost", "privacy", "privateRequests", "bitcoin", "ethereum", "nameServices", "lostPhrase"] as const;

export const FAQ = withTable(messageTable("dashpay.faq", ["title", "headline", "pitch"]), {
  get items() {
    return FAQ_ITEMS.map((k) => ({ question: t(`dashpay.faq.items.${k}.question`), answer: t(`dashpay.faq.items.${k}.answer`) }));
  },
});
