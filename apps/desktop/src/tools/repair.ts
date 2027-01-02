// Tools ▸ Repair (QT-117, QT-148, IOS-034, IOS-113, E0-04 C9): the Swift `RepairViewModel`,
// ported. Rescan from the wallet's birth, genesis or a height with progress and Cancel (U-05 D10);
// reset chain data, which asks first and stops and restarts sync around it (D11); remove
// unconfirmed transactions; the birth height; self-payments for stuck registration and top-up
// funding (D12, DP1-10 D16); returning a stuck Shielded move’s coins after showing the fee;
// and Finish transfers (DP1-09 D10).

import { errorMessage } from "../api/errorText";
import { hasCode, isAppError, type Backend } from "../api/backend";
import { resetSyncProgress } from "../api/syncDisplay";
import type { NetworkInfo, RegistrationStatus, RescanStart, RescanStatus, ShieldRepairBlocked, StuckFundingRefusalName, StuckShieldFunding, StuckTopUpFunding } from "../api/generated/types";
import { messageTable, t } from "../i18n";
import { birthHeightFor, checkpointTime, SAFETY_MARGIN_SECS } from "../onboarding/birthHeight";
import { askDownload, type DownloadApi } from "../app/downloadAnswer";
import { failureText, Model } from "../onboarding/model";
import { isPreparing } from "../dashpay/profile";
import { REG_COPY } from "../dashpay/registration";
import { forgetTopUp } from "../dashpay/topup";
import { recordUnreadableText, unreadableWallet } from "../history/recordUnreadable";
import { finishGrant } from "../dashpay/wizard";
import { nothingReviewed, type GrantModel } from "./grant";

export const RepairText = {
  get resetChainData() {
    return t("tools.repair.resetChainData");
  },
  get resetChainDataQuestion() {
    return t("tools.repair.resetChainDataQuestion");
  },
  get resetChainDataButton() {
    return t("tools.repair.resetChainDataButton");
  },
  get resetAction() {
    return t("tools.repair.resetAction");
  },
  get dropUnconfirmed() {
    return t("tools.repair.dropUnconfirmed");
  },
  get dropUnconfirmedQuestion() {
    return t("tools.repair.dropUnconfirmedQuestion");
  },
  dropped: (n: number) => t("tools.repair.dropped", { count: n }),
  get rescanUnavailable() {
    return t("tools.repair.rescanUnavailable");
  },
  progress: (current: number, target: number) => t("tools.repair.progress", { current: String(current), target: String(target) }),
  get birthHeightInvalid() {
    return t("tools.repair.birthHeightInvalid");
  },
  birthHeightSaved: (h: number) => t("tools.repair.birthHeightSaved", { height: String(h) }),
  get resetWaits() {
    return t("tools.repair.resetWaits");
  },
  get resetDone() {
    return t("tools.repair.resetDone");
  },
  get resolveStuck() {
    return t("tools.repair.resolveStuck");
  },
  /** An orphan funding step's line: its registration's row, and so its username, is gone. */
  get unnamedRegistration() {
    return t("tools.repair.unnamedRegistration");
  },
  get stuckUnreadable() {
    return t("tools.repair.stuckUnreadable");
  },
  get stuckTopUpsUnreadable() {
    return t("tools.repair.stuckTopUpsUnreadable");
  },
  get resolveStuckQuestion() {
    return t("tools.repair.resolveStuckQuestion");
  },
  resolved: (txid: string) => t("tools.repair.resolved", { txid }),
  /** A stuck top-up's line (DP1-10 D16): whose credits it tops up. */
  topUp: (name: string | null) => (name ? t("tools.repair.topUpNamed", { username: `@${name}` }) : t("tools.repair.topUpUnnamed")),
  get resolveStuckTopUpQuestion() {
    return t("tools.repair.resolveStuckTopUpQuestion");
  },
  get continue() {
    return t("tools.grant.continue");
  },
  /** The move's own payment was stopped: when its coins come back, and what is left to do should it go through. */
  stopped: (toSomeone: boolean) => t(toSomeone ? "tools.repair.stuckFunding.abandonedPayment" : "tools.repair.stuckFunding.abandonedRetryLater"),
  get shieldPayment() {
    return t("tools.repair.shieldPayment");
  },
  resolvedTopUp: (txid: string) => t("tools.repair.resolvedTopUp", { txid }),
  /** A stuck "Add from Dash wallet"'s line. */
  get fund() {
    return t("tools.repair.fund");
  },
  /** A stuck move into Shielded's line: what happened, and what Repair does about it. */
  shield: (mixed: boolean) => (mixed ? t("tools.repair.shieldMixed") : t("tools.repair.shieldMain")),
  /** What Repair's payment for it spends: a move of mixed coins sends back only those coins, to the
   * main balance; a shield sends back as many of its own coins as it takes. */
  shieldRepair: (mixed: boolean, coins: number, total: string, fee: string, spendsOff = false) =>
    t(
      spendsOff
        ? mixed
          ? "tools.repair.shieldRepairMixedSpendsOff"
          : "tools.repair.shieldRepairMainSpendsOff"
        : mixed
          ? "tools.repair.shieldRepairMixed"
          : "tools.repair.shieldRepairMain",
      { count: coins, total, fee },
    ),
  resolveStuckShieldQuestion: (mixed: boolean, coins: number, total: string, fee: string) =>
    t(mixed ? "tools.repair.resolveStuckShieldMixed" : "tools.repair.resolveStuckShieldMain", { count: coins, total, fee }),
  /** `spendsOff`: this build cannot send from Shielded, so it names no move into Shielded. */
  resolvedShield: (txid: string, spendsOff = false) => t(spendsOff ? "tools.repair.resolvedShieldSpendsOff" : "tools.repair.resolvedShield", { txid }),
  stuckShieldsHint: (spendsOff = false) => t(spendsOff ? "tools.repair.stuckShieldsHintSpendsOff" : "tools.repair.stuckShieldsHint"),
  get stuckShieldsUnreadable() {
    return t("tools.repair.stuckShieldsUnreadable");
  },
};

const SHIELD_BLOCKED = messageTable("tools.repair.shieldBlockedReason", [
  "notReady",
  "spendUnsettled",
  "spendAbandonable",
  "ownLockUnfinalized",
  "ownLockUnconfirmed",
  "coinsChecked",
  "lockInputsSpent",
  "coinsUncounted",
  "unattributedLock",
  "noKnownLock",
  "coinsHeld",
  "mixing",
  "noCoins",
  "otherReason",
]);

/** Why Repair cannot settle a move into Shielded now. A reason that can clear by itself says so; one
 * that cannot says that new moves into Shielded stay paused, unless this build cannot send from
 * Shielded (`spendsOff`), where they are off anyway. */
export function shieldBlockedText(b: ShieldRepairBlocked, spendsOff = false): string {
  const why = b.reason === "other" ? SHIELD_BLOCKED.otherReason : SHIELD_BLOCKED[b.reason];
  const permanent = spendsOff ? "tools.repair.shieldBlockedPermanentSpendsOff" : "tools.repair.shieldBlockedPermanent";
  return t(b.retryLater ? "tools.repair.shieldBlockedRetry" : permanent, { why });
}

/** Copy for the engine's Repair refusals (the Swift `L10n.M2Errors`); `what` is the action refused,
 * when it changes the copy. */
export function repairErrorText(e: unknown, what?: Confirmation): string {
  if (!isAppError(e)) return failureText(e);
  if (what === "dropUnconfirmed" && e.code === "rescan_in_progress") return t("tools.repair.removeUnconfirmed.catchingUp");
  switch (e.code) {
    case "spv_running":
      return t("tools.repair.errors.spvRunning");
    case "spv_not_running":
      return t("tools.repair.errors.spvNotRunning");
    case "rescan_in_progress":
      return RepairText.rescanUnavailable;
    case "height_out_of_range":
      return t("tools.repair.errors.heightOutOfRange");
    case "no_peers":
      return t("tools.repair.errors.noPeers");
    case "not_implemented":
      return t("tools.repair.errors.notImplemented");
    case "coinjoin.inputs_held":
      return t("tools.repair.errors.inputsHeld");
    case "app.network_busy":
      return e.data?.kind === "networkBusy" && e.data.mixing ? t("settings.updates.busy.mixing") : failureText(e);
    case "stuck_funding":
      return e.data?.kind === "stuckFunding" ? stuckFundingText(e.data.refusal, e.data.retryLater) : errorMessage(e);
    default:
      return failureText(e);
  }
}

/** Why Repair refused to send coins to this wallet (E0-04 §6.5). */
export function stuckFundingText(r: StuckFundingRefusalName, retryLater: boolean): string {
  if (r.kind === "lockAbandoned") return t("tools.repair.stuckFunding.abandonedRetryLater");
  if (r.kind === "lockCoinsUncounted") return t("tools.repair.stuckRefusal.lockCoinsUncounted");
  if (r.kind === "spendUnsettled") return t("tools.repair.stuckRefusal.spendUnsettled", { txid: r.txid });
  if (r.kind === "spendAbandonable") return t("tools.repair.stuckRefusal.spendAbandonable", { txid: r.txid });
  const text = ((): string => {
    switch (r.kind) {
      case "rowsUnknown":
        return t("tools.repair.stuckRefusal.rowsUnknown");
      case "notStuck":
        return t("tools.repair.stuckRefusal.notStuck");
      case "noMarker":
        return t("tools.repair.stuckRefusal.noMarker");
      case "callRunning":
        return t("tools.repair.stuckRefusal.callRunning");
      case "journalUnavailable":
        return t("tools.repair.stuckRefusal.journalUnavailable");
      case "lockInputsSpent":
        return t("tools.repair.stuckRefusal.lockInputsSpent", { txid: r.txid });
      case "missesSignedLock":
        return t("tools.repair.stuckRefusal.missesSignedLock", { txid: r.txid });
      case "unattributedLock":
        return t("tools.repair.stuckRefusal.unattributedLock", { txid: r.txid });
      case "noKnownLock":
        return t("tools.repair.stuckRefusal.noKnownLock");
    }
  })();
  return retryLater ? t("tools.repair.stuckRefusal.retryLater", { text }) : text;
}

/** A block height as typed: a whole number that fits a `u32`, else `null`. */
export function parseHeight(text: string): number | null {
  const t = text.trim();
  return /^\d+$/.test(t) && Number(t) <= 0xffff_ffff ? Number(t) : null;
}

/** Seconds per block on Dash's networks, for reading a date off the tip. */
const BLOCK_SECS = 150;

/** The tip as the sync reports it: its height and its block's time (Unix seconds). */
export type TipClock = { height: number | null; time: number | null };

/** A date as a block to rescan from: the checkpoint at least a week before it (onboarding's
 * rule), and never later than the tip's own clock puts that week-early moment. Both estimates err
 * early, so the scan may read a little more than it needs and never misses a payment. */
export function heightForDate(date: Date, network: NetworkInfo["kind"], tip: TipClock): number {
  const checkpoint = birthHeightFor(date, network);
  if (tip.height === null || tip.time === null) return checkpoint;
  const back = Math.ceil((tip.time - (date.getTime() / 1000 - SAFETY_MARGIN_SECS)) / BLOCK_SECS);
  return Math.max(0, Math.min(checkpoint, tip.height - Math.max(0, back)));
}

/** When a block was mined, about: between the checkpoints around it, else counted back from the
 * tip at 2.5 minutes a block. */
export function dateForHeight(height: number, network: NetworkInfo["kind"], tip: TipClock): Date | null {
  if (tip.height !== null && height > tip.height) return null;
  const known = checkpointTime(height, network);
  if (known !== null) return new Date(known * 1000);
  if (tip.height === null || tip.time === null) return null;
  return new Date((tip.time - (tip.height - height) * BLOCK_SECS) * 1000);
}

/** A registration whose funding may or may not have gone out: Repair can settle it. */
export const isStuck = (r: RegistrationStatus) => r.waiting === "fundingUnknown";

const ORPHAN_STEP = /^registration\/[^/]+\/funding$/;

/** The funding step a registration's Repair names (`dispatchStatus`'s id). An orphan step (its
 * row gone) is reported with the step itself as its `draft` (m4 §2.2), so it is taken as it is
 * (f1, Sol r1 P1). */
export const fundingStep = (r: RegistrationStatus) => (ORPHAN_STEP.test(r.draft) ? r.draft : `registration/${r.draft}/funding`);

/** Funding for a registration, top-up, or move into Shielded that Repair can settle. */
export type StuckTarget = RegistrationStatus | StuckTopUpFunding | StuckShieldFunding;

export const isTopUp = (t: StuckTarget): t is StuckTopUpFunding => "identityIndex" in t;

/** A move into Shielded or to Platform: Repair prices both alike. */
export const isShield = (t: StuckTarget): t is StuckShieldFunding => "repair" in t;

/** Of those, an "Add from Dash wallet", whose copy names nothing of Shielded. */
export const isFund = (f: StuckShieldFunding): boolean => f.step.startsWith("paddr/");

/** Of those, a payment to someone's Shielded address: only its own Resume finishes it. */
export const isPayment = (f: StuckShieldFunding): boolean => f.step.startsWith("shield/pay-");

/** One whose own payment is recorded and in no block: Repair stops it first, which pays nothing, so it has no price. */
export const isStoppable = (f: StuckShieldFunding): boolean => !f.repair && f.blocked?.reason === "ownLockUnconfirmed";

/** The most a stop may pay: less than any payment's fee, so nothing goes out should the coins be back already. */
const STOP_CAP = 1;

/** A stuck top-up and the name of the identity it tops up (`null`: none known). */
export interface StuckTopUp {
  funding: StuckTopUpFunding;
  name: string | null;
}

export type ResyncApi = Pick<Backend, "resetChainData"> & DownloadApi;

/** "Reset chain data and resync" (D11), from Repair or Home's history-gap notice. The app stops the
 * sync for it and lets it go on after it, whatever the reset did and whether this page is still there. A phone may
 * ask first whether the download waits for Wi-Fi; `false`: that was closed, and nothing was reset. */
export function resetChainAndResync(api: ResyncApi): Promise<boolean> {
  let reset = resets.get(api);
  if (!reset) {
    reset = runReset(api).finally(() => resets.delete(api));
    resets.set(api, reset);
  }
  return reset;
}

/** The reset under way per backend: Home and Repair asking at once share it. */
const resets = new WeakMap<object, Promise<boolean>>();

async function runReset(api: ResyncApi): Promise<boolean> {
  const answer = await askDownload(api, { holds: true });
  if (answer === "closed") return false;
  await api.resetChainData(answer);
  return true;
}

/** A reset of `api`'s chain data runs: its own stop of sync is not a stopped sync to read for. */
export const resetUnderway = (api: object): boolean => resets.has(api);

export type Confirmation = "resetChainData" | "dropUnconfirmed" | "resolveStuck";

/** What runs; `step` is the stuck payment it is for, and `text` says so. */
type Working = { kind: "working"; step?: string; text?: string };

export type RepairState =
  | { kind: "idle" }
  | { kind: "confirming"; what: Confirmation; target?: StuckTarget }
  | Working
  /** `stopped`: a payment was stopped, nothing was sent. */
  | { kind: "done"; text: string; stopped?: true }
  | { kind: "failed"; text: string };

type Api = Pick<
  Backend,
  | "rescan"
  | "rescanProgress"
  | "cancelRescan"
  | "resetChainData"
  | "setBirthHeight"
  | "dropUnconfirmed"
  | "registrations"
  | "resolveStuckFunding"
  | "feePolicy"
  | "registrationQuote"
  | "finishAssetLocks"
  | "creditsStuckTopUpFundings"
  | "identities"
  | "stuckShieldFundings"
  | "listWallets"
> &
  DownloadApi &
  Partial<Pick<Backend, "historyGap" | "uiSettings">>;

/** A wallet's Repair of a stuck payment goes on when its page is left: what runs, or what came of it until a page showed it. */
interface Kept {
  working: Working & { step: string };
  answer: RepairState | null;
  page: RepairModel | null;
}
/** An answer nobody saw, and who hears once it is said. */
interface Unseen {
  kept: Kept;
  answer: RepairState;
  answered?: () => void;
}
const keptBy = new WeakMap<object, Map<string, Kept>>();

export class RepairModel extends Model {
  state: RepairState = { kind: "idle" };
  /** `null` while no rescan runs. */
  progress: RescanStatus | null = null;
  /** The wallet's registrations waiting on unknown funding. */
  stuck: RegistrationStatus[] = [];
  /** `registrations` failed (no Platform session, D12): the screen says so. */
  stuckUnreadable = false;
  /** The wallet's top-up fundings whose outcome is unknown (DP1-10 D16). */
  stuckTopUps: StuckTopUp[] = [];
  /** `stuck_top_up_fundings` failed while `registrations` read: the screen says so. */
  stuckTopUpsUnreadable = false;
  /** The wallet's moves into Shielded and to Platform whose funding is unknown, each with Repair's price. */
  stuckShields: StuckShieldFunding[] = [];
  /** `stuck_shield_fundings` failed: the screen says so. */
  stuckShieldsUnreadable = false;
  /** Which of the three lists the last read got. */
  #read = { registrations: false, topUps: false, shields: false };

  constructor(
    private readonly api: Api,
    readonly grants: GrantModel,
    readonly walletId: string,
    /** This build cannot send from Shielded (`shieldedSpendsOff`), read when a stuck move's outcome is said. */
    private readonly spendsOff: () => boolean = () => false,
    /** A wallet can have the same ID on two networks. */
    private readonly network = "",
  ) {
    super();
    if (!keptBy.has(api)) keptBy.set(api, new Map());
  }

  get #kept(): Map<string, Kept> {
    return keptBy.get(this.api)!;
  }

  get #key(): string {
    return `${this.network}:${this.walletId}`;
  }

  #left = false;
  /** What came of a stuck payment is said, until the page is left. */
  #told = false;
  /** Until this page can say it. */
  #waiting: Unseen | null = null;

  /** The page shows: it goes on with what runs for its wallet, or says what came of it meanwhile (`answered`). Returns
   * what its leaving does. */
  open(answered?: () => void): () => void {
    this.#left = false;
    const kept = this.#kept.get(this.#key);
    this.#waiting = kept?.answer ? { kept, answer: kept.answer, answered } : null;
    if (this.#waiting) void this.#tell(this.#waiting);
    else if (kept) {
      kept.page = this;
      this.#set(kept.working);
    }
    return () => {
      this.#left = true;
      this.#waiting = null;
      if (this.#told) this.#set({ kind: "idle" });
      const now = this.#kept.get(this.#key);
      if (now?.page === this) now.page = null;
    };
  }

  /** Says an answer nobody saw, unless its payment has gone on since: its row says how it stands then. What the page was
   * used for meanwhile stays, and the answer waits until the page is idle again or is opened the next time. */
  async #tell(waiting: Unseen) {
    const before = this.state;
    await this.#readStuck();
    if (this.#waiting !== waiting) return;
    const { kept, answer, answered } = waiting;
    const there = this.#kept.get(this.#key) === kept;
    // A page that began it itself still shows it: nothing else runs there.
    const used = this.state !== before || before.kind === "confirming" || (before.kind === "working" && before !== kept.working);
    if (there && used) return this.changed();
    this.#waiting = null;
    if (there) this.#kept.delete(this.#key);
    if (!there || !this.#holds(answer, kept.working.step)) return this.state === kept.working ? this.#set({ kind: "idle" }) : this.changed();
    this.#set(answer);
    this.#told = true;
    answered?.();
  }

  /** Whether `answer` still fits what is listed: a stop while its coins are being checked, a failure while the payment is
   * there. What was sent was sent. */
  #holds(answer: RepairState, step: string): boolean {
    const list = ORPHAN_STEP.test(step) ? "registrations" : step.startsWith("topup/") ? "topUps" : "shields";
    if (!this.#read[list]) return true;
    if (answer.kind === "done" && answer.stopped) return this.stuckShields.some((f) => f.step === step && f.blocked?.reason === "coinsChecked");
    return answer.kind !== "failed" || this.#lists(step);
  }

  get rescanning(): boolean {
    return this.progress !== null;
  }

  get busy(): boolean {
    return this.state.kind === "working" || this.grants.pending !== null;
  }

  /** "Rescanning… current / target"; `null` while idle or unknown. */
  get progressText(): string | null {
    const p = this.progress;
    return p && p.currentHeight !== null && p.targetHeight !== null ? RepairText.progress(p.currentHeight, p.targetHeight) : null;
  }

  /** 0…1 within the rescan; `null` when unknown. */
  get progressFraction(): number | null {
    const p = this.progress;
    if (!p || p.currentHeight === null || p.targetHeight === null || p.targetHeight <= p.fromHeight) return null;
    return Math.min(1, Math.max(0, p.currentHeight - p.fromHeight) / (p.targetHeight - p.fromHeight));
  }

  /** The rescan's progress (the screen polls it each second while one runs) and the stuck
   * registrations. */
  async refresh() {
    try {
      this.progress = await this.api.rescanProgress();
    } catch (e) {
      this.progress = null;
      if (!hasCode(e, "not_implemented")) this.#set({ kind: "failed", text: repairErrorText(e) });
    }
    // While one of them runs its row stays as it was pressed.
    if (this.state.kind === "working" && this.state.step !== undefined && this.#lists(this.state.step)) return this.changed();
    await this.#readStuck();
    this.changed();
  }

  async #readStuck() {
    try {
      this.stuck = (await this.api.registrations(this.walletId)).filter(isStuck);
      this.stuckUnreadable = false;
    } catch {
      // No Platform session (DashPay off, D12).
      this.stuck = [];
      this.stuckUnreadable = true;
    }
    const topUps = await this.#stuckTopUps();
    this.stuckTopUps = topUps ?? [];
    this.stuckTopUpsUnreadable = topUps === null && !this.stuckUnreadable;
    const shields = await this.api.stuckShieldFundings(this.walletId).catch(() => null);
    this.stuckShields = shields ?? [];
    this.stuckShieldsUnreadable = shields === null && !this.stuckUnreadable;
    this.#read = { registrations: !this.stuckUnreadable, topUps: topUps !== null, shields: shields !== null };
  }

  #lists(step: string): boolean {
    return this.stuck.some((r) => fundingStep(r) === step) || this.stuckTopUps.some((f) => f.funding.step === step) || this.stuckShields.some((f) => f.step === step);
  }

  /** The answer to a phone's question about a rescan. Blocks that are stored are only looked through again. One that
   * begins before them downloads all up to the tip, unless the filters are kept (Settings ▸ General): dash-spv
   * begins its filters anew then. The stored chain begins with the earliest wallet, or later (`historyGap`). */
  async #askRescan(from: RescanStart) {
    const [wallets, gap, settings] = await Promise.all([this.api.listWallets().catch(() => []), this.api.historyGap?.().catch(() => null), this.api.uiSettings?.().catch(() => null)]);
    const births = wallets.flatMap((w) => w.birthHeight ?? []);
    // `Infinity`: nobody can say, so it is asked.
    const earliest = Math.min(...births);
    const stored = gap?.startHeight ?? earliest;
    const height = from.kind === "genesis" ? 0 : from.kind === "height" ? from.height : births.length > 0 ? earliest : 0;
    return height >= stored ? null : askDownload(this.api, { height, stored: settings?.retainBlockFilters ? stored : undefined, holds: true });
  }

  async rescan(from: RescanStart) {
    if (this.busy) return;
    await this.#run(async () => {
      const answer = await this.#askRescan(from);
      if (answer === "closed") return { kind: "idle" };
      await this.api.rescan(from, answer);
      resetSyncProgress(this.api);
      return { kind: "idle" };
    });
  }

  /** `abortrescan`: stops and keeps what was found. */
  async cancelRescan() {
    try {
      await this.api.cancelRescan();
    } catch (e) {
      this.#set({ kind: "failed", text: repairErrorText(e) });
    }
    await this.refresh();
  }

  /** Each of these asks first (D11, D12); `target` is the stuck funding to resolve. A move into
   * Shielded's is asked only with Repair's price, so the question can show its fee, or to stop its own payment. */
  ask(what: Confirmation, target?: StuckTarget) {
    if (target && isShield(target) && !target.repair && !isStoppable(target)) return;
    if (!this.busy) this.#set({ kind: "confirming", what, target });
  }

  dismiss() {
    if (this.state.kind !== "working") this.#set({ kind: "idle" });
  }

  async confirm() {
    if (this.state.kind !== "confirming") return;
    const { what, target } = this.state;
    if (what === "resolveStuck") {
      this.#set({ kind: "idle" });
      return this.resolveStuck(target!);
    }
    await this.#run(async () => {
      if (what === "dropUnconfirmed") {
        const dropped = await this.api.dropUnconfirmed(this.walletId);
        if (dropped > 0) resetSyncProgress(this.api);
        return { kind: "done", text: RepairText.dropped(dropped) };
      }
      if (!(await resetChainAndResync(this.api))) return { kind: "idle" };
      const wait = await this.api.syncWait?.().catch(() => null);
      return { kind: "done", text: wait?.waits ? RepairText.resetWaits : RepairText.resetDone };
    }, what);
  }

  /** A rescan from a typed height: a whole number, else refused before any call (D10). */
  async rescanFrom(text: string) {
    const height = parseHeight(text);
    if (height === null) return this.#set({ kind: "failed", text: RepairText.birthHeightInvalid });
    await this.rescan({ kind: "height", height });
  }

  /** IOS-113: a lower height schedules a rescan from it. */
  async setBirthHeight(text: string) {
    const height = parseHeight(text);
    if (height === null) return this.#set({ kind: "failed", text: RepairText.birthHeightInvalid });
    const previous = this.progress?.startedAt;
    await this.#run(async () => {
      // Only an earlier start has blocks downloaded that were left out.
      const now = (await this.api.listWallets().catch(() => [])).find((w) => w.walletId === this.walletId)?.birthHeight;
      const answer = now == null || height < now ? await askDownload(this.api, { height, holds: true }) : null;
      if (answer === "closed") return { kind: "idle" };
      await this.api.setBirthHeight(this.walletId, height, answer);
      return { kind: "done", text: RepairText.birthHeightSaved(height) };
    });
    if (this.progress && this.progress.startedAt !== previous) resetSyncProgress(this.api);
  }

  /** Sends a coin of the funding to the wallet itself, so that it is spent either way; the grant
   * covers the fee only, capped at the engine's maximum (U-05 D12). A move into Shielded's grant
   * is the fee its question showed: a dearer payment is refused, not paid. */
  async resolveStuck(target: StuckTarget) {
    if (this.busy) return;
    const since = this.grants.epoch;
    const stops = isShield(target) && isStoppable(target);
    const step = "step" in target ? target.step : fundingStep(target);
    const working = { kind: "working" as const, step, text: t(stops ? "coinjoin.stopping" : "transfer.status.sending") };
    await this.#run(async () => {
      const maxDuffs = stops ? STOP_CAP : isShield(target) ? target.repair?.feeDuffs : (await this.api.feePolicy()).maxTxFee;
      if (maxDuffs === undefined) return { kind: "idle" };
      // A stop pays nothing, so its passphrase authorizes no payment.
      this.grants.prompt = stops ? RepairText.continue : null;
      const sent = await this.grants.withGrant(
        { kind: "spend", maxDuffs },
        this.walletId,
        (grant) => {
          this.#kept.set(this.#key, { working, answer: null, page: this.#left ? null : this });
          return this.api.resolveStuckFunding(this.walletId, step, grant.id);
        },
        since,
        undefined,
        nothingReviewed("repair-stuck"),
      ).catch((e) => {
        if (stops && isAppError(e) && e.data?.kind === "stuckFunding" && e.data.refusal.kind === "lockAbandoned") return "stopped" as const;
        throw e;
      }).finally(() => {
        this.grants.prompt = null;
      });
      if (sent === "stopped") return { kind: "done", text: RepairText.stopped(isShield(target) && isPayment(target)), stopped: true };
      if (!sent) return { kind: "idle" };
      if (isShield(target)) return { kind: "done", text: RepairText.resolvedShield(sent.value.txid, isFund(target) || this.spendsOff()) };
      if (!isTopUp(target)) return { kind: "done", text: RepairText.resolved(sent.value.txid) };
      forgetTopUp(this.walletId);
      return { kind: "done", text: RepairText.resolvedTopUp(sent.value.txid) };
    }, undefined, working);
  }

  /** "Finish transfers" (DP1-09 D10): resumes the asset locks no flow finished, registrations' and
   * top-ups', and says what came of them. */
  async finishTransfers() {
    if (this.busy) return;
    const since = this.grants.epoch;
    await this.#run(async () => {
      const caps = await finishGrant(this.api, this.walletId);
      const report = await this.grants.withGrant(
        { kind: "platformOp", maxDuffs: caps.maxDuffs, maxCredits: caps.maxCredits },
        this.walletId,
        (grant) => this.api.finishAssetLocks(this.walletId, grant.id),
        since,
        undefined,
        nothingReviewed("repair-finish-transfers"),
      );
      return report ? { kind: "done", text: REG_COPY.finished(report.value) } : { kind: "idle" };
    });
  }

  /** The stuck top-ups with their identities' names; `null` when the read fails. */
  async #stuckTopUps(): Promise<StuckTopUp[] | null> {
    const listed = await this.api.creditsStuckTopUpFundings(this.walletId).catch(() => null);
    if (listed === null) return null;
    const fundings = listed.filter((f) => !isPreparing(f));
    if (fundings.length === 0) return [];
    const identities = await this.api.identities(this.walletId).catch(() => []);
    return fundings.map((funding) => ({
      funding,
      name: identities.find((i) => i.identity === funding.identity || (funding.identity === null && i.index === funding.identityIndex))?.mainName ?? null,
    }));
  }

  async #run(f: () => Promise<RepairState>, what?: Confirmation, working: Working = { kind: "working" }) {
    this.#set(working);
    let answer: RepairState;
    try {
      answer = await f();
    } catch (e) {
      const unreadable = unreadableWallet(e);
      const text = unreadable === undefined ? repairErrorText(e, what) : recordUnreadableText(unreadable, await this.api.listWallets().catch(() => []));
      answer = { kind: "failed", text };
    }
    const kept = this.#kept.get(this.#key);
    if (kept?.working !== working) {
      this.#set(answer);
      return this.refresh();
    }
    if (!kept.page) {
      kept.answer = answer;
      return;
    }
    this.#kept.delete(this.#key);
    const { page } = kept;
    page.#set(answer);
    page.#told = true;
    await page.refresh();
  }

  #set(state: RepairState) {
    this.#told = false;
    this.state = state;
    this.changed();
    if (state.kind === "idle" && this.#waiting) void this.#tell(this.#waiting);
  }
}
