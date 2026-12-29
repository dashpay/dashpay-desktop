// Transfers a restore found (engine `unfinished_transfers` / `finish_transfer`): Core → Shielded and
// "Add from Dash wallet" locks a wallet restore read back from the chain, which Platform is not known
// to have applied. They are pending on their balance row.
// A balance sheet's view and Home's attention line (which copy and actions, if any), the Details rows, and the model that
// finishes them: one lock under a one-duff grant, or all of them with Repair's "Finish transfers".
// Only a proved apply finishes a lock; "checking" means it may already be in the balance.

import { isAppError, type Backend } from "../api/backend";
import type { AppError, LockFinish, LockKind, RecoverQuote, UnfinishedLock, UnfinishedState, UnfinishedTransfers } from "../api/generated/types";
import { creditsToDuffs } from "../api/pending";
import { REG_COPY } from "../dashpay/registration";
import { platformOp } from "../dashpay/topup";
import { finishGrant } from "../dashpay/wizard";
import { messageTable, t } from "../i18n";
import { en } from "../i18n/en";
import { Model } from "../onboarding/model";
import { onMoveSettledNotify } from "../platform/move";
import type { StepSummary } from "../components/stepSummary";
import { GrantModel, namedElsewhere, PAYMENT_PROMPT } from "../tools/grant";
import { Preparing } from "../transfer/preparing";

export type RecoveryApi = Pick<
  Backend,
  | "finishTransfer"
  | "finishAssetLocks"
  | "recoverTransferQuote"
  | "recoverTransfer"
  | "registrationQuote"
  | "authorize"
  | "revokeGrant"
  | "lockStatus"
  | "paymentAuthentication"
  | "unlock"
  | "unlockMixingOnly"
>;

export const RECOVERY_COPY = {
  get running() {
    return t("onboarding.unfinished.running");
  },
  /** Restored transfers whose check with the network got no answer: Check again is their way out. */
  unchecked: (n: number) => t("onboarding.unfinished.uncheckedLine", { count: n }),
  get finish() {
    return t("onboarding.unfinished.finish");
  },
  get finishAll() {
    return t("onboarding.unfinished.finishAll");
  },
  get checkAgain() {
    return t("onboarding.unfinished.checkAgain");
  },
  get details() {
    return t("onboarding.unfinished.details");
  },
  get retry() {
    return t("onboarding.unfinished.retry");
  },
  get dismiss() {
    return t("onboarding.unfinished.dismiss");
  },
  get recover() {
    return t("onboarding.unfinished.recover");
  },
  /** What is left on transfers to Shielded that Platform refused. */
  leftOne: (amount: string) => t("onboarding.unfinished.leftOne", { amount }),
  leftSeveral: (n: number, total: string) => t("onboarding.unfinished.leftSeveral", { count: n, total }),
  recoverConfirm: {
    get title() {
      return t("onboarding.unfinished.recoverConfirm.title");
    },
    body: (amount: string) => t("onboarding.unfinished.recoverConfirm.body", { amount }),
    get confirm() {
      return t("onboarding.unfinished.recoverConfirm.confirm");
    },
    get cancel() {
      return t("onboarding.unfinished.recoverConfirm.cancel");
    },
  },
  sheet: {
    get title() {
      return t("onboarding.unfinished.sheet.pendingTitle");
    },
    get introRecover() {
      return t("onboarding.unfinished.sheet.introRecover");
    },
    get introRecoverOff() {
      return t("onboarding.unfinished.sheet.introRecoverOff");
    },
    get footerRecover() {
      return t("onboarding.unfinished.sheet.footerRecover");
    },
    get close() {
      return t("onboarding.unfinished.sheet.close");
    },
    recoverTooSmall: (amount: string) => t("onboarding.unfinished.sheet.recoverTooSmall", { amount }),
    get recoverChecking() {
      return t("onboarding.unfinished.sheet.recoverChecking");
    },
    get recoverOff() {
      return t("onboarding.unfinished.sheet.recoverOff");
    },
    get testNetworksOnly() {
      return t("onboarding.unfinished.sheet.testNetworksOnly");
    },
    get recoverBelowFee() { return t("onboarding.unfinished.sheet.recoverBelowFee"); },
    get recoverFinished() { return t("onboarding.unfinished.sheet.recoverFinished"); },
    get recoverFailed() {
      return t("onboarding.unfinished.sheet.recoverFailed");
    },
    kind: messageTable("onboarding.unfinished.sheet.kind", Object.keys(en.onboarding.unfinished.sheet.kind satisfies Record<LockKind, string>) as LockKind[]),
    state: messageTable("onboarding.unfinished.sheet.state", Object.keys(en.onboarding.unfinished.sheet.state satisfies Record<UnfinishedState, string>) as UnfinishedState[]),
    done: {
      applied: (kind: LockKind = "shielded") => (kind === "platformAddress" ? t("onboarding.unfinished.sheet.done.appliedPlatformAddress") : t("onboarding.unfinished.sheet.done.appliedShielded")),
      get checking() {
        return t("onboarding.unfinished.sheet.done.checking");
      },
      get proofWaiting() {
        return t("onboarding.unfinished.sheet.done.proofWaiting");
      },
      get reportedUsed() {
        return t("onboarding.unfinished.sheet.done.reportedUsed");
      },
    },
  },
} as const;

export type CardAction = "finish" | "finishAll" | "checkAgain" | "recover" | "details" | "retry" | "dismiss";

type Action =
  | { kind: "finish"; lock: UnfinishedLock }
  | { kind: "all" }
  | { kind: "check"; locks: UnfinishedLock[] }
  | ({ kind: "recover" } & RecoverAsk);

/** A recover asked for: the lock and the credits Platform's proved state showed left just now. */
export interface RecoverAsk {
  lock: UnfinishedLock;
  credits: string;
}

/** What a recover of a lock came to, when it moved nothing: too small to move, or it failed. */
export type RecoverNote = { kind: "tooSmall"; credits: string } | { kind: "belowFee" } | { kind: "failed" } | { kind: "checking" } | { kind: "off" };

/** The engine's refusal of a recover on mainnet (`unfinished_remainder::FEATURE`). */
const FEATURE_OFF = "platform.feature_off";

/** A recover note as the card and the sheet say it. */
export function recoverNoteText(note: RecoverNote, duffs: (d: number) => string, mainnet = true): string {
  switch (note.kind) {
    case "tooSmall":
      return RECOVERY_COPY.sheet.recoverTooSmall(duffs(creditsToDuffs(note.credits)));
    case "belowFee":
      return RECOVERY_COPY.sheet.recoverBelowFee;
    case "checking":
      return RECOVERY_COPY.sheet.recoverChecking;
    case "off":
      return mainnet ? RECOVERY_COPY.sheet.recoverOff : t("settings.experimental.disabledInSettings");
    case "failed":
      return RECOVERY_COPY.sheet.recoverFailed;
  }
}

function refusalNote(error: string): RecoverNote {
  if (error === FEATURE_OFF) return { kind: "off" };
  if (error === "credits.below_minimum") return { kind: "belowFee" };
  return { kind: "failed" };
}

/** A transfer to Shielded Platform proved partly used: listed whatever its origin (this device's own
 * refused shield is no pending shield), and only ever recovered. */
const partlyUsed = (l: UnfinishedLock): l is UnfinishedLock & { remainingCredits: string } => l.remainingCredits !== null;

export type RecoveryState =
  | { kind: "idle" }
  | { kind: "running" }
  | { kind: "failed"; error: unknown; retry: Action }
  /** `recover`: a recover's note, which Home's Recover line says in place of its own. */
  | { kind: "done"; text: string; recover?: boolean };

/** What happened to one lock in this session. */
export type RowResult = LockFinish;

export const lockKey = (l: Pick<UnfinishedLock, "kind" | "txid" | "vout">) => `${l.kind}:${l.txid}:${l.vout}`;

export const restoredOf = (data: UnfinishedTransfers | null | undefined): UnfinishedLock[] => data?.locks.filter((l) => l.origin === "restored" || partlyUsed(l)) ?? [];

/** `data` without the locks the card already shows as this install's pending shields. */
export function withoutPendingShields(data: UnfinishedTransfers | null | undefined, pending: readonly { txid: string }[] | null | undefined): UnfinishedTransfers | null | undefined {
  if (!data || !pending || pending.length === 0) return data;
  return { ...data, locks: data.locks.filter((l) => !pending.some((p) => p.txid === l.txid)) };
}

/** A failed finish whose locks have all left the list has nothing to retry. */
export function failureStale(state: RecoveryState, data: UnfinishedTransfers | null | undefined): boolean {
  if (state.kind !== "failed" || !data) return false;
  const locks = state.retry.kind === "finish" ? [state.retry.lock] : state.retry.kind === "check" ? state.retry.locks : null;
  return locks !== null && !locks.some((l) => data.locks.some((x) => lockKey(x) === lockKey(l)));
}

/** A restore's transfers on their way, pending on their balance row: ready to finish, waiting for
 * the network, or still being checked in the background. One whose check got no answer, and a refused
 * one, ask for attention instead (`attentionView`). */
export function restoredPending(data: UnfinishedTransfers | null | undefined): UnfinishedLock[] {
  if (!data?.complete) return [];
  return restoredOf(data).filter((l) => !partlyUsed(l) && (l.state === "ready" || l.state === "confirming" || (l.state === "checking" && data.checking)));
}

/** The balance a lock's transfer goes to. */
export const lockPool = (kind: LockKind): "shielded" | "platform" => (kind === "platformAddress" ? "platform" : "shielded");

export interface PendingView {
  /** The restored locks to this pool. */
  locks: UnfinishedLock[];
  /** Those the network gave no answer for: Check again reads them. */
  unanswered: UnfinishedLock[];
  /** A line under them: Finishing…, a result, or a refusal. */
  line: { text: string; problem: boolean } | null;
  actions: CardAction[];
  /** The lock "Finish" is for. */
  lock: UnfinishedLock | null;
}

/** A balance's sheet: the restore's transfers to `pool` (on their way, and those the network gave no
 * answer for), with Finish for one that is ready (Finish all for several), Check again for unanswered
 * ones, Details where several are, and the model's state. `null` when there is nothing to say. */
export function pendingView(
  data: UnfinishedTransfers | null | undefined,
  state: RecoveryState,
  pool: "shielded" | "platform",
  errorText: (e: unknown) => string,
): PendingView | null {
  const all = (data?.complete ? restoredOf(data) : []).filter((l) => lockPool(l.kind) === pool);
  const locks = all.filter((l) => !partlyUsed(l) && (l.state === "ready" || l.state === "confirming" || l.state === "checking"));
  const ready = locks.filter((l) => l.state === "ready");
  const unanswered = data?.checking ? [] : locks.filter((l) => l.state === "checking");
  const line =
    state.kind === "running"
      ? { text: RECOVERY_COPY.running, problem: false }
      : state.kind === "failed" && !failureStale(state, data)
        ? { text: errorText(state.error), problem: true }
        : state.kind === "done"
          ? { text: state.text, problem: false }
          : null;
  // Details lists every restored row of this balance, refused ones too.
  const details: CardAction[] = all.length > 1 ? ["details"] : [];
  if (locks.length === 0 && line === null && details.length === 0) return null;
  const actions: CardAction[] =
    state.kind === "running" ? [] : state.kind === "failed" && line ? ["retry", "dismiss"] : ready.length === 1 ? ["finish", ...details] : ready.length > 1 ? ["finishAll", "details"] : unanswered.length > 0 ? ["checkAgain", ...details] : details;
  if (state.kind === "done") actions.push("dismiss");
  return { locks, unanswered, line, actions, lock: ready.length === 1 ? ready[0] : null };
}

export interface AttentionView {
  kind: "failed" | "checking" | "recoverable";
  text: string;
  action: CardAction;
  /** The lock "Recover" is for. */
  lock: UnfinishedLock | null;
}

/** Home's one line for a restore's transfers that need the user: a finish that failed (Retry), checks
 * the network gave no answer for (Check again), a refused transfer with something left (Recover, or
 * Details where several are, or on mainnet where this version does not recover). `null` for none. */
export function attentionView(
  data: UnfinishedTransfers | null | undefined,
  state: RecoveryState,
  duffs: (d: number) => string,
  errorText: (e: unknown) => string,
  mainnet = false,
): AttentionView | null {
  if (state.kind === "failed" && !failureStale(state, data)) return { kind: "failed", text: errorText(state.error), action: "retry", lock: null };
  const restored = data?.complete ? restoredOf(data) : [];
  const checking = restored.filter((l) => !partlyUsed(l) && l.state === "checking");
  if (checking.length > 0 && !data?.checking) return { kind: "checking", text: RECOVERY_COPY.unchecked(checking.length), action: "checkAgain", lock: null };
  const recoverable = restored.filter(partlyUsed).filter((l) => l.state === "recoverable");
  if (recoverable.length === 0) return null;
  const total = duffs(creditsToDuffs(String(recoverable.reduce((n, l) => n + BigInt(l.remainingCredits), 0n))));
  // A recover that moved nothing says why in place of the line, its Recover kept.
  const text = state.kind === "done" && state.recover ? state.text : recoverable.length === 1 ? RECOVERY_COPY.leftOne(total) : RECOVERY_COPY.leftSeveral(recoverable.length, total);
  // Off on mainnet in this version: no Recover anywhere.
  const one = recoverable.length === 1 && !mainnet;
  return { kind: "recoverable", text, action: one ? "recover" : "details", lock: one ? recoverable[0] : null };
}

/** The sheet's lines for refused transfers to Shielded (what Platform charged, what Recover costs); a
 * transfer on its way needs none. On mainnet no recover footer. */
export interface SheetLine {
  kind: "recover";
  text: string;
}

export function sheetCopy(locks: readonly UnfinishedLock[], off: boolean, mainnet = true): { intros: SheetLine[]; footers: SheetLine[] } {
  const refused = locks.filter(partlyUsed);
  const intros: SheetLine[] = [];
  const footers: SheetLine[] = [];
  if (refused.length > 0) {
    intros.push({
      kind: "recover",
      text: off ? (mainnet ? RECOVERY_COPY.sheet.introRecoverOff : t("settings.experimental.disabledInSettings")) : RECOVERY_COPY.sheet.introRecover,
    });
    if (!off) footers.push({ kind: "recover", text: RECOVERY_COPY.sheet.footerRecover });
  }
  return { intros, footers };
}

/** The sheet's rows: the restored locks, and the ones this session applied or Platform reported already
 * added (they have left the list). */
export function sheetRows(data: UnfinishedTransfers | null | undefined, results: ReadonlyMap<string, { lock: UnfinishedLock; result: RowResult }>) {
  const rows = restoredOf(data).map((lock) => ({ lock, result: results.get(lockKey(lock))?.result ?? null }));
  const gone = [...results.values()].filter((r) => (r.result.kind === "applied" || r.result.kind === "reportedUsed") && !rows.some((x) => lockKey(x.lock) === lockKey(r.lock)));
  return [...rows, ...gone.map((r) => ({ lock: r.lock, result: r.result as RowResult | null }))];
}

/** A row's done line; `kind` is the lock's. */
export function resultText(r: RowResult, errorText: (e: unknown) => string, kind: LockKind = "shielded"): string {
  switch (r.kind) {
    case "applied":
      return RECOVERY_COPY.sheet.done.applied(kind);
    case "checking":
      return RECOVERY_COPY.sheet.done.checking;
    case "reportedUsed":
      return RECOVERY_COPY.sheet.done.reportedUsed;
    case "proofWaiting":
      return RECOVERY_COPY.sheet.done.proofWaiting;
    case "notApplied":
      return errorText(engineError(r.error));
  }
}

/** A `notApplied` code as the error the app's error text reads. */
export function engineError(code: string): AppError {
  return { code, message: code, data: null } as unknown as AppError;
}

const settledListeners = new Set<() => void>();

/** Called whenever a finish that ran has ended (api/events.ts re-reads `["dashpay"]` from it, so the
 * list and the Shielded balance follow). Returns the unsubscribe. */
export function onRecoverySettled(f: () => void): () => void {
  settledListeners.add(f);
  return () => settledListeners.delete(f);
}

const notifySettled = () => {
  for (const f of settledListeners) queueMicrotask(f);
};

export class RecoveryModel extends Model {
  state: RecoveryState = { kind: "idle" };
  /** Per lock: what its last finish came to in this session (`recovered`: a recover's). */
  results = new Map<string, { lock: UnfinishedLock; result: RowResult; recovered?: boolean }>();
  /** Per lock: a recover that moved nothing. */
  notes = new Map<string, RecoverNote>();
  /** The recover waiting for the user's confirmation. */
  asking: RecoverAsk | null = null;
  #recoverMainnet = true;
  readonly grants: GrantModel;
  /** A Finish's call has been pending for a second. */
  readonly preparing = new Preparing(() => this.changed());
  /** What each request's PIN step says it approves, in the screen's words and amounts: one lock's
   * finish or recover at a time, so each step names what its own PIN approves. */
  describe:
    | ((ask: { kind: "finish"; lock: UnfinishedLock } | { kind: "recover"; lock: UnfinishedLock; credits: string } | { kind: "all"; cap: { maxDuffs: number; maxCredits: string } }) => StepSummary)
    | null = null;

  constructor(
    private readonly api: RecoveryApi,
    readonly walletId: string,
  ) {
    super();
    this.grants = new GrantModel(api);
    this.grants.prompt = PAYMENT_PROMPT;
    this.grants.subscribe(() => this.changed());
  }

  get running(): boolean {
    return this.state.kind === "running";
  }

  /** Finishes one ready lock. */
  finish(lock: UnfinishedLock): Promise<void> {
    return this.#run({ kind: "finish", lock });
  }

  /** Repair's "Finish transfers": every unfinished transfer, registrations' and locks'. */
  finishAll(): Promise<void> {
    return this.#run({ kind: "all" });
  }

  /** Reads each lock again, one after the other. */
  checkAgain(locks: UnfinishedLock[]): Promise<void> {
    return this.#run({ kind: "check", locks });
  }

  retry(): Promise<void> {
    return this.state.kind === "failed" ? this.#run(this.state.retry) : Promise.resolve();
  }

  /** Reads what is left on a partly used lock from Platform's proved state now; enough to move asks
   * the user to confirm (`asking`). `duffs` formats an amount for the card's line. */
  async askRecover(lock: UnfinishedLock, duffs: (d: number) => string, mainnet = true): Promise<void> {
    if (this.running) return;
    this.#recoverMainnet = mainnet;
    const key = lockKey(lock);
    this.notes.delete(key);
    this.#set({ kind: "running" });
    let quote: RecoverQuote | null = null;
    try {
      quote = await this.api.recoverTransferQuote(this.walletId, lock.txid, lock.vout);
    } catch {
      quote = null;
    }
    if (quote?.kind === "ready") {
      this.asking = { lock, credits: quote.credits };
      return this.#set({ kind: "idle" });
    }
    if (quote?.kind === "finished") {
      notifySettled();
      return this.#set({ kind: "done", text: RECOVERY_COPY.sheet.recoverFinished, recover: true });
    }
    const note: RecoverNote = quote?.kind === "tooSmall" ? { kind: "tooSmall", credits: quote.credits } : quote?.kind === "notApplied" ? refusalNote(quote.error) : { kind: "failed" };
    this.notes.set(key, note);
    // The quote may have changed what is listed (a fresh too-small value).
    if (note.kind === "tooSmall") notifySettled();
    this.#set({ kind: "done", text: recoverNoteText(note, duffs, mainnet), recover: true });
  }

  /** The user confirmed: the recover runs under a grant of exactly the quoted credits. */
  confirmRecover(): Promise<void> {
    const ask = this.asking;
    this.asking = null;
    return ask ? this.#run({ kind: "recover", lock: ask.lock, credits: ask.credits }) : Promise.resolve();
  }

  cancelRecover() {
    this.asking = null;
    this.changed();
  }

  /** Drops a failure whose locks are no longer listed. */
  settle(data: UnfinishedTransfers | null | undefined) {
    if (failureStale(this.state, data)) this.#set({ kind: "idle" });
  }

  dismiss() {
    if (this.state.kind === "done" || this.state.kind === "failed") this.#set({ kind: "idle" });
  }

  async #run(action: Action) {
    if (this.running) return;
    const since = this.grants.epoch;
    this.#set({ kind: "running" });
    let ran = false;
    let platform = false;
    try {
      const next = await this.#do(action, since, () => (ran = true), () => (platform = true));
      this.preparing.stop();
      this.#set(next);
    } catch (e) {
      this.preparing.stop();
      this.#set({ kind: "failed", error: e, retry: action });
    } finally {
      if (ran) notifySettled();
      if (ran && platform) onMoveSettledNotify();
    }
  }

  async #do(action: Action, since: number, started: () => void, touchedPlatform: () => void): Promise<RecoveryState> {
    if (action.kind === "all") {
      const caps = await finishGrant(this.api, this.walletId);
      const said = this.describe?.({ kind: "all", cap: caps });
      const report = await this.grants.withGrant(
        { kind: "platformOp", maxDuffs: caps.maxDuffs, maxCredits: caps.maxCredits },
        this.walletId,
        (grant) => (started(), this.preparing.start(), this.api.finishAssetLocks(this.walletId, grant.id)),
        since,
        undefined,
        said ? namedElsewhere(said) : undefined,
      );
      if (report?.value.byKind.some((k) => k.kind === "platformAddress")) touchedPlatform();
      return report ? { kind: "done", text: REG_COPY.finished(report.value) } : { kind: "idle" };
    }
    if (action.kind === "recover") return this.#recover(action, since, started, touchedPlatform);
    const locks = action.kind === "finish" ? [action.lock] : action.locks;
    for (const lock of locks) {
      if (lock.kind === "platformAddress") touchedPlatform();
      const said = this.describe?.({ kind: "finish", lock });
      const got = await this.grants.withGrant(
        lock.recoveryPlan ? { kind: "shieldPayment", maxDuffs: 1, plan: lock.recoveryPlan } : platformOp({ maxDuffs: 1, maxCredits: "0" }),
        this.walletId,
        (grant) => (started(), this.preparing.start(), this.api.finishTransfer(this.walletId, lock.kind, lock.txid, lock.vout, grant.id)),
        since,
        undefined,
        said ? namedElsewhere(said) : undefined,
      );
      this.preparing.stop();
      if (!got) return { kind: "idle" };
      this.results.set(lockKey(lock), { lock, result: got.value });
      if (got.value.kind === "notApplied") return { kind: "failed", error: engineError(got.value.error), retry: action };
    }
    // An applied lock leaves the list: the balance says it, no line does.
    const only = locks.length === 1 ? this.results.get(lockKey(locks[0]))?.result : undefined;
    return only?.kind === "reportedUsed" ? { kind: "done", text: RECOVERY_COPY.sheet.done.reportedUsed } : { kind: "idle" };
  }

  async #recover({ lock, credits }: RecoverAsk, since: number, started: () => void, touchedPlatform: () => void): Promise<RecoveryState> {
    const key = lockKey(lock);
    try {
      const said = this.describe?.({ kind: "recover", lock, credits });
      const got = await this.grants.withGrant(
        platformOp({ maxDuffs: 1, maxCredits: credits }),
        this.walletId,
        (grant) => (started(), touchedPlatform(), this.api.recoverTransfer(this.walletId, lock.txid, lock.vout, grant.id)),
        since,
        undefined,
        said ? namedElsewhere(said) : undefined,
      );
      if (!got) return { kind: "idle" };
      if (got.value.kind === "applied" || got.value.kind === "reportedUsed") {
        this.results.set(key, { lock, result: got.value, recovered: true });
        return { kind: "idle" };
      }
      // Checking may have gone through; a refusal before the signature did not.
      const note: RecoverNote = got.value.kind === "notApplied" ? refusalNote(got.value.error) : { kind: "checking" };
      this.notes.set(key, note);
      return { kind: "done", text: recoverNoteText(note, String, this.#recoverMainnet), recover: true };
    } catch (error) {
      const note: RecoverNote = isAppError(error) ? refusalNote(error.code) : { kind: "failed" };
      this.notes.set(key, note);
      return { kind: "done", text: recoverNoteText(note, String, this.#recoverMainnet), recover: true };
    }
  }

  #set(state: RecoveryState) {
    this.state = state;
    this.changed();
  }
}

const models = new Map<string, RecoveryModel>();

/** The wallet's model, created on first use and kept while the app runs. */
export function recoveryFor(api: RecoveryApi, walletId: string): RecoveryModel {
  let m = models.get(walletId);
  if (!m) {
    m = new RecoveryModel(api, walletId);
    models.set(walletId, m);
  }
  return m;
}

/** Tests: forget every model (a fresh app). */
export function resetRecovery() {
  models.clear();
}
