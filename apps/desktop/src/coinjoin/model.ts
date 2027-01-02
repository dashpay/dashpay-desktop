// The CoinJoin surfaces' view model (U-06): one state per wallet for the Home card and the page
// (docs/design/U-06-coinjoin.md S1–S14), the mixing levels, Settings ▸ CoinJoin's checks, and the
// copy. Plain TypeScript over the generated types, no React; the reads are in queries.ts and the
// screens in screens/coinjoin. Copy: Android's CoinJoin screens (`strings-dashpay.xml`) for the
// mobile parts, dash-qt and Core verbatim for the rest (research 02 §9, the Swift app's
// `L10n+CoinJoin.swift`).

import { errorMessage } from "../api/errorText";
import { hasCode } from "../api/backend";
import type { CoinJoinBalances, CoinJoinLimits, CoinJoinPoolMessage, CoinJoinPoolState, CoinJoinSettings, CoinJoinStatus, CoinJoinStatusCode, LockStateName } from "../api/generated/types";
import { messageTable, t } from "../i18n";
import { en } from "../i18n/en";
import { failureText } from "../onboarding/model";

export const CoinJoinText = {
  get start() {
    return t("coinjoin.start");
  },
  get stop() {
    return t("coinjoin.stop");
  },
  get retry() {
    return t("coinjoin.retry");
  },
  get openSettings() {
    return t("coinjoin.openSettings");
  },
  get dismiss() {
    return t("coinjoin.dismiss");
  },
  get notStarted() {
    return t("coinjoin.notStarted");
  },
  get starting() {
    return t("coinjoin.starting");
  },
  get nextStep() {
    return t("coinjoin.nextStep");
  },
  get mixing() {
    return t("coinjoin.mixing");
  },
  get paused() {
    return t("coinjoin.paused");
  },
  get stopping() {
    return t("coinjoin.stopping");
  },
  get fullyMixed() {
    return t("coinjoin.fullyMixed");
  },
  get stopped() {
    return t("coinjoin.stopped");
  },
  get readFailed() {
    return t("coinjoin.readFailed");
  },
  get disabledTitle() {
    return t("coinjoin.disabledTitle");
  },
  get disabledLine() {
    return t("coinjoin.disabledLine");
  },
  get watchOnly() {
    return t("coinjoin.watchOnly");
  },
  get stoppedLocked() {
    return t("coinjoin.stoppedLocked");
  },
  get stoppedSession() {
    return t("coinjoin.stoppedSession");
  },
  get stoppedWallet() {
    return t("coinjoin.stoppedWallet");
  },
  minimumBalance: (amount: string) => t("coinjoin.minimumBalance", { amount }),
  mixedOf: (mixed: string, of: string) => t("coinjoin.mixedOf", { mixed, of }),
  mixedBalance: (mixed: string) => t("coinjoin.mixedBalance", { mixed }),
  startToward: (target: string) => t("coinjoin.startToward", { target }),
  get levelTitle() {
    return t("coinjoin.levelTitle");
  },
  custom: (rounds: number) => t("coinjoin.custom", { rounds }),
  get customHint() {
    return t("coinjoin.customHint");
  },
  get stopTitle() {
    return t("coinjoin.stopTitle");
  },
  get stopMessage() {
    return t("coinjoin.stopMessage");
  },
  get keepOpen() {
    return t("coinjoin.keepOpen");
  },
  get mixingOnly() {
    return t("coinjoin.mixingOnly");
  },
  get vaultLocked() {
    return t("coinjoin.vaultLocked");
  },
  get disabled() {
    return t("coinjoin.disabled");
  },
  get moveRunning() {
    return t("coinjoin.moveRunning");
  },
  // dash-qt's Options ▸ CoinJoin (QT-046, `optionsdialog.ui`).
  get enableFeatures() {
    return t("coinjoin.enableFeatures");
  },
  get mixingRounds() {
    return t("coinjoin.mixingRounds");
  },
  get mixingRoundsTip() {
    return t("coinjoin.mixingRoundsTip");
  },
  get targetBalance() {
    return t("coinjoin.targetBalance");
  },
  get multiSession() {
    return t("coinjoin.multiSession");
  },
  get parallelSessions() {
    return t("coinjoin.parallelSessions");
  },
  get inputsPerDenomination() {
    return t("coinjoin.inputsPerDenomination");
  },
  get denomsTarget() {
    return t("coinjoin.denomsTarget");
  },
  get denomsMaximum() {
    return t("coinjoin.denomsMaximum");
  },
  get restoreDefaults() {
    return t("coinjoin.restoreDefaults");
  },
  get restoreTitle() {
    return t("coinjoin.restoreTitle");
  },
  get restoreMessage() {
    return t("coinjoin.restoreMessage");
  },
  get saved() {
    return t("coinjoin.saved");
  },
  notSaved: (why: string) => t("coinjoin.notSaved", { why }),
  // QT-042's tooltip and the panel's rows, for Session details.
  get details() {
    return t("coinjoin.details");
  },
  get more() {
    return t("coinjoin.more");
  },
  get overallProgress() {
    return t("coinjoin.overallProgress");
  },
  get denominated() {
    return t("coinjoin.denominated");
  },
  get partiallyMixed() {
    return t("coinjoin.partiallyMixed");
  },
  get mixed() {
    return t("coinjoin.mixed");
  },
  averageRounds: (average: string, rounds: number) => t("coinjoin.averageRounds", { average, rounds }),
  get amountAndRounds() {
    return t("coinjoin.amountAndRounds");
  },
  roundsOf: (n: number) => t("coinjoin.roundsOf", { count: n }),
  get notEnoughInputs() {
    return t("coinjoin.notEnoughInputs");
  },
  get queueSize() {
    return t("coinjoin.queueSize");
  },
  get sessions() {
    return t("coinjoin.sessions");
  },
  get noSessions() {
    return t("coinjoin.noSessions");
  },
  get submittedDenominations() {
    return t("coinjoin.submittedDenominations");
  },
};

/** Core's session status line (`strAutoDenomResult` / `GetStatus`, research 02 §9.4); `null` for a
 * masternode's message that means all is well. */
export function statusLine(code: CoinJoinStatusCode): string | null {
  switch (code.kind) {
    case "idle":
      return t("coinjoin.status.idle");
    case "syncInProgress":
      return t("coinjoin.status.syncInProgress");
    case "walletLocked":
      return t("coinjoin.status.walletLocked");
    case "mixingInProgress":
      return t("coinjoin.status.mixingInProgress");
    case "noMasternodes":
      return t("coinjoin.status.noMasternodes");
    case "notEnoughFunds":
      return t("coinjoin.status.notEnoughFunds");
    case "unconfirmedDenominated":
      return t("coinjoin.status.unconfirmedDenominated");
    case "noCompatibleMasternode":
      return t("coinjoin.status.noCompatibleMasternode");
    case "noCompatibleInputs":
      return t("coinjoin.status.noCompatibleInputs");
    case "tryingToConnect":
      return t("coinjoin.status.tryingToConnect");
    case "noQueueToJoin":
      return t("coinjoin.status.noQueueToJoin");
    case "noRandomMasternode":
      return t("coinjoin.status.noRandomMasternode");
    case "failedToStartQueue":
      return t("coinjoin.status.failedToStartQueue");
    case "waitingInQueue":
      return t("coinjoin.status.waitingInQueue");
    case "signing":
      return t("coinjoin.status.signing");
    case "masternode":
      return poolMessageLine(code.message);
  }
}

/** What a masternode's last message means for the user, in plain words: nothing when all is well;
 * otherwise what happened and what mixing does about it. Core's own text stays in Session details. */
export function poolMessageLine(m: CoinJoinPoolMessage): string | null {
  switch (m) {
    case "noError":
    case "success":
    case "entriesAdded":
      return null;
    case "queueFull":
    case "entriesFull":
    case "recent":
      return t("coinjoin.poolProblem.busy");
    case "denom":
    case "mode":
    case "existingTx":
      return t("coinjoin.poolProblem.noMatch");
    case "session":
      return t("coinjoin.poolProblem.session");
    case "version":
      return t("coinjoin.poolProblem.version");
    case "alreadyHave":
    case "fees":
    case "invalidCollateral":
    case "invalidInput":
    case "invalidScript":
    case "invalidTx":
    case "maximum":
    case "mnList":
    case "missingTx":
    case "sizeMismatch":
    case "nonStandardPubkey":
    case "notAMasternode":
      return t("coinjoin.poolProblem.refused");
  }
}

/** Core `CoinJoin::GetMessageByID`. */
const POOL_MESSAGES: Readonly<Record<CoinJoinPoolMessage, string>> = messageTable(
  "coinjoin.poolMessage",
  Object.keys(en.coinjoin.poolMessage satisfies Record<CoinJoinPoolMessage, string>) as CoinJoinPoolMessage[],
);

export const poolMessageText = (m: CoinJoinPoolMessage) => POOL_MESSAGES[m];

export const POOL_STATE_TEXT: Readonly<Record<CoinJoinPoolState, string>> = messageTable(
  "coinjoin.poolState",
  Object.keys(en.coinjoin.poolState satisfies Record<CoinJoinPoolState, string>) as CoinJoinPoolState[],
);

/** D4: a running mixer that cannot move until sync, masternodes, funds or confirmations do. */
const WAITING = new Set<CoinJoinStatusCode["kind"]>([
  "syncInProgress",
  "noMasternodes",
  "noCompatibleMasternode",
  "noRandomMasternode",
  "notEnoughFunds",
  "noCompatibleInputs",
  "unconfirmedDenominated",
  "walletLocked",
]);

/** The design's S-rows. */
export type ViewState =
  | "loading"
  | "readFailed"
  | "stopping"
  | "starting"
  | "paused"
  | "finished"
  | "mixing"
  | "disabled"
  | "watchOnly"
  | "locked"
  | "error"
  | "tooLittle"
  | "done"
  | "off";

export type ViewActionKind = "start" | "stop" | "retry" | "settings";

export interface ViewAction {
  kind: ViewActionKind;
  label: string;
  disabled: boolean;
}

export interface CoinJoinView {
  state: ViewState;
  title: string;
  /** Under the title: Core's status line while mixing, why it stopped or cannot start. */
  line: string | null;
  /** The share of the target that is fully mixed, floored: the same amounts as `mixed`; `null`
   * without a status. */
  percent: number | null;
  /** Mixing has made some progress (dash-qt's completion, partly mixed coins included). */
  progressed: boolean;
  /** "X of Y tDASH" (D3), X at most Y; masked in discreet mode; `null` without a status. */
  mixed: string | null;
  action: ViewAction | null;
  /** The Home card shows it (D1). */
  onHome: boolean;
  /** A stop the user did not ask for: the Home card offers Dismiss (D1). */
  dismissable: boolean;
  /** Waiting for the engine (starting, stopping): a spinner. */
  busy: boolean;
}

export interface ViewInputs {
  status: CoinJoinStatus | undefined;
  /** The last status read failed (a refetch too: the cached answer may be wrong now). */
  readFailed: boolean;
  readError?: unknown;
  /** An amount with its unit ("1.2345 tDASH"). */
  amount: (duffs: number) => string;
  /** How a minimum is written: to the duff, so what it names is enough. `amount` by default. */
  exact?: (duffs: number) => string;
  /** Discreet mode: amounts show as this instead. */
  masked: string | null;
  /** The wallet's total balance; undefined until read. */
  total?: number;
  /** A start this window saw (D16); absent if it never read the mixer stopped. */
  start?: SeenStart;
  /** `Date.now()` for `start`. */
  now: number;
}

/** How long a start this window saw can read as Starting… (D16): the engine's first step runs 5–15
 * s after Start (dw-coinjoin `AUTO_TIMEOUT_MIN/MAX`), and takes a few seconds. */
export const START_WINDOW_MS = 20_000;

/** A start this window saw (D16): the marks it last read with the mixer stopped, and when it first
 * read the mixer running after that (absent until then). */
export interface SeenStart {
  marks: MixerMarks;
  since?: number;
}

/** What a mixer's step moves (D16): its balances, and the wallet's total, which a funding
 * transaction's fee moves even when it spends and makes only coins the four balances leave out. */
export interface MixerMarks {
  balances: CoinJoinBalances;
  /** Absent when the balance had not been read by then: one read later is not the mixer's step. */
  total?: number;
}

const sameBalances = (a: CoinJoinBalances, b: CoinJoinBalances) =>
  a.anonymizable === b.anonymizable && a.denominated === b.denominated && a.normalizedAnonymized === b.normalizedAnonymized && a.fullyMixed === b.fullyMixed;

export const sameMarks = (a: MixerMarks, b: MixerMarks) => a.total === b.total && sameBalances(a.balances, b.balances);

/** Whether a step moved anything since `marks`: a total read only since then does not count. */
const movedSince = (marks: MixerMarks, now: MixerMarks) => !sameBalances(marks.balances, now.balances) || (marks.total !== undefined && marks.total !== now.total);

const actionLabel = (kind: ViewActionKind): string => {
  switch (kind) {
    case "start":
      return CoinJoinText.start;
    case "stop":
      return CoinJoinText.stop;
    case "retry":
      return CoinJoinText.retry;
    case "settings":
      return CoinJoinText.openSettings;
  }
};

const action = (kind: ViewActionKind, disabled = false): ViewAction => ({ kind, disabled, label: actionLabel(kind) });

/** S1–S14: the first row that matches wins. */
export function coinjoinView({ status, readFailed, readError, amount, exact = amount, masked, total, start, now }: ViewInputs): CoinJoinView {
  const base = { line: null, percent: null, progressed: false, mixed: null, onHome: false, dismissable: false, busy: false };
  if (readFailed) return { ...base, state: "readFailed", title: CoinJoinText.readFailed, line: failureText(readError), action: action("retry") };
  if (!status) return { ...base, state: "loading", title: "", action: null };
  const shown = (duffs: number) => masked ?? amount(duffs);
  // The target can be lowered below what is already mixed: X stops at Y, and the percentage is X
  // of Y, so the two always agree. dash-qt's completion also counts denominated and partly mixed
  // coins: it only says whether mixing has begun and whether it is done.
  const target = status.amountAndRounds.amount;
  const mixedOfTarget = Math.max(0, Math.min(status.balances.fullyMixed, target));
  const percent = target > 0 ? Math.min(100, Math.floor((mixedOfTarget * 100) / target)) : 0;
  const progressed = status.progress.overallPercent > 0;
  const facts = { ...base, percent, progressed, mixed: CoinJoinText.mixedOf(shown(mixedOfTarget), shown(target)) };
  const line = statusLine(status.status);
  // On the amounts too: dash-qt's completion rounds its parts up and reaches 100 a little early.
  const full = target > 0 && status.balances.fullyMixed >= target;
  const running = (state: ViewState, title: string, withLine: boolean, act = action("stop")): CoinJoinView => ({
    ...facts,
    state,
    title,
    line: withLine ? line : null,
    action: act,
    onHome: true,
    busy: state === "starting" || state === "stopping",
  });
  if (status.state === "stopping") return running("stopping", CoinJoinText.stopping, false, action("stop", true));
  if (status.state === "mixing") {
    // A fully mixed mixer waits for new coins: "Not enough funds to mix." below the target, idle
    // above it (dw-engine `auto_denominate` does not rebalance). Neither is a pause or a start.
    if (full) return running("finished", CoinJoinText.fullyMixed, status.status.kind !== "idle");
    // The engine reports `idle` before its first step, after a funding step, and while it waits
    // a block after one (also across Stop and Start): Starting… only for a start this window saw,
    // for a bounded time, while nothing has moved since it read the mixer stopped (D16).
    if (status.status.kind === "idle") {
      const moved = start !== undefined && movedSince(start.marks, { balances: status.balances, total });
      if (start && !moved && now - (start.since ?? now) < START_WINDOW_MS) return running("starting", CoinJoinText.starting, false);
      return { ...running("mixing", CoinJoinText.mixing, false), line: start && !moved ? CoinJoinText.nextStep : null };
    }
    if (WAITING.has(status.status.kind)) return running("paused", CoinJoinText.paused, true);
    return running("mixing", CoinJoinText.mixing, true);
  }
  const u = status.unavailable;
  if (u?.kind === "disabled") return { ...facts, state: "disabled", title: CoinJoinText.disabledTitle, line: CoinJoinText.disabledLine, action: action("settings") };
  if (u?.kind === "watchOnly") return { ...facts, state: "watchOnly", title: CoinJoinText.watchOnly, action: null };
  const stoppedBy = (state: ViewState, why: string): CoinJoinView => ({
    ...facts,
    state,
    title: CoinJoinText.stopped,
    line: why,
    action: action("start", u !== null),
    onHome: true,
    dismissable: true,
  });
  if (status.stopReason === "vaultLocked") return stoppedBy("locked", CoinJoinText.stoppedLocked);
  if (status.stopReason === "sessionClosed") return stoppedBy("error", CoinJoinText.stoppedSession);
  if (status.stopReason === "walletUnloaded") return stoppedBy("error", CoinJoinText.stoppedWallet);
  if (u?.kind === "insufficientFunds")
    return { ...facts, state: "tooLittle", title: CoinJoinText.notStarted, line: CoinJoinText.minimumBalance(exact(u.minDuffs)), action: action("start", true) };
  if (full) return { ...facts, state: "done", title: CoinJoinText.fullyMixed, action: action("start") };
  // After the user's own Stop, or once the wallet has mixing progress (a restart or a Settings
  // turn-off mid-mix), it says Mixing stopped as Home does (0.1.x row 25, issue 1683); before any run it
  // is Not Started. No line, not on Home: it is not news.
  const stopped = status.stopReason === "userRequested" || progressed;
  return { ...facts, state: "off", title: stopped ? CoinJoinText.stopped : CoinJoinText.notStarted, action: action("start") };
}

/** The states in which a run is going: its target is the amount that run mixes toward. */
const RUNNING: ReadonlySet<ViewState> = new Set<ViewState>(["starting", "mixing", "paused", "finished", "stopping"]);

/** The CoinJoin page's status (the Home card keeps `coinjoinView`'s): progress toward the target
 * while a run is going or once mixing has made some (stopped by a lock, an error, the user or a
 * restart); before any, the target is only a setting the user may never have chosen, so the
 * mixed balance shows alone (`mixed`, with its unit, masked in discreet mode). */
export function pageFacts(view: CoinJoinView, mixed: string | null): CoinJoinView {
  if (RUNNING.has(view.state) || view.mixed === null || view.progressed) return view;
  return { ...view, percent: null, mixed: mixed === null ? null : CoinJoinText.mixedBalance(mixed) };
}

/** What a screen reader hears when the view changes: the state, and why for a stop or a refusal.
 * A running mixer's status line moves up to once a second: it is shown, not announced. */
export function announcement(view: CoinJoinView): string {
  const running = view.onHome && !view.dismissable;
  return running || !view.line ? view.title : t("coinjoin.announcement", { title: view.title, line: view.line });
}

/** What a refused settings write says (D11): why, where the app has words for it. */
export function settingsFailureText(e: unknown): string {
  if (hasCode(e, "invalid_argument")) return CoinJoinText.notSaved(errorMessage(e));
  return failureText(e);
}

/** What a failed Start or Stop says (D9). */
export function actionFailureText(e: unknown, exact: (duffs: number) => string): string {
  if (hasCode(e, "coinjoin.vault_locked")) return CoinJoinText.vaultLocked;
  if (hasCode(e, "coinjoin.disabled")) return CoinJoinText.disabled;
  if (hasCode(e, "coinjoin.watch_only")) return CoinJoinText.watchOnly;
  if (hasCode(e, "coinjoin.move_running")) return CoinJoinText.moveRunning;
  if (hasCode(e, "coinjoin.insufficient_funds")) {
    const min = e.data?.kind === "limit" ? e.data.duffs : null;
    return min === null ? t("coinjoin.minimumBalanceUnknown") : CoinJoinText.minimumBalance(exact(min));
  }
  return failureText(e);
}

/** What Home's Mixing tile and its info sheet offer once mixing has stopped: Resume mixing with the
 * saved settings, or why it cannot resume and what helps. */
export type ResumeKind = "resume" | "unlock" | "settings" | "held" | "tooLittle" | "watchOnly";

export interface ResumeView {
  kind: ResumeKind;
  /** The tile's few words in place of the button; `null` where a button says it. */
  short: string | null;
  /** The info sheet's sentence: why, and what to do; `null` when nothing stands in the way. */
  reason: string | null;
}

export interface ResumeInputs {
  lock: LockStateName | undefined;
  /** The wallet is still catching up with the chain. */
  syncing: boolean;
  /** An amount with its unit. */
  amount: (duffs: number) => string;
  /** How a minimum is written: to the duff, so what it names is enough. `amount` by default. */
  exact?: (duffs: number) => string;
  /** Discreet mode: the wallet's own amounts show as this instead. */
  masked: string | null;
}

/** `null` while the mixer runs or winds down, or before its status is read. Mixing cannot use coins
 * an earlier round still holds: with no plain coins to mix, and no unfinished denominations beyond
 * what may be held (the engine counts held ones as unfinished too), Return to Core comes first, for
 * what it can return. Too little in the wallet comes before that: returning coins to Core does not
 * add to it. */
export function resumeView(status: CoinJoinStatus | undefined, { lock, syncing, amount, exact = amount, masked }: ResumeInputs): ResumeView | null {
  if (!status || status.state !== "idle") return null;
  const u = status.unavailable;
  const b = status.balances;
  if (u?.kind === "watchOnly") return { kind: "watchOnly", short: CoinJoinText.watchOnly, reason: CoinJoinText.watchOnly };
  if (u?.kind === "disabled") return { kind: "settings", short: CoinJoinText.disabledTitle, reason: CoinJoinText.disabled };
  if (u?.kind === "insufficientFunds") return { kind: "tooLittle", short: t("coinjoin.resume.tooLittleShort"), reason: CoinJoinText.minimumBalance(exact(u.minDuffs)) };
  const heldOnly = b.heldReturnable > 0 && b.plainMixable === 0 && b.mixableUnfinished <= b.heldFromMixing;
  if (heldOnly) return { kind: "held", short: t("coinjoin.resume.heldShort"), reason: t("coinjoin.resume.held", { amount: masked ?? amount(b.heldReturnable) }) };
  if (lock === "locked") return { kind: "unlock", short: null, reason: t("coinjoin.resume.locked") };
  return { kind: "resume", short: null, reason: syncing ? t("coinjoin.resume.syncing") : null };
}

/** The lock state's line under the CoinJoin page's button (the design's "Lock and passphrase"). */
export const lockLine = (lock: LockStateName | undefined): string | null => (lock === "unlockedMixingOnly" ? CoinJoinText.mixingOnly : null);

// Mixing levels (D2): Android's `CoinJoinMode`, as engine rounds.

export type LevelId = "intermediate" | "advanced";

export interface Level {
  id: LevelId;
  title: string;
  rounds: number;
  time: string;
}

export const LEVELS: Level[] = [
  {
    id: "intermediate",
    get title() {
      return t("coinjoin.level.intermediate.title");
    },
    rounds: 4,
    get time() {
      return t("coinjoin.level.intermediate.time", { minutes: 30 });
    },
  },
  {
    id: "advanced",
    get title() {
      return t("coinjoin.level.advanced.title");
    },
    rounds: 8,
    get time() {
      return t("coinjoin.level.advanced.time");
    },
  },
];

/** The level `rounds` is, or `custom`. */
export const levelOf = (rounds: number): LevelId | "custom" => LEVELS.find((l) => l.rounds === rounds)?.id ?? "custom";

// Settings ▸ CoinJoin (D11).

/** The tab's number fields as typed. */
export interface SettingsForm {
  rounds: string;
  targetAmountDash: string;
  maxSessions: string;
  denomsGoal: string;
  denomsHardCap: string;
}

export type FormField = keyof SettingsForm;

export const formOf = (s: CoinJoinSettings): SettingsForm => ({
  rounds: String(s.rounds),
  targetAmountDash: String(s.targetAmountDash),
  maxSessions: String(s.maxSessions),
  denomsGoal: String(s.denomsGoal),
  denomsHardCap: String(s.denomsHardCap),
});

const fieldOutOfRangeText = (field: FormField, low: number, high: number): string => {
  const bounds = { min: low.toLocaleString("en-US"), max: high.toLocaleString("en-US") };
  switch (field) {
    case "rounds":
      return t("coinjoin.settingsCheck.rounds", bounds);
    case "targetAmountDash":
      return t("coinjoin.settingsCheck.targetAmountDash", bounds);
    case "maxSessions":
      return t("coinjoin.settingsCheck.maxSessions", bounds);
    case "denomsGoal":
      return t("coinjoin.settingsCheck.denomsGoal", bounds);
    case "denomsHardCap":
      return t("coinjoin.settingsCheck.denomsHardCap", bounds);
  }
};

/** The form as settings over `current`, checked against the engine's ranges; else the first
 * field that is wrong and why. */
export function checkSettings(
  form: SettingsForm,
  current: CoinJoinSettings,
  limits: CoinJoinLimits,
): { ok: CoinJoinSettings } | { field: FormField; text: string } {
  const ranges: Record<FormField, [number, number]> = {
    rounds: [limits.minRounds, limits.maxRounds],
    targetAmountDash: [limits.minAmountDash, limits.maxAmountDash],
    maxSessions: [limits.minSessions, limits.maxSessions],
    denomsGoal: [limits.minDenoms, limits.maxDenoms],
    denomsHardCap: [limits.minDenoms, limits.maxDenoms],
  };
  const values = {} as Record<FormField, number>;
  for (const field of Object.keys(ranges) as FormField[]) {
    // Commas only as thousands separators ("2,500"; not "2,5,00").
    const typed = form[field].trim();
    const text = /^\d{1,3}(,\d{3})+$/.test(typed) ? typed.replaceAll(",", "") : typed;
    const [min, max] = ranges[field];
    const n = /^\d+$/.test(text) ? Number(text) : NaN;
    if (!Number.isSafeInteger(n) || n < min || n > max)
      return { field, text: fieldOutOfRangeText(field, min, max) };
    values[field] = n;
  }
  if (values.denomsGoal > values.denomsHardCap) return { field: "denomsGoal", text: t("coinjoin.settingsCheck.denomsGoalAboveMax") };
  return { ok: { ...current, ...values } };
}
