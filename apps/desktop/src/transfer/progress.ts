import { isAppError, type Backend } from "../api/backend";
import type { AppEvent, MoveProgressStatus, MoveStage } from "../api/generated/types";

export type MoveProgressEvent = Extract<AppEvent, { kind: "moveProgress" }>;
export type MoveProgressUpdate = Pick<MoveProgressEvent, "progressId" | "stage" | "status" | "canCancel">;
export type MoveStep = { stage: MoveStage; state: "upcoming" | "current" | "done" | "waiting" } | { stage: MoveStage; state: "failed"; code?: string };

export const CORE_TO_PLATFORM_STAGES = ["checkTransfer", "coreAssetLock", "platformSubmission", "creditPlatform"] as const satisfies readonly MoveStage[];
export const RESUME_PLATFORM_FUND_STAGES = ["checkTransfer", "confirmCoreLock", "platformSubmission", "creditPlatform"] as const satisfies readonly MoveStage[];
export const PLATFORM_TO_CORE_STAGES = ["checkTransfer", "buildPlatformWithdrawal", "platformSubmission", "confirmPlatformWithdrawal"] as const satisfies readonly MoveStage[];

export function moveSteps(stages: readonly MoveStage[], stage: MoveStage, status: { kind: MoveProgressStatus["kind"]; code?: string }): MoveStep[] {
  const current = stages.indexOf(stage);
  return stages.map((step, index) => {
    if (index < current || status.kind === "done") return { stage: step, state: "done" };
    if (index > current) return { stage: step, state: "upcoming" };
    if (status.kind === "failed") return { stage: step, state: "failed", code: status.code };
    return { stage: step, state: status.kind === "pending" ? "waiting" : "current" };
  });
}

/** What the last move ended as before anything of it was signed: its review says so above its button. */
export type CheckEnd = "late" | "changed" | null;

/** The check of a move after its approval and before its signature: it can be cancelled until the engine spends the
 * approval, and ends by itself when nothing answers it. */
export class MoveCheck {
  private id: number | undefined;
  private asked = false;
  /** The engine said that nothing stops the move any more. */
  private past = false;
  /** The user asked to cancel it after that. */
  tooLate = false;
  /** The engine said something of this move: before that it may not know it yet. */
  private known = false;
  /** Cancel was pressed before that, and is asked for as soon as the engine knows the move. */
  private wish: (() => void) | undefined;

  constructor(
    private readonly api: Partial<Pick<Backend, "cancelMoveCheck">>,
    private readonly walletId: string,
  ) {}

  begin(progressId: number | undefined) {
    this.id = progressId;
    this.asked = false;
    this.past = false;
    this.tooLate = false;
    this.known = false;
    this.wish = undefined;
  }

  /** What the engine says of the move that runs: once nothing stops it, no later or earlier word changes that. Whether
   * it ends Cancel now. */
  heard({ progressId, canCancel }: MoveProgressUpdate): boolean {
    if (progressId !== this.id) return false;
    this.known = true;
    const { wish } = this;
    this.wish = undefined;
    if (canCancel && wish) {
      this.asked = false;
      void this.cancel(wish);
    }
    if (canCancel || this.past) return false;
    if (wish) {
      this.asked = false;
      this.tooLate = true;
    }
    return (this.past = true);
  }

  /** Whether Cancel may still stop the move that runs. */
  get canCancel(): boolean {
    return this.api.cancelMoveCheck !== undefined && this.id !== undefined && !this.past;
  }

  /** Asks the engine to end the move. The move's own call says that it did. Without an answer Cancel stays. One that the
   * engine did not know yet when it was asked is asked for again once it does. */
  async cancel(changed: () => void): Promise<void> {
    const { id, known } = this;
    if (id === undefined || this.asked) return;
    this.asked = true;
    const stopped = await this.api.cancelMoveCheck!(this.walletId, id).catch(() => null);
    if (this.id !== id) return;
    const unknown = stopped === false && !known && !this.past;
    if (unknown && !this.known) {
      this.wish = changed;
      return;
    }
    this.asked = stopped === true;
    if (unknown) return this.cancel(changed);
    if (stopped === false) this.past = this.tooLate = true;
    changed();
  }

  /** How `e` ended the move, when nothing of it was signed: `undefined` for every other end. `null`: as the user asked. */
  ended(e: unknown, changed: (e: unknown) => boolean): CheckEnd | undefined {
    if (isAppError(e) && e.code === "platform.cancelled") return this.asked ? null : "late";
    return changed(e) ? "changed" : undefined;
  }
}

export class MoveProgress {
  private id: number | undefined;
  private stages: readonly MoveStage[] = [];
  private event: MoveProgressUpdate | undefined;

  clear() {
    this.id = undefined;
    this.event = undefined;
  }

  start(stages: readonly MoveStage[]): number {
    this.stages = stages;
    this.id = crypto.getRandomValues(new Uint32Array(1))[0];
    return this.id;
  }

  record(event: MoveProgressUpdate): boolean {
    if (event.progressId !== this.id || !this.stages.includes(event.stage)) return false;
    if (this.event && this.stages.indexOf(event.stage) < this.stages.indexOf(this.event.stage)) return false;
    if (this.event && this.event.status.kind !== "running" && event.status.kind === "running") return false;
    this.event = event;
    return true;
  }

  get stage(): MoveStage | undefined {
    return this.event?.stage;
  }

  steps(final?: "done" | "failed"): MoveStep[] {
    if (!this.event) return [];
    const { stage, status } = this.event;
    const lastStage = final === "failed" ? (this.stages.at(-1) ?? stage) : stage;
    return moveSteps(this.stages, lastStage, final ? { kind: final } : status);
  }
}
