// One secret revealed behind a single-use `revealSecret` grant, through the lock screen's policy as
// Show Recovery Phrase does: a masternode key (IOS-083) or the Shielded balance's viewing key.

import type { Backend } from "../api/backend";
import { LockModel } from "./lock";
import { Model } from "./model";

export type RevealApi = Pick<Backend, "lockStatus" | "unlock" | "unlockMixingOnly" | "authorize" | "revokeGrant">;

export type RevealStep = "loading" | "failed" | "hidden" | "working" | "shown";

/** The secret that may show. Dropped on hide and on dispose. */
export class GrantRevealModel<T> extends Model {
  step: RevealStep = "loading";
  /** A passphrase is needed (encrypted vault). */
  encrypted = true;
  readonly lock: LockModel;
  error: string | null = null;
  secret: T | null = null;
  #epoch = 0;
  /** A grant issued and not yet known to be redeemed: dispose revokes it. */
  #grant: string | null = null;

  constructor(
    private readonly api: RevealApi,
    readonly walletId: string,
    /** Redeems the grant for the secret. */
    private readonly redeem: (grant: string) => Promise<T>,
    /** A failure as the screen says it. */
    private readonly errorText: (e: unknown) => string,
  ) {
    super();
    this.lock = new LockModel(api);
  }

  async load() {
    // Without the vault's state and its throttle, Reveal stays off (the lock policy is unknown).
    try {
      this.encrypted = (await this.api.lockStatus()).encrypted;
      if (this.encrypted) await this.lock.load();
    } catch (e) {
      this.error = this.errorText(e);
      return this.#go("failed");
    }
    // The lock model keeps its own read's failure as a message rather than throwing.
    if (this.encrypted && this.lock.lockState === null) {
      this.error = this.lock.message ?? this.errorText(null);
      return this.#go("failed");
    }
    this.#go("hidden");
  }

  /** Checks the passphrase (ignored on an unencrypted vault) and shows the secret. */
  async reveal(passphrase: string) {
    if (this.step !== "hidden" || this.lock.working) return;
    const epoch = this.#epoch;
    this.error = null;
    let grant: string | null = null;
    const authorize = async (p: string) => {
      const credential = this.encrypted ? ({ kind: "passphrase", passphrase: p } as const) : ({ kind: "unencrypted" } as const);
      grant = (await this.api.authorize({ kind: "revealSecret" }, this.walletId, credential)).id;
    };
    let authorized: boolean;
    if (this.encrypted) authorized = await this.lock.attempt(passphrase, authorize);
    else {
      this.#go("working");
      authorized = await authorize("").then(
        () => true,
        (e) => {
          // A reveal that Hide dropped leaves a newer one's state alone.
          if (epoch === this.#epoch) this.error = this.errorText(e);
          return false;
        },
      );
      if (!authorized && epoch === this.#epoch) this.#go("hidden");
    }
    if (!authorized || !grant) return this.changed();
    if (epoch !== this.#epoch) return this.#revoke(grant);
    this.#grant = grant;
    this.#go("working");
    try {
      const secret = await this.redeem(grant);
      // A newer reveal may hold the slot now; only this reveal's own grant is cleared.
      if (this.#grant === grant) this.#grant = null;
      if (epoch !== this.#epoch) return;
      this.secret = secret;
      this.#go("shown");
    } catch (e) {
      if (this.#grant === grant) this.#grant = null;
      this.#revoke(grant);
      if (epoch !== this.#epoch) return;
      this.error = this.errorText(e);
      this.#go("hidden");
    }
  }

  hide() {
    this.#epoch++;
    this.secret = null;
    // A reveal still in flight is dropped, and its grant with it.
    if (this.#grant) this.#revoke(this.#grant);
    this.#grant = null;
    // A failed load stays failed: hiding never turns Reveal on.
    if (this.step !== "loading" && this.step !== "failed") this.#go("hidden");
  }

  /** The sheet closed or the wallet changed: a reveal in flight is dropped. */
  dispose() {
    this.#epoch++;
    this.secret = null;
    // A reveal still in flight: its grant is revoked now, whether or not the call redeems it first.
    if (this.#grant) this.#revoke(this.#grant);
    this.#grant = null;
  }

  #revoke(grant: string) {
    this.api.revokeGrant(grant).catch(() => {});
  }

  #go(step: RevealStep) {
    this.step = step;
    this.changed();
  }
}
