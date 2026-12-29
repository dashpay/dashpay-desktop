// The grant a tool asks for before the engine spends, signs or reveals (U-05 D7, D15, D17, D12):
// the vault's own credential when no passphrase is needed, else a passphrase prompt that goes
// through `LockModel.attempt`, so every try counts and waits as on the lock screen (U-02 D12).
// One request at a time; the screen shows the prompt while `pending` is set.

import { hasCode, type Backend } from "../api/backend";
import { device } from "../app/device";
import type { AppError, AuthGrant, CredentialSpec, GrantPurposeSpec, LockStatus, PaymentTarget } from "../api/generated/types";
import { LockModel } from "../onboarding/lock";
import { Model } from "../onboarding/model";
import type { ReviewAtPress } from "../components/sheet";

/** `authorizePlatformSend` only where a tool asks for a `platformSend` grant (Pay from Platform); `listWallets` says
 * whether the wallet's keys are here. */
type Api = Pick<Backend, "authorize" | "revokeGrant" | "lockStatus" | "paymentAuthentication" | "unlock" | "unlockMixingOnly"> & Partial<Pick<Backend, "authorizePlatformSend" | "authorizeSet" | "listWallets">>;

/** A vault purpose. `handsOver`: a `platformOp` that gives away something the spending limit can't
 * count (a username, tokens), or a `shieldPayment` that may pay someone twice, so it is asked for each time, as a
 * payment over the limit is. `pays`: the
 * payment a move is for, approved with it under a grant of its own (`spendGrant`). */
type VaultAsk = GrantPurposeSpec & { handsOver?: boolean; pays?: { maxDuffs: number; to: PaymentTarget } };

/** What a grant is asked for: a vault purpose, or the quoted Platform send `operation`, whose
 * `platformOp` grant the engine sizes from the quote and binds to it: the only grant that send takes. */
type IssuedGrant = AuthGrant & { spendGrant?: AuthGrant };
export type GrantAsk = VaultAsk | { kind: "platformSend"; operation: string; credits?: string };

export function grantPurposes(ask: VaultAsk): [GrantPurposeSpec] | [GrantPurposeSpec, GrantPurposeSpec] {
  const { pays, handsOver: _, ...move } = ask;
  if (move.kind !== "platformOp") return [move];
  return pays === undefined ? [move] : [move, { kind: "payment", ...pays }];
}

/** Payments and Platform spends follow "Require authentication for every payment" (E0-13 D11);
 * an App Connect sign-in and a hand-over of a username or tokens take the passphrase every time,
 * never the unlock in memory; the rest
 * need the passphrase only while the vault is not fully unlocked. */
export function needsPassphrase(purpose: GrantAsk, lock: LockStatus, paymentAuth: boolean): boolean {
  if (!lock.encrypted) return false;
  if (purpose.kind === "appConnect" || purpose.kind === "appDisconnect" || purpose.kind === "appSign") return true;
  if ((purpose.kind === "platformOp" || purpose.kind === "shieldPayment") && purpose.handsOver) return true;
  if (purpose.kind === "spend" || purpose.kind === "payment" || purpose.kind === "platformOp" || purpose.kind === "platformSend" || purpose.kind === "shieldPayment") return paymentAuth || lock.state !== "unlocked";
  return lock.state !== "unlocked";
}

/** On a PIN wallet these grants take the PIN itself, never the biometric: the vault's purposes that need a
 * credential (dw-vault `requires_credential`), which a desktop's device unlock may not grant either. */
export const PIN_ONLY: ReadonlySet<string> = new Set(["revealSecret", "wipe", "changeCredential", "governance", "masternodeOp", "appConnect", "appDisconnect", "appSign"]);

/** What only the wallet's own keys sign. Not a vote or a masternode's update: keys attached to a watch-only wallet
 * sign those. */
const WALLET_SIGNS: ReadonlySet<GrantAsk["kind"]> = new Set<GrantAsk["kind"]>(["spend", "payment", "shieldPayment", "platformOp", "platformSend", "signMessage", "appConnect", "appDisconnect", "appSign"]);

/** What the passphrase prompt says for a grant that moves money (a shield, a Shielded or Platform
 * move, a withdrawal, a top-up): what a user thinks they are doing (DEC-1058 #8). */
export const PAYMENT_PROMPT = "Enter your passphrase to authorize this payment.";

/** How many grants this window has asked for, and how many of those have ended (given, refused or
 * cancelled), whether or not a prompt showed: how a test knows the request its press caused is over. */
export const grantActivity = { asked: 0, settled: 0 };

export interface GrantRequest {
  purpose: GrantAsk;
  walletId: string | null;
  /** Where the payment goes, shown in the prompt (a Shielded move's own address). */
  to?: string;
  /** What it approves, carried from the action that started it (`name`): its PIN step says this,
   * whatever is pressed or read between that action and the request. */
  named?: NamedRequest;
  /** The review the step takes the place of, as its action found it: held to that while the step
   * shows (`own` naming only). */
  held?: NamedRequest;
}

/** A request's review as the action that started it found it. `own`: it is the review the step
 * takes the place of (a press in it), so that review must keep saying it while the step shows; else
 * it was said elsewhere (a question that closed, a row of another sheet, the flow's own words). */
export type NamedRequest = ReviewAtPress & { own: boolean; caller?: string };

/** A request named by words said elsewhere than in the review its step takes the place of: a
 * question that closed, a row of another sheet, the flow's own words for one of several requests. */
export const namedElsewhere = (summary: ReviewAtPress["summary"]): NamedRequest => ({
  summary,
  line: { label: "", figure: "", text: "" },
  place: { height: null, scroll: null },
  mark: null,
  own: false,
});

/** A request whose action reviewed nothing (a console line, a repair, a scan), `caller` naming it:
 * its step says what the purpose asks, as a sheet of its own, as on main. */
export const nothingReviewed = (caller: string): NamedRequest => ({ ...namedElsewhere({ head: "", tail: "" }), caller });

/** Action presses so far, anywhere: what a press named holds only until the next one. */
let presses = 0;
/** An action was pressed (`components/sheet.tsx`): what earlier presses named no longer holds. */
export function notePressedAction(): number {
  return ++presses;
}

export class GrantModel extends Model {
  /** The request waiting for the passphrase; `null` while none is. */
  pending: GrantRequest | null = null;
  /** What the prompt says instead of its purpose's own words. */
  prompt: string | null = null;
  readonly lock: LockModel;
  #answer: ((grant: IssuedGrant | null) => void) | null = null;
  /** Set from the first moment of `obtain` to its end, so two requests never overlap. */
  #asking = false;
  /** Moves on every `cancel`: a request cancelled before its prompt showed ends there. */
  #epoch = 0;
  /** What the next request approves, from the action that starts it, and that action's press. */
  #naming: { named: NamedRequest; press: number } | null = null;

  /** Taken when a tool's action begins and passed to `obtain` as `since`: a cancel after the
   * action began (a tab or wallet switch) then ends a request it makes later. */
  get epoch(): number {
    return this.#epoch;
  }

  constructor(private readonly api: Api) {
    super();
    this.lock = new LockModel(api);
    this.lock.subscribe(() => this.changed());
  }

  /** The action just pressed names what the request it starts approves (`components/sheet.tsx`
   * names every model its review hosts; a question that closes first names its own): the next
   * request carries it, however long after it is asked, until another action is pressed. */
  name(named: NamedRequest) {
    this.#naming = { named, press: presses };
  }

  /** What the press now being handled named for this model's next request, or nothing. An action
   * that awaits anything before it asks takes this first, in the press's own task, and passes it on
   * (`named`): by the time it asks, another press may have named something else. */
  pressed(): NamedRequest | undefined {
    return this.#naming?.press === presses ? this.#naming.named : undefined;
  }

  /** A grant for `purpose`: at once when the vault's credential will do, else once the user
   * entered the passphrase; `null` when they cancelled, or when a cancel came after `since`
   * (the action's `epoch`). Other refusals throw. */
  async obtain(purpose: GrantAsk, walletId: string | null, since = this.#epoch, to?: string, ...said: [named?: NamedRequest]): Promise<IssuedGrant | null> {
    // What this request approves: said by its caller, else by the action that started it (in a
    // review that hosts this model, else outside any), never by an action pressed before that one.
    // A request asked in the press's own task carries what that press named; one asked later
    // carries only what its caller took at the press (`pressed`), never a later press's words. A
    // caller that passes what it took (even nothing) is taken at its word.
    const own = this.pressed();
    this.#naming = null;
    if (since !== this.#epoch) return null;
    if (this.#asking) throw new Error("a grant is already being asked for");
    this.#asking = true;
    grantActivity.asked++;
    const epoch = since;
    const naming = said.length > 0 ? said[0] : own;
    // The review the step takes the place of is held to what it said, when it named the request.
    const held = naming?.own ? naming : null;
    try {
      const [lock, paymentAuth] = await Promise.all([this.api.lockStatus(), this.api.paymentAuthentication().catch(() => true)]);
      if (epoch !== this.#epoch) return null;
      await this.#checkKeys(purpose, walletId);
      if (epoch !== this.#epoch) return null;
      if (!needsPassphrase(purpose, lock, paymentAuth)) {
        try {
          const grant = await this.#issue(purpose, walletId, { kind: "unencrypted" });
          if (epoch === this.#epoch) return grant;
          this.revoke(grant);
          return null;
        } catch (e) {
          // The vault locked meanwhile, or the policy says otherwise: ask after all.
          if (!hasCode(e, "vault.credential_required") && !hasCode(e, "vault.locked") && !hasCode(e, "vault.mixing_only")) throw e;
        }
        if (epoch !== this.#epoch) return null;
      }
      const answer = new Promise<IssuedGrant | null>((resolve) => (this.#answer = resolve));
      this.pending = { purpose, walletId, ...(to === undefined ? {} : { to }), ...(naming ? { named: naming } : {}), ...(held ? { held } : {}) };
      this.changed();
      void this.lock.load();
      return await answer;
    } finally {
      this.#asking = false;
      grantActivity.settled++;
    }
  }

  /** On a phone, refuses what a wallet without its keys can't sign, as the engine would after the PIN. On a computer a
   * Trezor may hold them, whether the wallet says so or not. */
  async #checkKeys(purpose: GrantAsk, walletId: string | null) {
    if (!device.info.mobile || walletId === null || !WALLET_SIGNS.has(purpose.kind)) return;
    const wallets = await this.api.listWallets?.().catch(() => []);
    if (wallets?.some((w) => w.walletId === walletId && w.watchOnly && !w.trezor)) throw { code: "signer.no_secret", message: "the wallet's keys are not on this device", data: null } satisfies AppError;
  }

  /** A grant for `purpose` only where the vault's policy issues one with no credential (the same
   * grant `obtain` would issue without a prompt); `null` where it would ask, or while another
   * request is being asked for. Never prompts. Other refusals throw. */
  async obtainQuietly(purpose: GrantAsk, walletId: string | null): Promise<AuthGrant | null> {
    if (this.#asking) return null;
    this.#asking = true;
    const epoch = this.#epoch;
    try {
      const [lock, paymentAuth] = await Promise.all([this.api.lockStatus(), this.api.paymentAuthentication().catch(() => true)]);
      if (epoch !== this.#epoch || needsPassphrase(purpose, lock, paymentAuth)) return null;
      try {
        const grant = await this.#issue(purpose, walletId, { kind: "unencrypted" });
        if (epoch === this.#epoch) return grant;
        this.revoke(grant);
        return null;
      } catch (e) {
        if (hasCode(e, "vault.credential_required") || hasCode(e, "vault.locked") || hasCode(e, "vault.mixing_only")) return null;
        throw e;
      }
    } finally {
      this.#asking = false;
    }
  }

  /** One passphrase attempt for the pending request, or with `null` one device approval (Touch ID,
   * Windows Hello); `true` once it was granted. */
  async submit(passphrase: string | null): Promise<boolean> {
    const request = this.pending;
    if (!request) return false;
    let grant: IssuedGrant | null = null;
    const issue = async (credential: CredentialSpec) => {
      grant = await this.#issue(request.purpose, request.walletId, credential);
    };
    const ok = passphrase === null
      ? await this.lock.device(() => issue({ kind: "quickUnlock" }))
      : await this.lock.attempt(passphrase, (typed) => issue({ kind: "passphrase", passphrase: typed }));
    if (!grant) return ok;
    // Cancelled (or another request began) while the passphrase was checked: this grant has
    // no taker, so it is dropped, never handed to the next request.
    if (this.pending !== request) {
      this.revoke(grant);
      return false;
    }

    if (ok) this.#finish(grant);
    return ok;
  }

  cancel() {
    this.#epoch++;
    this.#naming = null;
    if (this.pending) this.#finish(null);
  }

  /** `run` under a grant for `purpose`; a grant `run` did not use (it threw) is revoked. `null`
   * when the request was cancelled (`since` as for `obtain`); a refusal throws. */
  async withGrant<T>(
    purpose: GrantAsk,
    walletId: string | null,
    run: (grant: IssuedGrant) => Promise<T>,
    since = this.#epoch,
    to?: string,
    ...said: [named?: NamedRequest]
  ): Promise<{ value: T } | null> {
    const grant = await this.obtain(purpose, walletId, since, to, ...said);
    if (grant === null) return null;
    try {
      return { value: await run(grant) };
    } catch (e) {
      this.revoke(grant);
      throw e;
    }
  }

  async #issue(ask: GrantAsk, walletId: string | null, credential: CredentialSpec): Promise<IssuedGrant> {
    if (ask.kind === "platformSend") {
      if (walletId === null || !this.api.authorizePlatformSend) throw new Error("no send grant here");
      return this.api.authorizePlatformSend(walletId, ask.operation, credential);
    }
    const purposes = grantPurposes(ask);
    if (purposes.length === 1) return this.api.authorize(purposes[0], walletId, credential);
    if (!this.api.authorizeSet || walletId === null) throw new Error("payment authorization unavailable");
    const [grant, spendGrant] = await this.api.authorizeSet(purposes, walletId, credential);
    return { ...grant, spendGrant };
  }

  /** Drops a grant the call did not use (unknown or spent ids are ignored). */
  revoke(grant: IssuedGrant) {
    if (grant.spendGrant) this.revoke(grant.spendGrant);
    void this.api.revokeGrant(grant.id).catch(() => null);
  }

  #finish(grant: IssuedGrant | null) {
    const answer = this.#answer;
    this.#answer = null;
    this.pending = null;
    this.lock.message = null;
    this.changed();
    answer?.(grant);
  }
}
