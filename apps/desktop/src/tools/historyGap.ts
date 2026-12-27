// Home's notice for what only "Reset chain data and resync" helps, the same reset Tools ▸ Repair
// offers: a sync that is stuck, and open wallets whose history starts before the block data this
// install keeps (engine `history_gap`), so that their earlier payments are missing. "Not now" hides it
// for the sync, or for those wallets, until the app starts again.

import type { WalletHistoryGap, WalletSummary } from "../api/generated/types";
import { walletDisplayName } from "../format/walletName";
import { t } from "../i18n";
import { Model } from "../onboarding/model";
import { repairErrorText, RepairText, resetChainAndResync, type ResyncApi } from "./repair";

export const HistoryGapText = {
  get title() {
    return t("home.historyGap.title");
  },
  get short() {
    return t("home.historyGap.short");
  },
  /** Names the wallet when there is one; a wallet the list does not have yet goes by its id. */
  body(gap: WalletHistoryGap, wallets: readonly WalletSummary[]): string {
    const height = String(gap.startHeight);
    if (gap.walletIds.length !== 1) return t("home.historyGap.wallets", { count: gap.walletIds.length, height });
    const id = gap.walletIds[0];
    const wallet = wallets.find((w) => w.walletId === id);
    return t("home.historyGap.oneWallet", { wallet: wallet ? walletDisplayName(wallet) : id, height });
  },
  get action() {
    return t("home.historyGap.action");
  },
  get notNow() {
    return t("home.historyGap.notNow");
  },
  /** Repair's own label, so the two read as one action. */
  get reset() {
    return RepairText.resetChainDataButton;
  },
};

/** The sync itself, beside the wallets' ids: what the notice says is stuck. */
export const STUCK_SYNC: readonly string[] = ["sync"];
/** The same, asked for in the sync progress sheet, where "Not now" on Home hides nothing. */
export const STUCK_SHEET: readonly string[] = ["sync-sheet"];

export type HistoryGapState = { kind: "shown" } | { kind: "confirming" } | { kind: "working" } | { kind: "failed"; text: string };

/** One notice per backend, so "Not now" and a reset under way outlive Home's mounts until the app
 * starts again. */
const models = new WeakMap<object, HistoryGapModel>();

export function historyGapModel(api: ResyncApi): HistoryGapModel {
  let model = models.get(api);
  if (!model) models.set(api, (model = new HistoryGapModel(api)));
  return model;
}

export class HistoryGapModel extends Model {
  state: HistoryGapState = { kind: "shown" };
  readonly #dismissed = new Set<string>();
  #asked: readonly string[] = [];

  constructor(private readonly api: ResyncApi) {
    super();
  }

  /** Hides the notice for `walletIds`; a wallet not among them shows it again. */
  notNow(walletIds: readonly string[]) {
    if (this.state.kind === "working") return;
    walletIds.forEach((id) => this.#dismissed.add(id));
    this.#set({ kind: "shown" });
  }

  hides(walletIds: readonly string[]): boolean {
    return walletIds.every((id) => this.#dismissed.has(id));
  }

  ask(about: readonly string[] = []) {
    if (this.state.kind !== "shown" && this.state.kind !== "failed") return;
    this.#asked = about;
    this.#set({ kind: "confirming" });
  }

  /** The question, the reset or its failure is about `ids`: its notice stays for it, though the reset
   * stops the sync. */
  asks(ids: readonly string[]): boolean {
    return this.state.kind !== "shown" && this.#asked === ids;
  }

  dismiss() {
    if (this.state.kind === "confirming") this.#set({ kind: "shown" });
  }

  /** The place that asked about `ids` is gone, and its question and failure with it. A reset goes on:
   * Home says when it fails. */
  leave(ids: readonly string[]) {
    if (!this.asks(ids)) return;
    if (this.state.kind === "working") this.#asked = STUCK_SYNC;
    else this.#set({ kind: "shown" });
  }

  /** The sync is through: a reset that failed is not needed any more. */
  synced() {
    if (this.state.kind === "failed" && (this.asks(STUCK_SYNC) || this.asks(STUCK_SHEET))) this.#set({ kind: "shown" });
  }

  /** Resets and resyncs; `true` once it has, so the caller reads `history_gap` again. */
  async confirm(): Promise<boolean> {
    if (this.state.kind !== "confirming") return false;
    this.#set({ kind: "working" });
    try {
      if (!(await resetChainAndResync(this.api))) {
        this.#set({ kind: "shown" });
        return false;
      }
    } catch (e) {
      this.#set({ kind: "failed", text: repairErrorText(e) });
      return false;
    }
    this.#set({ kind: "shown" });
    return true;
  }

  #set(state: HistoryGapState) {
    this.state = state;
    this.changed();
  }
}
