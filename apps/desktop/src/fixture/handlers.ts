// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture engine: dw-app's commands over a `World`. Each handler takes the command's
// generated `CommandArgs` and returns its `CommandResults`, so a binding change the fixture
// does not follow fails `tsc`. Mutating commands emit the `AppEvent`s the engine would.
// A command without a handler rejects with `platform.not_implemented` (installFixture).
//
// Grants and leases follow dw-vault and the engine's lease table as the accept vector records
// them (vectors/accept.json, from dw-engine's `accept_grant_vectors`): a lock, and an unlock
// that installs the data key (from locked or mixing-only), revoke every vault grant; a
// passphrase or quick-unlock grant issued while locked carries its own key, so it redeems while
// locked; a lock revokes every live lease (each keeps its `ownKey` flag); an unlock that
// installs the key ends the vault's epoch, so every live lease needs a grant again, its key
// dropped; a vault-grant write runs under a one-shot lease that `leases` lists, ended. Not
// modelled: grant expiry and lease idle reaping (the clock is FIXTURE_NOW),
// held identity keys (`identity.keys_missing`), and the lock report, which is the scenario's
// (`World.cut`), not derived from the leases.

import { shieldedSeam } from "./shieldedSeam";
import { checkPin, DEVICE_SECRET, deviceUnlockStatus, phraseBackupFacts, pinProbeStatus, refuseWithoutWayBack, startOverDue, wayBackIn } from "./phone";
import { isPinCredential, isWellFormedPin, pinCredential, pinOf } from "../app/deviceUnlock";
import type { AppError, AppEvent, CommandArgs, CommandName, CommandResults, ShellEvent } from "../api/generated/commands";
import type { MovePurposeName, TipKindName, NetworkInfo, OpenedNetwork, AuthGrant, Budget, ContactDetailInfo, PaymentSourceName, ContactSummaryInfo, CredentialSpec, FlowKindName, GrantPurposeSpec, Lease, LockOutcome, PhraseCheck, PlatformPaymentTarget } from "../api/generated/types";
import { isCheckable } from "../api/lockReport";
import { CREDITS_PER_DUFF } from "../api/pending";
import { quickValue } from "../api/quickUnlock";
import { PIN_ONLY } from "../tools/grant";
import { EXP, isExperimentalEnabled } from "../settings/experimental";
import type { DashPayEventPage, DashPayProfile, ProfileFieldName, CostTable, GrantAction, PrivateContactDetails, EligibilityName, UserHit, ScannedContactInfo } from "../api/generated/types";
import { userLinkText } from "../contacts/add";
import { CANDIDATE_GONE, MAX_FILE_BYTES } from "../dashpay/editProfile";
import { activityPage, contactList, coreActivity, eventOf, fixtureLoops, namesOf, pickName, relationOf, type DashPayWorld, type FixtureScan } from "./dashpay";
import { scanHandlers } from "./scan";
import { coinjoinHandlers, haltAll, mixerBusy } from "./coinjoin";
import { governanceHandlers } from "./governance";
import { dexHandlers } from "./dex";
import { paymentRequestHandlers } from "./paymentRequests";
import { exploreHandlers } from "./explore";
import { giftCardsHandlers } from "./giftCards";
import { marketplaceHandlers } from "./marketplace";
import { takeoverHandlers } from "./takeover";
import { tokenHandlers } from "./tokens";
import { walletConnectHandlers } from "./walletconnect";
import { addedVoters, masternodesHandlers, staleAddedVoter } from "./masternodes";
import { sharedHandlers } from "./shared";
import { advance, checkRegistration, checkUsername, claimPlan, dpnsUsernameValid, costs, CREATE_CREDITS, existingNameQuote, failRun, fundable, invitationOf, lockPaidBy, newNamesCost, platformQuote, registerNameCredits, registrationHandlers, shieldedOff, shieldedQuote, shieldedSpendsOff } from "./registration";
import { connectHandlers, connectRoute, takeConnect } from "./connect";
import { signHandlers, signRoute, takeSign } from "./sign";
import { intake, routeLink, stashRoute } from "./links";
import { normalizePhrase } from "../onboarding/words";
import { paymentTerms, receiveAddress, refusesFunding, sendHandlers, type Pair, type SendDeps } from "./send";
import { toolsHandlers } from "./tools";
import { trezorHandlers } from "./trezor";
import { landHeldTopUp as landTopUp, topUpHandlers, type TopUpDeps } from "./topup";
import { ratesHandlers } from "./rates";
import { updatesHandlers } from "./updates";
import { identitiesHandlers } from "./identities";
import { FIXTURE_DATA_DIR, FIXTURE_LOGS_DIR, isClosed, restoreOnly, settingsHandlers } from "./settings";
import { offersEarlierRestore, storageInUseError, storeNotPrivateError, storeRefusedError, storeRestoreError, storeRetryError } from "./errors";
import type { RestoredNetworkInfo } from "../api/storeOpen";
import { AVATAR_PNG, emptyWallet, MAX_REPORT_WALLETS, type FixtureGrant, type World } from "./scenarios";
import { checkPhrase, CREATED_12, CREATED_24, throttleWaitSecs, walletIdOf } from "./vault";
import { BASE58, FIXTURE_NOW, historyCsv, historyPage, secs, txDetails } from "./wallet";

export interface Ctx {
  moveStage?: (stage: import("../api/generated/types").MoveStage) => void;
  world: World;
  emit(event: AppEvent): void;
  /** An event of the shell (absent outside a page). */
  emitShell?(event: ShellEvent): void;
  /** Runs `then` as the call answers: at once, or when a held call is released. */
  whenAnswered?(then: () => void): void;
  /** Quits and relaunches the page as `FixtureHandle.relaunch` does (absent outside a page). */
  relaunch?(): void;
}

export type Handlers = { [K in CommandName]?: (args: CommandArgs[K], ctx: Ctx) => CommandResults[K] };

/** dw-app's `ProjectLinkName::url` table, for the fixture's failed opens. */
const PROJECT_LINKS = {
  sourceCode: "https://github.com/dashpay/dashpay-desktop",
  issues: "https://github.com/dashpay/dashpay-desktop/issues",
  website: "https://www.dash.org",
  webViewUpdate: "https://play.google.com/store/apps/details?id=com.google.android.webview",
} as const;

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });

/** Whether the window's network has a wallet (`list_wallets` is not empty). */
const hasWallet = (w: World) => w.wallets.some((x) => !isClosed(w, x.summary.walletId));

/** The stash entry `linkId` names, or -1; an id that is not 32 lower-case hex digits is refused. */
function stashIndex(w: World, linkId: string): number {
  if (!/^[0-9a-f]{32}$/.test(linkId)) throw fail("invalid_argument", "not a link id");
  return w.stash.findIndex((s) => s.info.id === linkId);
}

export function wallet(w: World, walletId: string) {
  const found = w.wallets.find((x) => x.summary.walletId === walletId);
  if (!found || isClosed(w, walletId)) throw fail("wallet_not_found", `wallet not found: ${walletId}`);
  return found;
}

/** The wallet's DashPay state, for one of its identities. */
export function dashpay(w: World, walletId: string, identity?: string) {
  wallet(w, walletId);
  const dp = w.dashpayOf?.[walletId] ?? w.dashpay;
  if (identity !== undefined && !dp.identities.some((i) => i.identity === identity))
    throw fail("identity.not_found", `identity not found: ${identity}`);
  return dp;
}

/** The bundled DashPay contract's `maxLength`s (DP4-01). */
const PROFILE_LIMITS = { displayNameMax: 25, publicMessageMax: 140 };

/** Two profiles as `profiles::matches` compares them: `updatedAt` aside, hashes in any case. */
function sameProfile(a: DashPayProfile | null, b: DashPayProfile | null): boolean {
  const norm = (p: DashPayProfile | null) =>
    p && { ...p, avatarHash: p.avatarHash?.toLowerCase() ?? null, avatarFingerprint: p.avatarFingerprint?.toLowerCase() ?? null, updatedAt: null };
  return JSON.stringify(norm(a)) === JSON.stringify(norm(b));
}

/** A PNG's or GIF's width and height from its header; `null` (unchecked) for a JPEG, whose size
 * as the engine crops it needs its EXIF orientation, and for a header cut short. */
function pictureSize(bytes: string): [number, number] | null {
  const at = (i: number) => bytes.charCodeAt(i);
  if (bytes.startsWith("\x89PNG") && bytes.length >= 24) return [((at(16) << 24) | (at(17) << 16) | (at(18) << 8) | at(19)) >>> 0, ((at(20) << 24) | (at(21) << 16) | (at(22) << 8) | at(23)) >>> 0];
  if (bytes.startsWith("GIF8") && bytes.length >= 10) return [at(6) | (at(7) << 8), at(8) | (at(9) << 8)];
  return null;
}

/** A candidate an edit may set (DP4-02): one this wallet prepared, with a URL. */
function published(dp: DashPayWorld, candidate: string) {
  const c = dp.pictures?.candidates.find((x) => x.id === candidate);
  // The engine's own texts: the renderer tells these from its other `invalid_argument`s.
  const [unknown, noUrl] = CANDIDATE_GONE;
  if (!c) throw fail("invalid_argument", `invalid argument: ${unknown}`);
  if (c.url === null) throw fail("invalid_argument", `invalid argument: ${noUrl}`);
  return { ...c, url: c.url };
}

function contact(w: World, walletId: string, identity: string, id: string): ContactDetailInfo {
  const c = dashpay(w, walletId, identity).contacts.find((x) => x.summary.contact === id);
  if (!c) throw fail("invalid_argument", `not a contact: ${id}`);
  return c;
}

function contactsChanged({ world, emit }: Ctx, walletId: string, identity: string) {
  emit({ kind: "platform", network: world.launch.network.dirName, walletId, change: { domain: "contacts", identity } });
}

/** The other side accepts the main identity's request to `id`: they are contacts, the channel
 * ready, and the contact keeps the name it shows. `false` when no request to them waits. */
export function acceptOutgoing(ctx: Ctx, walletId: string, id: string): boolean {
  const dp = dashpay(ctx.world, walletId);
  const c = dp.contacts.find((x) => x.summary.contact === id && x.summary.relation === "pendingOutgoing");
  if (!c || dp.status.kind !== "ready") return false;
  const since = secs(FIXTURE_NOW);
  dp.requestTimes[id] = { incoming: FIXTURE_NOW.getTime() + 1, outgoing: dp.requestTimes[id]?.outgoing ?? null };
  Object.assign(c.summary, { relation: "contact", channel: "ready", since, lastActivityAt: since });
  c.requestReceivedAt = since;
  contactsChanged(ctx, walletId, dp.status.main);
  return true;
}

function setLock(ctx: Ctx, state: World["lock"]["state"], flags: Pick<World["lock"], "mixingContinues" | "deviceUnlocked"> = {}) {
  const { world, emit } = ctx;
  const { mixingContinues: _was, deviceUnlocked: _device, ...lock } = world.lock;
  world.lock = { ...lock, state, ...flags };
  emit({ kind: "vaultLockState", network: world.launch.network.dirName, state });
  // A vault that locks stops mixing (dw-engine `mixing_loop`, QT-112), whichever call locked it,
  // unless auto-lock kept its key for mixing (`auto_lock`).
  if (!flags.mixingContinues && (state === "locked" || state === "noVault")) haltAll(ctx, "vaultLocked");
}

/** `lock` and `auto_lock`: every live lease and grant goes; `mixingContinues` keeps mixing on. */
function lockVault(ctx: Ctx, mixingContinues: boolean): LockOutcome {
  const { world, emit } = ctx;
  const network = world.launch.network.dirName;
  // Revoke every live lease (the engine's lock barrier: its key goes, its `ownKey` flag
  // stays), then report what the cut did.
  for (const lease of world.leases.filter(live)) setLease(ctx, { ...lease, state: { kind: "revoked", cause: "lock" }, keyExpiresInSecs: null });
  for (const route of Object.values(world.sendRoutes ?? {}).flat()) {
    if (route.auto.kind === "armed") route.auto = { kind: "off" };
  }
  revokeGrants(world);
  world.signingUntil = null;
  world.windowCharged = 0;
  setLock(ctx, "locked", mixingContinues ? { mixingContinues } : {});
  const inFlight = world.leases.reduce((n, l) => n + l.inFlight, 0);
  if (inFlight > 0) emit({ kind: "lockProgress", network, progress: { kind: "draining", inFlight, deadlineInMs: 30_000 } });
  // As dw-app's bridge: the first 16 wallets with secrets, and how many more.
  const all = world.lock.walletsWithSecrets;
  const report: LockOutcome = {
    status: { ...world.lock, walletsWithSecrets: all.slice(0, MAX_REPORT_WALLETS) },
    ...world.cut,
    walletsWithSecretsOmitted: Math.max(0, all.length - MAX_REPORT_WALLETS),
  };
  world.lastLockReport = report;
  emit({ kind: "lockProgress", network, progress: { kind: "done", report } });
  return report;
}

// Grants and leases (E0-04), as dw-vault and the engine's lease table answer them.

/** The quote of a contact request or its acceptance (dw-engine flows.rs `CONTACT_REQUEST_CREDITS`). */
const CONTACT_REQUEST_CREDITS = 150_000_000n;
/** requests.rs: an auto-accept claim needs this long left when its request goes out. */
const SCAN_MARGIN_SECS = 60;
/** flows.rs `DOCUMENT_10K_CREDITS` (a profile or `contactInfo`) and `KEY_UPDATE_CREDITS`. */
const DOCUMENT_10K_CREDITS = 300_000_000n;
const KEY_UPDATE_CREDITS = 100_000_000n;

/** `grant_request`'s bounds (flows.rs): no duffs, the action's credits. */
const GRANT_CREDITS: Record<Exclude<GrantAction["kind"], "registerName" | "marketplacePurchase">, bigint> = {
  sendRequest: CONTACT_REQUEST_CREDITS,
  acceptRequest: CONTACT_REQUEST_CREDITS,
  updateProfile: DOCUMENT_10K_CREDITS,
  publishPrivateDetails: DOCUMENT_10K_CREDITS,
  enableDashPayKeys: KEY_UPDATE_CREDITS,
  marketplaceWrite: DOCUMENT_10K_CREDITS,
};

/** A testnet cost table (DP1-06's shape): the T2 charges measured on 2026-10-11 (m4 item 41). */
const COST_TABLE: CostTable = {
  protocolVersion: 10,
  contactRequest: "94048500",
  profileUpdate: "120000000",
  contactInfo: "110000000",
  enableDashpayKeys: "61330100",
  creditsPerDuff: 1000,
  topUpFee: "50000000",
  topUpMinDuffs: 50_000,
  platformTopUpReserve: "61500000",
  lowCredits: "1200000000",
  emptyCredits: "61330100",
};

/** DIP-15's `contactInfo` bound on the encrypted alias and note (m4 §5 `details_too_long`). The
 * fixture measures the two as JSON, not DIP-15's exact encoding. */
const DETAILS_MAX_BYTES = 2031;
const GRANT_TTL_SECS = 120;
/** How long a lease holds an own key (the engine's `key_ttl`, as the scenarios' leases show it). */
const KEY_TTL_SECS = 240;

const grantInvalid = () => fail("platform.grant_invalid", "grant invalid");
const grantExceeded = (needed: bigint, remaining: bigint) =>
  fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "credits", needed: String(needed), remaining: String(remaining) });
const notDeviceProtected = () => fail("app.device_unlock_not_protected", "fixture: this vault is not protected by the phone's lock");
const noScreenLock = () => fail("app.device_unlock_unavailable", "fixture: no secure screen lock");

/** Not ended or revoked: a lock revokes it, an epoch change makes it need a grant. */
const live = (l: Lease) => l.state.kind !== "ended" && l.state.kind !== "revoked";

/** No data key in memory: dw-vault's `Locked`, `MixingOnly` or `NoVault`. */
const keyless = (w: World) => w.lock.state === "locked" || w.lock.state === "unlockedMixingOnly" || w.lock.state === "noVault";

/** A fresh 32-hex-digit id whose first 8 digits are unique (a lease's `Lease.id`). */
function freshId(w: World, tag: string): string {
  w.issued += 1;
  return (tag + w.issued.toString(16).padStart(4, "0")).repeat(4);
}

/** `parse_lease`: `lease-` and 32 hex digits, else a vault grant id. */
function leaseKey(id: string): string | null {
  return /^lease-[0-9a-f]{32}$/i.test(id) ? id.toLowerCase() : null;
}

const SPEND_LIMITS = [0, 10_000_000, 50_000_000, 100_000_000, 500_000_000];
const SIGNING_WINDOW_MS = 5 * 60 * 1000;

function windowOpen(w: World): boolean {
  return w.lock.state === "unlocked" && w.signingUntil !== null && Date.now() < w.signingUntil;
}

/** dw-vault's `window_purpose`: the window issues payments only. */
function windowPurpose(p: GrantPurposeSpec): boolean {
  return p.kind === "spend" || p.kind === "payment" || p.kind === "platformOp" || p.kind === "shieldPayment" || p.kind === "masternodeWithdraw";
}

/** What this set counts against the window: dw-vault's window purposes only, as `admit_window`. */
function windowSum(purposes: GrantPurposeSpec[]): bigint {
  let total = 0n;
  for (const purpose of purposes) if (windowPurpose(purpose)) total += quickValue(purpose) ?? 0n;
  return total;
}

/** `admit_window`: an open window, a limit above 0, and the total within it. */
function windowCovers(w: World, purposes: GrantPurposeSpec[]): boolean {
  return windowOpen(w) && !w.spendLimitUnreadable && w.spendLimitDuffs > 0 && BigInt(w.windowCharged ?? 0) + windowSum(purposes) <= BigInt(w.spendLimitDuffs);
}

function chargeWindow(w: World, credential: CredentialSpec, purposes: GrantPurposeSpec[]) {
  if (credential.kind !== "unencrypted" || !w.lock.encrypted || !windowOpen(w)) return;
  // Charged only once covered, so within the limit and exact as a number.
  w.windowCharged = (w.windowCharged ?? 0) + Number(windowSum(purposes));
}

/** dw-vault's credential check of `authorize`. While "Ask for my passphrase for every payment"
 * is on, a payment grant of an encrypted unlocked vault needs a real credential. While it is
 * off, the post-unlock window covers one at or under the spend limit (none at a limit of 0). A
 * vote or a masternode owner operation always needs one. A locked vault answers `vault.locked`
 * below instead. */
function checkCredential(w: World, credential: CredentialSpec, purposes: GrantPurposeSpec[]) {
  if (w.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
  const sensitive = purposes.some(
    (p) =>
      p.kind === "revealSecret" ||
      p.kind === "wipe" ||
      p.kind === "changeCredential" ||
      p.kind === "governance" ||
      p.kind === "masternodeOp" ||
      p.kind === "appConnect" ||
      p.kind === "appDisconnect" ||
      p.kind === "appSign",
  );
  const scanOnly = purposes.every((p) => p.kind === "identityScan");
  if (credential.kind === "unencrypted" && w.lock.encrypted && (sensitive || (w.lock.deviceUnlocked && !scanOnly)))
    throw fail("vault.credential_required", "the passphrase is required");
  const pays = purposes.some((p) => windowPurpose(p) || p.kind === "masternodeOp" || p.kind === "governance");
  if (credential.kind === "unencrypted" && w.lock.encrypted && w.lock.state === "unlocked" && pays && (w.paymentAuth || !windowCovers(w, purposes)))
    throw fail("vault.credential_required", "every payment needs authentication");
  switch (credential.kind) {
    case "pin":
      if (credential.forPassphrase) {
        if (purposes.length !== 1 || purposes[0]?.kind !== "changeCredential") {
          throw fail("invalid_argument", "the PIN conversion check requires a changeCredential grant");
        }
        if (w.phone?.recoveryUnfinished) {
          throw fail("app.device_unlock_recovery_unfinished", "finish restoring this wallet before changing its unlock method");
        }
      }
      checkPin(w, credential.pin);
      w.lock = { ...w.lock, failedAttempts: 0 };
      return;
    case "biometric":
      // A PIN wallet's biometric item: the prompt passed (fixture/index.ts shows it first). Secrets
      // and the other purposes that need a credential take the PIN itself.
      if (!w.phone?.pin) throw fail("app.pin_not_protected", "fixture: this wallet has no PIN");
      if (purposes.some((p) => PIN_ONLY.has(p.kind))) throw fail("app.pin_required", "fixture: the PIN itself is required");
      if (!w.lock.quickUnlockEnrolled || w.phone.pinDestroyed) throw fail("app.pin_biometric_unavailable", "fixture: no biometric item");
      return;
    case "passphrase": {
      if (w.phone?.pin) throw fail("app.pin_required", "fixture: this wallet takes its PIN");
      if (credential.passphrase !== w.passphrase) {
        // As `unlock` counts a wrong passphrase.
        const failedAttempts = w.lock.failedAttempts + 1;
        w.lock = { ...w.lock, failedAttempts };
        if (w.throttleSecs) w.throttledUntil = Date.now() + w.throttleSecs * 1000;
        throw fail("vault.wrong_passphrase", `wrong passphrase (${failedAttempts} failed)`, {
          kind: "wrongPassphrase",
          failedAttempts,
          retryAfterSecs: w.throttleSecs,
        });
      }
      w.lock = { ...w.lock, failedAttempts: 0 };
      w.lastPassphraseAt = Math.floor(Date.now() / 1000);
      return;
    }
    case "quickUnlock": {
      if (!w.lock.quickUnlockEnrolled || w.lock.legacyQuickUnlock) throw fail("vault.quick_unlock_unavailable", "quick unlock is not enrolled");
      // An unreadable sealed limit pays nothing by quick unlock (dw-vault `sealed_spend_limit`).
      if (w.spendLimitUnreadable && purposes.some((p) => quickValue(p) !== null && quickValue(p)! > 0n))
        throw fail("vault.credential_required", "the spending limit can't be read: the passphrase is required");
      if (!w.deviceProvider) throw fail("vault.quick_unlock_unavailable", "device unavailable");
      const now = Math.floor(Date.now() / 1000);
      if (!w.lastPassphraseAt || now < w.lastPassphraseAt || now > w.lastPassphraseAt + 604800) throw fail("vault.passphrase_stale", "passphrase required");
      let total = 0n;
      for (const purpose of purposes) {
        const value = quickValue(purpose);
        if (value === null) throw fail("vault.credential_required", "passphrase required");
        total += value;
      }
      if (total > BigInt(w.spendLimitDuffs)) throw fail("vault.quick_unlock_limit_exceeded", "over limit", { kind: "limit", duffs: w.spendLimitDuffs });
      return;
    }
    case "device":
      // The phone's prompt passed (fixture/index.ts shows it first): its secret is the vault's.
      if (!w.phone?.protected) throw notDeviceProtected();
      if (w.phone.keyLost) throw fail("app.device_unlock_key_lost", "fixture: the phone lost the key");
      w.lock = { ...w.lock, failedAttempts: 0 };
      return;
    case "unencrypted":
      if (w.lock.state === "locked") throw fail("vault.locked", "vault locked");
      if (w.lock.state === "unlockedMixingOnly") throw fail("vault.mixing_only", "vault unlocked for mixing only");
      return;
  }
}

/** `Vault::authorize_set`: one credential check, one single-use grant per purpose, all or none.
 * A grant issued while the vault holds no data key carries its own. */
export function authorizeSet(w: World, purposes: GrantPurposeSpec[], walletId: string | null, credential: CredentialSpec): AuthGrant[] {
  if (walletId !== null && !/^[0-9a-f]{64}$/i.test(walletId)) throw fail("invalid_argument", `not a wallet id: ${walletId}`);
  if (purposes.length === 0) throw fail("invalid_argument", "no grant purpose");
  const unbound = purposes.find((p) => (p.kind !== "changeCredential") !== (walletId !== null));
  if (unbound) throw fail("invalid_argument", `a ${unbound.kind} grant ${walletId === null ? "needs a wallet id" : "is not bound to a wallet"}`);
  // A payment is read as it stands now, before the credential is asked for.
  const pays = purposes.map((p) => (p.kind === "payment" ? paymentTerms(w, walletId!, p.to) : undefined));
  checkCredential(w, credential, purposes);
  chargeWindow(w, credential, purposes);
  const expiresAt = secs(FIXTURE_NOW) + GRANT_TTL_SECS;
  const ownKey = keyless(w);
  const unasked = credential.kind === "unencrypted" && w.lock.encrypted;
  return purposes.map((purpose, i) => {
    const grant: AuthGrant = { id: freshId(w, "9a7e"), purpose, walletId, expiresAt, singleUse: true };
    w.grants.push({ grant, used: false, ownKey, unasked, ...(pays[i] !== undefined && { pays: pays[i] }) });
    return grant;
  });
}

/** `NetworkSession::require_asked`: a username or tokens go only under a grant a credential was
 * given for, never one of the post-unlock window. */
export function requireAsked(w: World, id: string) {
  if (w.grants.some((g) => g.grant.id === id && g.unasked)) throw fail("platform.needs_grant", "a credential is needed for this", { kind: "needsGrant", purpose: "credits" });
}

/** dw-vault's `revoke`: a lock, or an unlock that installs the data key, ends every grant. */
function revokeGrants(w: World) {
  w.grants = [];
}

/** `admit_move`: a payment's move to the Dash wallet is refused while the sync is not running or the wallet is scanned
 * again, its grant unspent. A purpose left unsaid is a payment's. */
export function refuseUnsynced(world: World, purpose: MovePurposeName | null | undefined): void {
  const state = world.paymentSync ?? "ready";
  if (purpose === "own" || state === "ready") return;
  throw fail("platform.sync_not_ready", "the sync this payment waits for is not ready", { kind: "reason", reason: state });
}

/** `Vault::check_grant`: the unused grant `id` of `walletId` and of one of `kinds`, if a key
 * can use it: its own, or the vault's. */
export function checkGrant(w: World, id: string, walletId: string, kinds: GrantPurposeSpec["kind"][]): FixtureGrant | null {
  const g = w.grants.find((x) => x.grant.id === id && !x.used);
  return g && g.grant.walletId === walletId && kinds.includes(g.grant.purpose.kind) && (g.ownKey || !keyless(w)) ? g : null;
}

/** A payment to someone else takes only the grant issued for it (`grant_terms.rs`). */
export function requireNamed(g: FixtureGrant | null, pays: PlatformPaymentTarget): void {
  const to = g?.grant.purpose.kind === "platformOp" ? g.grant.purpose.to : undefined;
  const same = to?.kind === pays.kind && Object.entries(pays).every(([k, v]) => JSON.stringify((to as Record<string, unknown>)[k]) === JSON.stringify(v));
  if (!same) throw fail("platform.grant_invalid", "grant invalid");
}

export function useGrant(w: World, id: string) {
  for (const g of w.grants) if (g.grant.id === id) g.used = true;
}

/** An unused `changeCredential` grant whose key is usable (it is bound to no wallet). */
function credentialGrant(w: World, id: string): FixtureGrant | null {
  const g = w.grants.find((x) => x.grant.id === id && !x.used);
  return g && g.grant.purpose.kind === "changeCredential" && (g.ownKey || !keyless(w)) ? g : null;
}

/** A new credential (encrypt, change, destroy): every grant goes and every live lease is revoked. */
function endVaultEpoch(ctx: Ctx, cause: "passphraseChange") {
  revokeGrants(ctx.world);
  for (const lease of ctx.world.leases.filter(live)) setLease(ctx, { ...lease, state: { kind: "revoked", cause }, keyExpiresInSecs: null });
}

function leaseChanged({ world, emit }: Ctx, lease: Lease) {
  emit({ kind: "leaseChanged", network: world.launch.network.dirName, lease });
}

function setLease(ctx: Ctx, lease: Lease): Lease {
  ctx.world.leases = ctx.world.leases.map((l) => (l.id === lease.id && l.walletId === lease.walletId ? lease : l));
  leaseChanged(ctx, lease);
  return lease;
}

const BUDGET_ORDER: Budget["purpose"][] = ["funding", "credits", "spend", "masternode"];

/** Redeems `grants` into a new active lease of `flow` (lease/session.rs `issue`), listed and
 * signalled; returns its full id. Budgets: a `platformOp`'s `maxDuffs` funds, its `maxCredits`
 * credits, a `spend`'s `maxDuffs` spends, a `masternodeOp`'s `maxDuffs` is the masternode
 * budget (MG-05); a `governance` grant lists none; an empty one is not listed. */
function newLease(ctx: Ctx, walletId: string, flow: FlowKindName, grants: FixtureGrant[]): [string, Lease] {
  const { world } = ctx;
  const budgets: Budget[] = [];
  const budget = (purpose: Budget["purpose"], ceiling: string) => ceiling !== "0" && budgets.push({ purpose, ceiling, spent: "0" });
  for (const { grant } of grants) {
    useGrant(world, grant.id);
    if (grant.purpose.kind === "platformOp") {
      budget("funding", String(grant.purpose.maxDuffs));
      budget("credits", grant.purpose.maxCredits);
    } else if (grant.purpose.kind === "spend" || grant.purpose.kind === "payment") budget("spend", String(grant.purpose.maxDuffs));
    else if (grant.purpose.kind === "masternodeOp") budget("masternode", String(grant.purpose.maxDuffs));
  }
  budgets.sort((a, b) => BUDGET_ORDER.indexOf(a.purpose) - BUDGET_ORDER.indexOf(b.purpose));
  const id = `lease-${freshId(world, "1ea5")}`;
  const ownKey = grants.some((g) => g.ownKey);
  const lease: Lease = {
    id: id.slice("lease-".length, "lease-".length + 8),
    walletId,
    flow,
    state: { kind: "active" },
    ownKey,
    keyExpiresInSecs: ownKey ? KEY_TTL_SECS : null,
    fundsCommitted: false,
    budgets,
    inFlight: 0,
    callRunning: false,
  };
  world.leases = [...world.leases, lease];
  const pays = grants.find((g) => g.pays !== undefined)?.pays;
  if (pays !== undefined) world.leasePays[lease.id] = pays;
  leaseChanged(ctx, lease);
  return [id, lease];
}

/** One library call of `lease`'s flow costing `quote` credits: charged as it starts, then done. */
function leasedCall(ctx: Ctx, lease: Lease, quote: bigint): Lease {
  const budgets = lease.budgets.map((b) => (b.purpose === "credits" ? { ...b, spent: String(BigInt(b.spent) + quote) } : b));
  const running = setLease(ctx, { ...lease, budgets, callRunning: true });
  return setLease(ctx, { ...running, callRunning: false });
}

/** The engine's `write_lease` for a write of one of `flows` costing `quote` credits, in its
 * order: a lease id of the wallet's, of one of `flows`, whose Credits budget covers the quote;
 * or an unused `platformOp` vault grant of the wallet's whose `maxCredits` covers it, which
 * runs the write under a one-shot lease of `flows[0]` that ends after it. Checks only: the
 * returned commit runs the call once nothing else refuses. */
function writeLease(ctx: Ctx, walletId: string, grant: string, flows: FlowKindName[], quote: bigint): () => void {
  const { world } = ctx;
  const key = leaseKey(grant);
  if (key === null) {
    // `Vault::grant_purpose`: a grant of another kind or wallet is refused as such; a missing
    // one, or one without its own key, reports a vault without a data key first.
    const g = world.grants.find((x) => x.grant.id === grant && !x.used);
    if (g && (g.grant.walletId !== walletId || g.grant.purpose.kind !== "platformOp")) throw grantInvalid();
    if (!g?.ownKey && keyless(world)) throw fail("platform.signer_unavailable", "signer unavailable");
    if (g?.grant.purpose.kind !== "platformOp") throw grantInvalid();
    const remaining = BigInt(g.grant.purpose.maxCredits);
    if (quote > remaining) throw grantExceeded(quote, remaining);
    return () => {
      const [, lease] = newLease(ctx, walletId, flows[0], [g]);
      setLease(ctx, { ...leasedCall(ctx, lease, quote), state: { kind: "ended" }, keyExpiresInSecs: null });
    };
  }
  const lease = world.leases.find((l) => l.id === world.flowLeases[key] && l.walletId === walletId);
  if (!lease || !flows.includes(lease.flow)) throw grantInvalid();
  const credits = lease.budgets.find((b) => b.purpose === "credits" && BigInt(b.ceiling) > 0n);
  if (!credits) throw fail("platform.needs_grant", "needs a grant", { kind: "needsGrant", purpose: "credits" });
  const remaining = BigInt(credits.ceiling) - BigInt(credits.spent);
  if (quote > remaining) throw grantExceeded(quote, remaining);
  if (lease.state.kind === "ended") throw fail("platform.lease_expired", "lease expired");
  if (lease.state.kind === "revoked") throw fail("platform.lease_revoked", "lease revoked", { kind: "revoked", cause: lease.state.cause });
  if (lease.state.kind === "needsGrant") throw fail("platform.needs_grant", "needs a grant", { kind: "needsGrant", purpose: "credits" });
  return () => void leasedCall(ctx, lease, quote);
}

/** A Base58 identity id, as `Identifier::from_string` takes one: 32 bytes once decoded (each
 * leading `1` a zero byte), so 32 to 44 characters. */
function isIdentityId(s: string): boolean {
  if (!/^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(s)) return false;
  const zeros = s.length - s.replace(/^1+/, "").length;
  const n = [...s.slice(zeros)].reduce((n, c) => n * 58n + BigInt(BASE58.indexOf(c)), 0n);
  return zeros + (n === 0n ? 0 : Math.ceil(n.toString(16).length / 2)) === 32;
}

// User lookups and contact requests (DP2-02, DP2-03).

/** `resolve_user`: the label trimmed, one `.dash` dropped in any case, lower-cased; the hit with
 * its relation now. */
function lookup(dp: DashPayWorld, username: string): UserHit | null {
  if (dp.searchOffline) throw fail("platform.unavailable", "DAPI did not answer");
  const label = username.trim().replace(/\.dash$/i, "").toLowerCase();
  const hit = dp.directory.find((u) => u.username === label) ?? ownedByContact(dp, label);
  return hit ? { ...hit, relation: relationOf(dp, hit.identity) } : null;
}

/** A contact's own name, which the directory need not list. */
function ownedByContact(dp: DashPayWorld, label: string): UserHit | undefined {
  const c = dp.contacts.find((x) => x.summary.username === label)?.summary;
  return c && { identity: c.contact, username: label, displayName: c.displayName, avatarUrl: null, relation: c.relation, unverified: false };
}

/** A name looked up and found with `owner` (`null`: no one) leaves every other contact who showed it
 * (contact_names.rs `name_belongs_to`). */
function takeName(ctx: Ctx, walletId: string, dp: DashPayWorld, username: string, owner: string | null) {
  const label = username.trim().replace(/\.dash$/i, "").toLowerCase();
  const lost = dp.contacts.filter((c) => c.summary.username === label && c.summary.contact !== owner);
  if (lost.length === 0) return;
  for (const c of lost) {
    c.usernames = c.usernames.filter((n) => n !== label);
    c.summary = { ...c.summary, username: c.usernames[0] ?? null };
  }
  ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "contacts", identity: dp.identities.find((i) => i.isMain)?.identity ?? "" } });
}

/** `verify_scanned`'s answer for the user `hit`, verified by `code`. */
const scanned = (hit: UserHit, code: ScannedContactInfo["code"]): ScannedContactInfo => ({
  identity: hit.identity,
  username: hit.username,
  displayName: hit.displayName,
  code,
  relation: hit.relation,
  unverified: hit.unverified,
});

/** DashPay::eligibility (requests.rs): the wallet's own state first, in the engine's order after
 * `isSelf` (a contact, our request out, theirs in), then the identity's own DashPay keys; only
 * then is the contact fetched: unknown is `identity.not_found`, one without DashPay keys
 * `contactCannotReceive`. */
function eligibility(dp: DashPayWorld, identity: string, id: string): EligibilityName {
  if (!isIdentityId(id)) throw fail("invalid_argument", `not an identity id: ${id}`);
  if (id === identity) return "isSelf";
  const relation = dp.contacts.find((c) => c.summary.contact === id)?.summary.relation;
  if (relation === "contact") return "alreadyContact";
  if (relation === "pendingOutgoing") return relation;
  if (relation === "pendingIncoming") return dp.privateRequests?.includes(id) ? "privateRequest" : relation;
  if (!dp.identities.find((i) => i.identity === identity)!.hasDashpayKeys) return "noDashPayKeys";
  if (dp.searchOffline) throw fail("platform.unavailable", "DAPI did not answer");
  if (!dp.directory.some((u) => u.identity === id)) throw fail("identity.not_found", `identity not found: ${id}`);
  return dp.cannotReceive.includes(id) ? "contactCannotReceive" : "ok";
}

/** `?name=value` pairs of a link's query; `null` when a name repeats (names case-insensitive). */
function queryOf(query: string): Map<string, string> | null {
  const out = new Map<string, string>();
  for (const part of query.split("&")) {
    const eq = part.indexOf("=");
    const name = (eq < 0 ? part : part.slice(0, eq)).toLowerCase();
    if (out.has(name)) return null;
    let value: string;
    try {
      value = decodeURIComponent(eq < 0 ? "" : part.slice(eq + 1));
    } catch {
      return null;
    }
    out.set(name, value);
  }
  return out;
}

/** dw-uri `DashPayUserLink::parse`: `dashpay://user?id=&username=`, scheme, host and names in any
 * case, each once and nothing else; the username trimmed, one `.dash` dropped (as iOS: this case). */
function parseUserLink(text: string): { identity: string; username: string } | null {
  const m = /^dashpay:\/\/user\?([^#]*)$/i.exec(text.trim());
  const q = m && queryOf(m[1]);
  if (!q || q.size !== 2 || !q.has("id") || !q.has("username")) return null;
  const identity = q.get("id")!;
  const username = q.get("username")!.trim().replace(/\.dash$/, "");
  return isIdentityId(identity) && username ? { identity, username } : null;
}

/** dw-uri `DashPayContactCode::parse`: `dash:?du=&dapk=`, each once and nothing else. */
function parseContactCode(text: string): { username: string; expiresAt: number } | null {
  const m = /^dash:\?([^#]*)$/i.exec(text.trim());
  const q = m && queryOf(m[1]);
  if (!q || q.size !== 2) return null;
  const du = q.get("du")?.trim().replace(/\.dash$/i, "");
  const dapk = q.get("dapk");
  return du && dapk && /^\d{1,10}$/.test(dapk) ? { username: du, expiresAt: Number(dapk) } : null;
}

// The bell (platform/notifications.rs), as vectors/notifications.json records the engine's, which
// notifications.test.ts replays: each call looks the wallet up, then refuses an id that is not
// Base58 (`invalid_argument`). Only `events` asks whether the identity is the wallet's
// (`identity.not_found`, from its contacts read); a count or a mark of another identity's rows is
// no error. Not modelled: the count is 0 until the wallet's bring-up counted it (the fixture's
// is always counted), and no write journals a row (the world's journal is the scenario's).

/** Events one page holds at most (notifications.rs `MAX_PAGE`). */
const MAX_PAGE = 200;

/** The wallet's DashPay state for `identity`, an id that must be Base58. */
function bell(w: World, walletId: string, identity: string): DashPayWorld {
  const dp = dashpay(w, walletId);
  if (!isIdentityId(identity)) throw fail("invalid_argument", `not an identity id: ${identity}`);
  return dp;
}

/** `DashPay::events`: on the first page the requests waiting, then `limit` (1–200) rows below
 * `cursor`, newest first, less an ignored sender's, split into unread and read. */
function eventPage(dp: DashPayWorld, identity: string, cursor: number | null, limit: number): DashPayEventPage {
  if (!dp.identities.some((i) => i.identity === identity)) throw fail("identity.not_found", `identity not found: ${identity}`);
  const ignored = new Set(dp.contacts.filter((c) => c.summary.relation === "ignored").map((c) => c.summary.contact));
  const below = cursor ?? Number.POSITIVE_INFINITY;
  const rows = dp.journal
    .filter((r) => r.identity === identity && r.id < below && !ignored.has(r.contact))
    .sort((a, b) => b.id - a.id);
  const page = rows.slice(0, Math.min(Math.max(limit, 1), MAX_PAGE));
  const events = page.map(eventOf);
  return {
    // As `contacts`' Requests section lists them.
    pending: cursor === null ? contactList(dp, { sections: ["requests"], sort: "dateAdded", text: null }).sections[0].contacts : [],
    new: events.filter((e) => e.readAt === null),
    earlier: events.filter((e) => e.readAt !== null),
    nextCursor: rows.length > page.length ? page[page.length - 1].id : null,
  };
}

/** Marks `identity`'s unread rows up to `upTo` read (with `contact`, only that contact's), and
 * signals its feed when one changed. */
function markRead(ctx: Ctx, walletId: string, dp: DashPayWorld, identity: string, upTo: number, contact?: string) {
  let changed = 0;
  for (const r of dp.journal)
    if (r.identity === identity && r.id <= upTo && r.readAt === null && (contact === undefined || r.contact === contact)) {
      r.readAt = secs(FIXTURE_NOW);
      changed++;
    }
  if (changed > 0)
    ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "events", identity } });
}

/** `Vault::unlock`: a wrong passphrase counts and reports dw-vault's wait (`retryAfterSecs`, also
 * in `lock_status`). The fixture's clock stands still, so the wait is reported but never
 * enforced: the screens enforce their own (U-02 D8). Installing the data key ends the epoch
 * (dw-vault `install_key`): every grant goes, and every live lease needs a grant again, its key
 * dropped (the lease table's `epoch_changed`). */
/** `biometric`: the PIN wallet's biometric item (or slot B) released the secret: no PIN counted. */
/** dw-app `refuse_typed`: a device-protected wallet takes no typed passphrase, and counts none. */
function refuseTypedForDevice(world: World, passphrase: string): string {
  if (world.phone?.protected && !world.phone.pin && world.lock.encrypted) throw fail("app.device_unlock_required", "fixture: this wallet unlocks with the device lock");
  return passphrase;
}

function unlock(ctx: Ctx, passphrase: string, state: "unlocked" | "unlockedMixingOnly", biometric = false) {
  const { world } = ctx;
  if (world.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
  if (!world.lock.encrypted) throw fail("vault.not_encrypted", "vault not encrypted");
  // A PIN wallet takes its PIN (its own counter) or its biometric item, never a typed passphrase.
  if (world.phone?.pin && !biometric) {
    if (!isPinCredential(passphrase)) throw fail("app.pin_required", "fixture: this wallet opens with its PIN");
    checkPin(world, pinOf(passphrase));
  }
  if (isPinCredential(passphrase) && !world.phone?.pin) throw fail("app.pin_not_protected", "fixture: this wallet has no PIN");
  if (passphrase !== world.passphrase) {
    const failedAttempts = world.lock.failedAttempts + 1;
    const retryAfterSecs = throttleWaitSecs(failedAttempts) || null;
    world.lock = { ...world.lock, failedAttempts, retryAfterSecs };
    throw fail("vault.wrong_passphrase", `wrong passphrase (${failedAttempts} failed)`, { kind: "wrongPassphrase", failedAttempts, retryAfterSecs });
  }
  if (world.lock.state !== "unlocked" || world.lock.deviceUnlocked) {
    revokeGrants(world);
    for (const lease of world.leases.filter((l) => live(l) && l.state.kind !== "needsGrant"))
      setLease(ctx, { ...lease, state: { kind: "needsGrant" }, keyExpiresInSecs: null });
  }
  world.lock = { ...world.lock, failedAttempts: 0, retryAfterSecs: null };
  world.lastPassphraseAt = Math.floor(Date.now() / 1000);
  // A full unlock lets Shielded bind its viewing key (the engine's next status read binds it).
  const shielded = world.pending.shielded;
  if (state === "unlocked" && shielded && (shielded.account === "locked" || shielded.account === "mixingOnly")) shielded.account = "bound";
  setLock(ctx, state);
  // A phone's window lasts until the lock or an away (shell::vault_lock::window_lasts); a computer's, five minutes.
  world.signingUntil = state === "unlocked" ? (world.phone ? Number.POSITIVE_INFINITY : Date.now() + SIGNING_WINDOW_MS) : null;
  world.windowCharged = 0;
  return world.lock;
}

/** Verified DPNS username label for `walletId`, matching `dw-engine`'s `verified_dpns_username`. */
function dpnsOf(world: World, walletId: string): string | null {
  const dp = dashpay(world, walletId);
  const status = dp.status;
  if (status.kind !== "ready") return null;
  const main = dp.identities.find((i) => i.identity === status.main);
  if (!main || main.unverified || main.namesUpdating) return null;
  const label = main.mainName?.trim();
  return label ? label : null;
}

function walletSummaryOf(world: World, w: World["wallets"][number]) {
  return { ...w.summary, dpnsUsername: dpnsOf(world, w.summary.walletId) };
}

/** The fixture's phrase checks (dw-app src/phrase_backup.rs): fixed positions, so tests can answer. */
function phraseChecks(world: World) {
  return (world.phraseChecks ??= { generated: {}, tickets: {}, next: 1 });
}

function issuePhraseCheck(world: World, phrase: string, walletId: string | null): PhraseCheck {
  const checks = phraseChecks(world);
  const count = phrase.split(" ").length;
  const positions = [1, 4, 7, 10].map((p) => (p * count) / 12).map(Math.floor);
  const ticket = `fixture-check-${checks.next++}`;
  checks.tickets[ticket] = { phrase, positions, walletId };
  return { ticket, positions };
}

export function recordPhraseBackup(world: World, walletId: string, state: "verified" | "pending") {
  // What a full disk did not take counts until the app closes; the next record that is saved takes it along.
  world.phraseBackupsSaved = world.phone?.recordFull ? (world.phraseBackupsSaved ?? { ...world.phraseBackups }) : undefined;
  world.phraseBackups = { ...world.phraseBackups, [walletId]: state };
}

/** Adds the wallet of `phrase` (`NetworkSession::import_wallet`): a phrase of a watch-only wallet
 * gives it its keys back; one of a wallet with keys is `wallet_already_exists`. */
function importWallet(ctx: Ctx, phrase: string, name: string | null): string {
  refuseWithoutWayBack(ctx.world);
  const { world } = ctx;
  if (world.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
  if (world.lock.state === "locked") throw fail("vault.locked", "vault locked");
  if (world.lock.state === "unlockedMixingOnly") throw fail("vault.mixing_only", "vault unlocked for mixing only");
  if (checkPhrase(phrase).checksum === "invalid") throw fail("invalid_mnemonic", "invalid mnemonic");
  const trimmed = name === null ? null : name.trim();
  if (trimmed !== null && ([...trimmed].length < 1 || [...trimmed].length > 64 || /[\u0000-\u001f\u007f]/.test(trimmed))) {
    throw fail("invalid_argument", "a wallet name is 1 to 64 characters");
  }
  const normalized = normalizePhrase(phrase);
  const known = Object.entries({ ...world.sealedPhrases, ...world.phrases }).find(([, p]) => p === normalized)?.[0];
  const walletId = known ?? walletIdOf(normalized);
  const existing = world.wallets.find((x) => x.summary.walletId === walletId);
  if (existing && !existing.summary.watchOnly) throw fail("wallet_already_exists", "wallet already exists");
  const network = world.launch.network.dirName;
  if (existing) existing.summary = { ...existing.summary, watchOnly: false, hasMnemonic: true };
  else {
    const wallet = emptyWallet(walletId, trimmed ?? `Wallet ${world.wallets.length + 1}`, trimmed);
    world.wallets.push(wallet);
  }
  world.phrases[walletId] = normalized;
  world.lock = { ...world.lock, walletsWithSecrets: [...new Set([...world.lock.walletsWithSecrets, walletId])].sort() };
  // Checked when generated here, "Later" when generated and not checked, a restore otherwise.
  const generated = phraseChecks(world).generated;
  const checked = generated[normalized];
  delete generated[normalized];
  recordPhraseBackup(world, walletId, checked === false ? "pending" : "verified");
  ctx.emit(existing ? { kind: "walletLoadChanged", network, walletId, loaded: true } : { kind: "walletCreated", network, walletId });
  return walletId;
}

// Contact payments (DP3-01, DP3-02): what send.ts asks of the DashPay state and the leases.

/** A request that came privately cannot be answered from this app (issue 1298, requests.rs). */
const privateRequest = () => fail("contact.ineligible", "contact ineligible: PrivateRequest", { kind: "ineligible", reason: "privateRequest" });

/** `TxDraft::set_contact_recipient`'s checks (DP3-01 D2) and `prepare`'s (D4), in the engine's
 * order. `prepare` needs the contact established: a request still waiting is
 * `contact.ineligible{pendingIncoming}` (accept first). */
const checkContact: SendDeps["checkContact"] = (w, walletId, r, stage, amount) => {
  if (!isIdentityId(r.identity) || !isIdentityId(r.contact)) throw fail("invalid_argument", "not an identity id");
  if (r.contact === r.identity) throw fail("contact.self", "contact is the identity itself");
  amount?.();
  const c = dashpay(w, walletId, r.identity).contacts.find((x) => x.summary.contact === r.contact);
  const relation = c?.summary.relation;
  if (relation === "pendingIncoming" && dashpay(w, walletId, r.identity).privateRequests?.includes(r.contact)) throw privateRequest();
  if (stage === "prepare" && relation === "pendingIncoming")
    throw fail("contact.ineligible", "contact ineligible: PendingIncoming", { kind: "ineligible", reason: "pendingIncoming" });
  if (!c || (relation !== "contact" && relation !== "pendingIncoming")) throw fail("invalid_argument", "not a contact of this identity");
  if (c.summary.channel === "broken") throw fail("contact.channel_broken", "the payment channel is broken");
  if (c.paymentLock) throw fail("contact.payment_locked", "contact payment locked", { kind: "txid", txid: c.paymentLock.txid });
  const refusal = stage === "prepare" && c.summary.unverified ? dashpay(w, walletId).unverifiedPrepare : undefined;
  if (refusal === "contextUnavailable") throw fail("platform.context_unavailable", "platform context unavailable");
  if (refusal === "trustMismatch") throw fail("platform.trust_mismatch", "quorum key mismatch between SPV and the trusted service");
};

/** A contact payment's lease (DP3-01 D5): an `acceptAndPay` or `contactPayment` lease of the
 * wallet with a Spend budget (else `send.grant_invalid`); revoked is `send.cancelled`; the charge
 * must fit what is left (`send.grant_exceeded`). */
const chargeLease: SendDeps["chargeLease"] = (ctx, walletId, id, outflow, pays) => {
  const key = leaseKey(id);
  if (key === null) return false;
  const lease = ctx.world.leases.find((l) => l.id === ctx.world.flowLeases[key] && l.walletId === walletId);
  const spend = lease?.budgets.find((b) => b.purpose === "spend");
  if (!lease || !spend || (lease.flow !== "acceptAndPay" && lease.flow !== "contactPayment") || lease.state.kind === "ended" || ctx.world.leasePays[lease.id] !== pays) throw fail("send.grant_invalid", "grant invalid");
  if (lease.state.kind === "revoked") throw fail("send.cancelled", "cancelled");
  if (lease.state.kind === "needsGrant") throw fail("send.vault_locked", "vault locked");
  const remaining = Number(spend.ceiling) - Number(spend.spent);
  if (outflow > remaining) throw fail("send.grant_exceeded", "grant exceeded", { kind: "spendCap", maxDuffs: remaining, outflow });
  const budgets = lease.budgets.map((b) => (b === spend ? { ...b, spent: String(Number(b.spent) + outflow) } : b));
  setLease(ctx, { ...lease, budgets });
  return true;
};

const pairContact = (w: World, walletId: string, r: Pair) => contact(w, walletId, r.identity, r.contact);

function paymentsChanged(ctx: Ctx, walletId: string, identity: string) {
  ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "payments", identity } });
  contactsChanged(ctx, walletId, identity);
}

/** A payout's payee, as a contact draft checks it, then its source (`core` is a draft's). */
export function payeeOfPayout(w: World, walletId: string, pair: Pair, credits: string, source: PaymentSourceName, stage: "draft" | "prepare" = "prepare"): ContactDetailInfo {
  if (source === "core" || !/^[0-9]+$/.test(credits) || BigInt(credits) === 0n) throw fail("invalid_argument", "not a payment from a balance");
  checkContact(w, walletId, pair, stage);
  if (source === "shielded" && w.pending.shielded?.spendsAvailable === false) throw fail("platform.unavailable", "this build cannot spend from Shielded");
  return pairContact(w, walletId, pair);
}

/** Whether the payout `reference` names was proved sent (its Platform row is done). */
const payoutSettled = (w: World, reference: string) => w.pending.platform?.activity.some((a) => a.id === reference && a.kind === "contactPayment" && a.state === "done") ?? false;

/** A payout's outcome on the contact (fixture/pending.ts pays it): unknown locks the pair; sent is
 * the contact's activity. */
export function payoutOnContact(ctx: Ctx, walletId: string, pair: Pair, c: ContactDetailInfo, out: { reference: string; state: string }, credits: string, source: PaymentSourceName) {
  const now = secs(FIXTURE_NOW);
  if (out.state === "pending") sendDeps.setPaymentLock(ctx, walletId, pair, { txid: out.reference, since: now, source, reference: out.reference });
  if (out.state !== "sent") return;
  const dp = dashpay(ctx.world, walletId, pair.identity);
  const amount = Number(BigInt(credits) / CREDITS_PER_DUFF);
  (dp.activity[pair.contact] ??= []).push({ txid: out.reference, direction: "sent", amount, height: null, timestamp: now, source, reference: out.reference, coreTxid: null });
  c.summary = { ...c.summary, lastActivityAt: now };
  paymentsChanged(ctx, walletId, pair.identity);
}

const sendDeps: SendDeps = {
  wallet,
  paymentGrant: (w, id, walletId) => checkGrant(w, id, walletId, ["payment"]),
  useGrant,
  checkContact,
  chargeLease,
  paymentLock: (w, walletId, r) => pairContact(w, walletId, r).paymentLock,
  setPaymentLock: (ctx, walletId, r, lock) => {
    pairContact(ctx.world, walletId, r).paymentLock = lock;
    paymentsChanged(ctx, walletId, r.identity);
  },
  // DP3-02: the payment is the contact's activity (unmined: no height yet) and its last activity.
  contactPaid: (ctx, walletId, r, txid, amount) => {
    const dp = dashpay(ctx.world, walletId, r.identity);
    const c = pairContact(ctx.world, walletId, r);
    (dp.activity[r.contact] ??= []).push(coreActivity({ txid, direction: "sent", amount, height: null, timestamp: secs(FIXTURE_NOW) }));
    c.summary = { ...c.summary, lastActivityAt: secs(FIXTURE_NOW) };
    paymentsChanged(ctx, walletId, r.identity);
    return { identity: r.contact, username: c.summary.username, displayName: c.summary.displayName, avatarUrl: c.profile?.avatarUrl ?? null };
  },
};

/** The frequent strip (DP3-02 D11): established, not hidden, paid or paying in the last 90 days;
 * the most paid first (count, then the latest payment, then the id), then the most paying. */
function frequent(dp: DashPayWorld, limit: number): ContactSummaryInfo[] {
  const since = secs(FIXTURE_NOW) - 90 * 86_400;
  const ranked = (direction: "sent" | "received") =>
    dp.contacts
      .filter((c) => c.summary.relation === "contact" && !c.summary.hidden)
      .map((c) => {
        const items = (dp.activity[c.summary.contact] ?? []).filter((i) => i.direction === direction && (i.timestamp ?? secs(FIXTURE_NOW)) >= since);
        return { c: c.summary, n: items.length, latest: Math.max(...items.map((i) => i.timestamp ?? secs(FIXTURE_NOW))) };
      })
      .filter((x) => x.n > 0)
      .sort((a, b) => b.n - a.n || b.latest - a.latest || (a.c.contact < b.c.contact ? -1 : 1))
      .map((x) => x.c);
  const sent = ranked("sent");
  const rest = ranked("received").filter((c) => !sent.includes(c));
  return [...sent, ...rest].slice(0, Math.min(20, Math.max(1, limit)));
}

const TOP_UP_DEPS: TopUpDeps = { wallet, dashpay, grant: checkGrant, useGrant, named: requireNamed, costs: COST_TABLE };

/** A held top-up from Platform executed in its exit's place (platform_move_to_core's `lost`). */
export const landHeldTopUp = (ctx: Ctx, id: string) => landTopUp(TOP_UP_DEPS, ctx, id);

/** The window's network with its `restored` (DTO contract v3). */
/** `open_network`'s answer for `world` on `network`: its lock and the store upgrade's notice. */
export function openedNetwork(world: World, network: NetworkInfo): OpenedNetwork {
  return { network, lock: world.lock, notice: world.upgradeNotice ?? null };
}

export function restoredNetwork(world: World): RestoredNetworkInfo {
  return { ...world.launch.network, restored: world.restored === true };
}

const send = sendHandlers(sendDeps);

function previewTip({ walletId, identity, kind }: CommandArgs["dashpay_preview_tip_address"], ctx: Ctx): string {
  const dp = dashpay(ctx.world, walletId, identity);
  const w = wallet(ctx.world, walletId);
  if (kind === "core") return receiveAddress(w, w.receive.issued + 1, null).address;
  if (kind === "platform") return "tdash1" + "q".repeat(30) + String(dp.platformTipIndex ?? 0).padStart(8, "0");
  return shieldedSeam.tipAddress(ctx, walletId);
}

export const HANDLERS: Handlers = {
  // Pay and Receive (U-03): send.ts.
  ...send,
  ...giftCardsHandlers(send),
  ...exploreHandlers(),
  ...marketplaceHandlers({
    fail,
    wallet,
    identityOf: (w, walletId, identity) => {
      const me = dashpay(w, walletId, identity).identities.find((i) => i.identity === identity);
      if (!me) throw fail("identity.not_found", "not one of this wallet's identities");
      return me;
    },
    writeLease,
    requireAsked,
    isIdentityId,
    ownIdentity: (w, walletId, identity) => dashpay(w, walletId).identities.find((i) => i.identity === identity) ?? null,
    domainOwner: (w, walletId, label) => {
      const dp = dashpay(w, walletId);
      return dp.identities.find((i) => i.names.some((n) => n.toLowerCase() === label))?.identity ?? dp.directory.find((u) => u.username === label)?.identity ?? null;
    },
  }),
  ...takeoverHandlers({ fail, dashpay, writeLease }),
  ...tokenHandlers({ fail, wallet, identityOf: (w, walletId, identity) => dashpay(w, walletId, identity) }),
  ...dexHandlers(send),
  ...paymentRequestHandlers(send),
  ...walletConnectHandlers(),
  // Tools (U-05): tools.ts.
  ...toolsHandlers({ wallet, grant: checkGrant, useGrant }),
  // Settings (U-04): settings.ts.
  ...settingsHandlers({ wallet, grant: checkGrant, useGrant, dpnsOf }),
  ...trezorHandlers(),
  ...scanHandlers(),
  // CoinJoin (U-06): coinjoin.ts.
  ...coinjoinHandlers({ wallet, grant: checkGrant, useGrant }),
  // Governance (MG-09): governance.ts.
  ...governanceHandlers({ wallet, grant: checkGrant, useGrant, addedVoters, staleAddedVoter }),
  // My masternodes (MG-10): masternodes.ts.
  ...masternodesHandlers({ wallet, useGrant }),
  // Shared masternodes (MG-10b): shared.ts.
  ...sharedHandlers({ wallet, grant: checkGrant, useGrant }),
  // Username registration (DP1-09): registration.ts.
  ...registrationHandlers({ wallet, dashpay, grant: checkGrant, newLease, setLease, writeLease }),
  ...topUpHandlers(TOP_UP_DEPS),
  // Settings ▸ Advanced ▸ Identities (DP6-01): identities.ts.
  ...identitiesHandlers({ dashpay, grant: checkGrant, useGrant }),
  ...connectHandlers({ wallet, dashpay, grant: checkGrant, useGrant }),
  ...signHandlers({ wallet, dashpay, grant: checkGrant, useGrant }),
  // Prices in fiat (MP-01): rates.ts.
  ...ratesHandlers(),
  ...updatesHandlers(),

  // App and network
  launch_info: (_, { world }) => world.launch,
  recent_notices: (_, { world }) => world.notices,
  open_releases_page: (_, { world }) => {
    world.releasesOpened = (world.releasesOpened ?? 0) + 1;
    return null;
  },
  open_project_link: ({ link }, { world }) => {
    world.linksOpened = [...(world.linksOpened ?? []), link];
    if (world.linkOpenFails) throw fail("app.browser_open", "no browser", { kind: "link", url: PROJECT_LINKS[link] });
    return null;
  },
  open_logs_directory: (_, { world }) => {
    if (world.logsFolderFails === "noFolder") throw fail("app.folder_open", "fixture: the logs folder could not be made");
    world.logsOpened = (world.logsOpened ?? 0) + 1;
    return { path: FIXTURE_LOGS_DIR, opened: world.logsFolderFails !== "noFileManager" };
  },
  protocol_compatibility: (_, { world }) => world.protocolCompatibility ?? { networkVersion: 15, supportedVersion: 15 },
  open_network: (_, { world }) => {
    world.restoreRefusedNetwork = undefined;
    // A data folder others can change is refused before anything below it is read or written.
    if (world.openNotPrivate) throw storeNotPrivateError(world.openNotPrivate);
    // A pending restore runs before the stores are checked, and any failure of it stops the open.
    const restore = world.openRestore;
    if (restore) {
      if (restore.state === "refused" || restore.state === "noSpace") world.openRestore = undefined;
      throw storeRestoreError(restore);
    }
    if (world.openRefusal) {
      if (offersEarlierRestore(world.openRefusal)) {
        world.restoreRefusedNetwork = world.launch.network.dirName;
      }
      throw storeRefusedError(world.openRefusal);
    }
    if (world.openRetry) throw storeRetryError(`${FIXTURE_DATA_DIR}/${world.launch.network.dirName}`);
    // Row 74: the network a failed switch left did not reopen; at this pin the store stays held until a
    // restart (`storageInUse=retry` is the build where trying again frees it).
    if (world.networkSwitch?.reopenFails) throw storageInUseError(false, `fixture: reopening ${world.launch.network.dirName} failed`);
    if (world.storageHeld) {
      const { retryable } = world.storageHeld;
      if (retryable) world.storageHeld = undefined;
      throw storageInUseError(retryable);
    }
    return openedNetwork(world, restoredNetwork(world));
  },
  active_network: (_, { world }) => restoredNetwork(world),

  // Vault, leases and the lock report (E0-04, E0-13 D3)
  // The vault's status counts its wait down (dw-vault `retry_after`) when a scenario sets one
  // (U-03); a wrong passphrase reports its own wait (U-02).
  lock_status: (_, { world }) => {
    const left = (world.throttledUntil ?? 0) - Date.now();
    return left > 0 ? { ...world.lock, retryAfterSecs: Math.ceil(left / 1000) } : world.lock;
  },
  unlock: ({ passphrase }, ctx) => unlock(ctx, refuseTypedForDevice(ctx.world, passphrase), "unlocked"),
  unlock_mixing_only: ({ passphrase }, ctx) => unlock(ctx, refuseTypedForDevice(ctx.world, passphrase), "unlockedMixingOnly"),
  // The phone's device unlock and biometric unlock (docs/design/MOBILE-UNLOCK.md, fixture/phone.ts):
  // the fixture keeps slot B as `quickUnlockEnrolled`; fixture/index.ts shows the system prompt
  // before these run and ends the call there when the prompt fails.
  device_unlock_status: (_, { world }) => deviceUnlockStatus(world),
  device_unlock_pin_probe: (_, { world }) => pinProbeStatus(world),
  // dw-app `reset_pin_with_biometric`: only for a PIN the phone dropped, behind the biometric prompt.
  reset_pin_with_biometric: ({ newPin }, { world }) => {
    const phone = world.phone;
    if (!phone?.pin) throw fail("app.pin_not_protected", "fixture: this wallet has no PIN");
    if (!phone.pinInvalidated) throw fail("app.pin_required", "fixture: the PIN still opens this wallet");
    if (!world.lock.quickUnlockEnrolled) throw fail("app.pin_biometric_unavailable", "fixture: no biometric item");
    if (!isWellFormedPin(newPin)) throw fail("app.pin_rejected", "fixture: a PIN is six or four digits");
    world.passphrase = pinCredential(newPin);
    phone.pinInvalidated = false;
    phone.pinFailed = 0;
    phone.pinWaitUntil = null;
    return deviceUnlockStatus(world);
  },
  // dw-app `replace_lost_pin`: the phone's own lock first (fixture/index.ts), then the new PIN.
  replace_lost_pin: ({ newPin }, { world }) => {
    const phone = world.phone;
    const way = wayBackIn(world);
    if (!phone || way === "open") throw fail("app.pin_required", "fixture: the wallet still opens");
    if (way === "phrase") throw fail("app.restore_needed", "fixture: a new PIN takes the recovery phrase here");
    if (!isWellFormedPin(newPin)) throw fail("app.pin_rejected", "fixture: a PIN is six or four digits");
    if (phone.vaultFull) {
      // The new PIN's slot stands beside a vault that may not take it: `pinUnproven`.
      Object.assign(phone, { pin: true, protected: false, keyLost: false, pinInvalidated: false, pinUnproven: true });
      throw fail("app.new_pin_unsaved", "fixture: the vault can't be written");
    }
    Object.assign(phone, { pin: true, protected: false, keyLost: false, pinInvalidated: false, pinUnproven: false, pinFailed: 0, pinWaitUntil: null, newPinStays: false });
    world.passphrase = pinCredential(newPin);
    return deviceUnlockStatus(world);
  },
  unlock_with_device: ({ mixingOnly }, ctx) => {
    const phone = ctx.world.phone;
    if (!phone?.protected) throw notDeviceProtected();
    if (phone.keyLost) throw fail("app.device_unlock_key_lost", "fixture: the phone lost the key");
    return unlock(ctx, DEVICE_SECRET, mixingOnly ? "unlockedMixingOnly" : "unlocked");
  },
  create_vault_with_device: (_, ctx) => {
    const { world } = ctx;
    if (world.lock.state !== "noVault") throw fail("vault.already_exists", "vault already exists");
    if (!world.phone || world.phone.lock === "none") throw noScreenLock();
    // As dw-app maps the store's `unavailable: noHardware` (`app.device_unlock_unsupported`).
    if (world.phone.noHardware) throw fail("app.device_unlock_unsupported", "fixture: no secure hardware");
    world.phone.protected = true;
    world.phone.keyLost = false;
    world.passphrase = DEVICE_SECRET;
    world.lock = { ...world.lock, encrypted: true, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] };
    // dw-app: a vault made here has no earlier list to take.
    world.phraseBackupsMigrated = true;
    setLock(ctx, "unlocked");
    return world.lock;
  },
  add_passphrase: ({ newPassphrase }, ctx) => {
    const { world } = ctx;
    if (!world.phone?.protected) throw notDeviceProtected();
    if (world.phone.recoveryUnfinished) throw fail("app.device_unlock_recovery_unfinished", "finish restoring this wallet before changing its unlock method");
    if (newPassphrase === "") throw fail("vault.passphrase_rejected", "the passphrase is empty");
    if (world.changeUnclear) throw fail("vault.change_unclear", "the vault may have changed");
    world.passphrase = newPassphrase;
    world.phone.protected = false;
    // Set a PIN (Security ▸ Advanced) moves a device-protected wallet to a PIN the same way.
    world.phone.pin = isPinCredential(newPassphrase);
    endVaultEpoch(ctx, "passphraseChange");
    return world.lock;
  },
  recover_with_device: ({ walletId, mnemonic, bip39Passphrase }, ctx) => {
    if (!ctx.world.phone || ctx.world.phone.lock === "none") throw noScreenLock();
    const recovered = HANDLERS.recover_with_mnemonic!({ walletId, mnemonic, bip39Passphrase, newPassphrase: DEVICE_SECRET }, ctx);
    ctx.world.phone.protected = true;
    ctx.world.phone.keyLost = false;
    ctx.world.lock = { ...ctx.world.lock, quickUnlockEnrolled: false };
    return recovered;
  },
  enroll_biometric_unlock: ({ grantId }, { world }) => {
    if (world.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
    if (!world.lock.encrypted) throw fail("vault.not_encrypted", "vault not encrypted");
    if (!credentialGrant(world, grantId)) throw fail("vault.grant_invalid", "grant invalid");
    useGrant(world, grantId);
    world.lock = { ...world.lock, quickUnlockEnrolled: true };
    return deviceUnlockStatus(world);
  },
  unlock_with_biometrics: ({ mixingOnly }, ctx) => {
    if (ctx.world.phone?.pin && (!ctx.world.lock.quickUnlockEnrolled || ctx.world.phone.pinDestroyed)) throw fail("app.pin_biometric_unavailable", "fixture: no biometric item");
    if (!ctx.world.lock.encrypted || !ctx.world.lock.quickUnlockEnrolled) throw fail("app.device_unlock_not_protected", "biometric unlock is not on");
    return unlock(ctx, ctx.world.passphrase, mixingOnly ? "unlockedMixingOnly" : "unlocked", true);
  },
  remove_biometric_unlock: (_, { world }) => {
    world.lock = { ...world.lock, quickUnlockEnrolled: false };
    return deviceUnlockStatus(world);
  },
  lock: (_, ctx) => lockVault(ctx, false),
  // dw-engine `auto_lock_vault`: while a wallet mixes, the vault locks for everything but mixing.
  auto_lock: (_, ctx) => lockVault(ctx, Object.keys(ctx.world.coinjoin.mixers).some((id) => mixerBusy(ctx.world, id))),
  last_lock_report: (_, { world }) => world.lastLockReport,
  create_vault: ({ passphrase }, ctx) => {
    const { world } = ctx;
    if (world.lock.state !== "noVault") throw fail("vault.already_exists", "vault already exists");
    if (isPinCredential(passphrase) && world.phone?.noHardware) throw fail("app.pin_unavailable", "fixture: this phone can't keep an app PIN");
    if (passphrase !== null) world.passphrase = passphrase;
    if (world.phone) {
      world.phone.protected = false;
      world.phone.pin = isPinCredential(passphrase);
    }
    world.lock = { ...world.lock, encrypted: passphrase !== null, quickUnlockEnrolled: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [] };
    world.phraseBackupsMigrated = true;
    setLock(ctx, passphrase === null ? "noKeys" : "unlocked");
    return world.lock;
  },
  generate_mnemonic: ({ wordCount, language }, { world }) => {
    if (world.restored) throw restoreOnly();
    if (language !== "english" || (wordCount !== 12 && wordCount !== 24)) throw fail("invalid_argument", "the fixture makes English phrases of 12 or 24 words");
    const phrase = wordCount === 12 ? CREATED_12 : CREATED_24;
    phraseChecks(world).generated[phrase] = false;
    return phrase;
  },
  phrase_backups: (_, { world }) => Object.entries(phraseBackupFacts(world)).map(([walletId, state]) => ({ walletId, state })),
  drop_phrase_check: ({ ticket }, { world }) => {
    delete phraseChecks(world).tickets[ticket];
    return null;
  },
  check_new_phrase: ({ phrase }, { world }) => {
    const normalized = normalizePhrase(phrase);
    if (!(normalized in phraseChecks(world).generated)) throw fail("invalid_argument", "not a phrase this app generated");
    return issuePhraseCheck(world, normalized, null);
  },
  confirm_phrase_backup: ({ ticket, words }, { world }) => {
    const checks = phraseChecks(world);
    const check = checks.tickets[ticket];
    delete checks.tickets[ticket];
    if (!check) throw fail("invalid_argument", "no such phrase check");
    const all = check.phrase.split(" ");
    if (words.length !== check.positions.length || check.positions.some((p, i) => all[p] !== words[i].trim().toLowerCase())) throw fail("invalid_argument", "the words do not match the phrase");
    if (!check.walletId) return (checks.generated[check.phrase] = true);
    recordPhraseBackup(world, check.walletId, "verified");
    return !world.phone?.recordFull;
  },
  adopt_phrase_backups: ({ later }, { world }) => {
    if (!world.phraseBackupsMigrated) {
      for (const id of world.lock.walletsWithSecrets) if (!world.phraseBackups?.[id]) recordPhraseBackup(world, id, later.includes(id) ? "pending" : "verified");
      world.phraseBackupsMigrated = true;
    }
    return Object.entries(phraseBackupFacts(world)).map(([walletId, state]) => ({ walletId, state }));
  },
  check_mnemonic: ({ phrase }) => checkPhrase(phrase),
  reveal_mnemonic: ({ walletId, grantId }, { world }) => {
    if (!checkGrant(world, grantId, walletId, ["revealSecret"])) throw fail("vault.grant_invalid", "grant invalid");
    useGrant(world, grantId);
    const phrase = world.phrases[walletId];
    if (!phrase) throw fail("vault.no_secret", "no secret for this wallet");
    return { phrase, bip39Passphrase: world.bip39Passphrases?.[walletId] ?? "", check: issuePhraseCheck(world, phrase, walletId) };
  },
  // dw-app `reveal_lost_phrase`: the phone's own lock first (fixture/index.ts).
  reveal_lost_phrase: ({ walletId }, { world }) => {
    const phone = world.phone;
    const way = wayBackIn(world);
    if (way === "phrase") throw fail("app.restore_needed", "fixture: this takes the recovery phrase here");
    if (!phone || way === "open" || phraseBackupFacts(world)[walletId] !== "pending") throw fail("app.pin_required", "fixture: this phrase takes the PIN");
    phone.newPinStays = true;
    const phrase = world.phrases[walletId];
    if (!phrase) throw fail("vault.no_secret", "no secret for this wallet");
    return { phrase, bip39Passphrase: world.bip39Passphrases?.[walletId] ?? "", check: issuePhraseCheck(world, phrase, walletId) };
  },
  recover_with_mnemonic: ({ walletId, mnemonic, newPassphrase }, ctx) => {
    const { world } = ctx;
    if (world.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
    if (world.phrases[walletId] !== normalizePhrase(mnemonic)) throw fail("vault.recovery_mismatch", "the phrase does not derive this wallet");
    // dw-vault: only a wallet whose seed the vault holds replaces it.
    if (!world.lock.walletsWithSecrets.includes(walletId)) throw fail("vault.recovery_mismatch", "the vault holds no seed for this wallet");
    recordPhraseBackup(world, walletId, "verified");
    const walletsWithoutSecrets = world.lock.walletsWithSecrets.filter((w) => w !== walletId);
    for (const w of world.wallets)
      if (walletsWithoutSecrets.includes(w.summary.walletId)) w.summary = { ...w.summary, watchOnly: true, hasMnemonic: false };
    world.phrases = { [walletId]: world.phrases[walletId] };
    world.passphrase = newPassphrase;
    if (world.phone) {
      world.phone.protected = false;
      world.phone.pin = isPinCredential(newPassphrase);
    }
    // A new vault: no grant or lease of the old one survives (E0-13 D3: `recoverWithMnemonic` revokes every lease).
    revokeGrants(world);
    for (const lease of world.leases.filter(live)) setLease(ctx, { ...lease, state: { kind: "revoked", cause: "passphraseChange" }, keyExpiresInSecs: null });
    // The replaced vault stays beside the new one (`vault.dwv.replaced-*`).
    const replacedVaultCopies = (world.lock.replacedVaultCopies ?? 0) + 1;
    world.lock = { ...world.lock, encrypted: true, quickUnlockEnrolled: false, legacyQuickUnlock: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [walletId], replacedVaultCopies };
    setLock(ctx, "unlocked");
    for (const id of walletsWithoutSecrets) ctx.emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: id, loaded: true });
    return { status: world.lock, walletsWithoutSecrets };
  },
  // dw-app `start_over_with_pin`: the same with no wallet carried over.
  start_over_with_pin: ({ pin }, ctx) => {
    const { world } = ctx;
    const phone = world.phone;
    if (!startOverDue(world)) throw fail(wayBackIn(world) === "open" ? "app.pin_required" : "app.restore_needed", "fixture: only the recovery phrase opens this wallet");
    if (!phone || phone.lock === "none") throw noScreenLock();
    if (phone.osTooOld) throw fail("app.device_unlock_unsupported", "fixture: this phone's lock can't be asked");
    if (!isWellFormedPin(pin)) throw fail("app.pin_rejected", "fixture: a PIN is six or four digits");
    const walletsWithoutSecrets = world.lock.walletsWithSecrets;
    for (const w of world.wallets)
      if (walletsWithoutSecrets.includes(w.summary.walletId)) w.summary = { ...w.summary, watchOnly: true, hasMnemonic: false };
    world.sealedPhrases = { ...world.sealedPhrases, ...world.phrases };
    world.phrases = Object.fromEntries(Object.entries(world.phrases).filter(([id]) => !walletsWithoutSecrets.includes(id)));
    world.passphrase = pinCredential(pin);
    Object.assign(phone, { pinInvalidated: false, pinFailed: 0, pinWaitUntil: null });
    revokeGrants(world);
    const replacedVaultCopies = (world.lock.replacedVaultCopies ?? 0) + 1;
    world.lock = { ...world.lock, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [], replacedVaultCopies };
    setLock(ctx, "unlocked");
    for (const id of walletsWithoutSecrets) ctx.emit({ kind: "walletLoadChanged", network: world.launch.network.dirName, walletId: id, loaded: true });
    return { status: world.lock, walletsWithoutSecrets };
  },
  // Settings ▸ Security (U-04): the vault's credential.
  encrypt_vault: ({ newPassphrase, grantId }, ctx) => {
    const { world } = ctx;
    if (world.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
    if (world.lock.encrypted) throw fail("vault.already_encrypted", "vault already encrypted");
    if (!credentialGrant(world, grantId)) throw fail("vault.grant_invalid", "grant invalid");
    if (newPassphrase === "") throw fail("vault.passphrase_rejected", "the passphrase is empty");
    useGrant(world, grantId);
    if (world.changeUnclear) throw fail("vault.change_unclear", "the vault may have changed");
    world.passphrase = newPassphrase;
    world.lock = { ...world.lock, quickUnlockEnrolled: false, legacyQuickUnlock: false };
    endVaultEpoch(ctx, "passphraseChange");
    world.lock = { ...world.lock, encrypted: true, failedAttempts: 0, retryAfterSecs: null };
    setLock(ctx, "locked");
    return world.lock;
  },
  change_passphrase: ({ oldPassphrase, newPassphrase }, ctx) => {
    const { world } = ctx;
    if (world.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
    if (!world.lock.encrypted) throw fail("vault.not_encrypted", "vault not encrypted");
    // DEC-134: a wrong old passphrase counts like a wrong unlock and revokes nothing. Old and new may
    // each be a PIN (change PIN, PIN ⇄ passphrase).
    if (world.phone?.recoveryUnfinished && isPinCredential(oldPassphrase) && !isPinCredential(newPassphrase)) {
      throw fail("app.device_unlock_recovery_unfinished", "finish restoring this wallet before changing its unlock method");
    }
    checkCredential(world, isPinCredential(oldPassphrase) ? { kind: "pin", pin: pinOf(oldPassphrase) } : { kind: "passphrase", passphrase: oldPassphrase }, []);
    if (newPassphrase === "") throw fail("vault.passphrase_rejected", "the passphrase is empty");
    if (isPinCredential(newPassphrase) && !isWellFormedPin(pinOf(newPassphrase))) throw fail("app.pin_rejected", "fixture: a PIN is six or four digits");
    if (world.changeUnclear) throw fail("vault.change_unclear", "the vault may have changed");
    world.passphrase = newPassphrase;
    // PIN ⇄ passphrase (Security ▸ Advanced): the new credential says which the wallet is now; a
    // passphrase drops the PIN's biometric item.
    if (world.phone) {
      world.phone.pin = isPinCredential(newPassphrase);
      if (!world.phone.pin && isPinCredential(oldPassphrase)) world.lock = { ...world.lock, quickUnlockEnrolled: false };
    }
    world.lock = { ...world.lock, quickUnlockEnrolled: false, legacyQuickUnlock: false };
    endVaultEpoch(ctx, "passphraseChange");
    return world.lock;
  },
  set_payment_authentication: ({ on, grantId }, { world }) => {
    if (world.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
    if (!world.lock.encrypted) throw fail("vault.not_encrypted", "vault not encrypted");
    if (!credentialGrant(world, grantId)) throw fail("vault.grant_invalid", "grant invalid");
    useGrant(world, grantId);
    world.paymentAuth = on;
    return null;
  },
  quick_unlock_provider: (_, { world }) => world.deviceProvider ?? null,
  device_approval_eligible: ({ purposes }, { world }) => {
    try {
      checkCredential(world, { kind: "quickUnlock" }, purposes);
      return purposes.length > 0;
    } catch {
      return false;
    }
  },
  enroll_quick_unlock: ({ grantId }, { world }) => {
    if (world.deviceAttestationError) throw fail(world.deviceAttestationError, "attestation unavailable");
    if (!world.deviceProvider) throw fail("vault.quick_unlock_unavailable", "device unavailable");
    if (!world.lock.encrypted || world.lock.state !== "unlocked" || !credentialGrant(world, grantId)) throw fail("vault.grant_invalid", "grant invalid");
    useGrant(world, grantId);
    world.lock = { ...world.lock, quickUnlockEnrolled: true, legacyQuickUnlock: false };
    return world.lock;
  },
  remove_quick_unlock: (_, { world }) => {
    world.lock = { ...world.lock, quickUnlockEnrolled: false, legacyQuickUnlock: false };
    return world.lock;
  },
  quick_unlock: (_, ctx) => {
    const { world } = ctx;
    if (world.lock.state !== "locked") throw fail("vault.credential_required", "wallet not locked");
    checkCredential(world, { kind: "quickUnlock" }, []);
    revokeGrants(world);
    world.signingUntil = null;
    setLock(ctx, "unlocked", { deviceUnlocked: true });
    return world.lock;
  },
  quick_unlock_policy: (_, { world }) => {
    // Known only with the data key, as the vault reads it (a mixing-only unlock holds it too).
    const unreadable = world.spendLimitUnreadable === true && (world.lock.state === "unlocked" || world.lock.state === "unlockedMixingOnly");
    return {
      enrolled: world.lock.quickUnlockEnrolled,
      spendLimitDuffs: unreadable ? 0 : world.spendLimitDuffs,
      passphraseMaxAgeSecs: 7 * 24 * 60 * 60,
      lastPassphraseAt: world.lastPassphraseAt ?? null,
      signingWindowOpen: windowOpen(world),
      signingWindowRemainingDuffs: windowOpen(world) && !world.spendLimitUnreadable ? Math.max(0, world.spendLimitDuffs - (world.windowCharged ?? 0)) : null,
      signingWindowSecs: world.phone ? 0 : SIGNING_WINDOW_MS / 1000,
      spendLimitUnreadable: unreadable,
    };
  },
  set_quick_unlock_spend_limit: ({ grantId, spendLimitDuffs }, { world }) => {
    if (world.lock.state === "noVault") throw fail("vault.no_vault", "no vault");
    if (!world.lock.encrypted) throw fail("vault.not_encrypted", "vault not encrypted");
    if (!SPEND_LIMITS.includes(spendLimitDuffs)) throw fail("invalid_argument", "spending limit is not one of the options");
    if (!credentialGrant(world, grantId)) throw fail("vault.grant_invalid", "grant invalid");
    useGrant(world, grantId);
    world.spendLimitDuffs = spendLimitDuffs;
    world.spendLimitUnreadable = false;
    return {
      enrolled: world.lock.quickUnlockEnrolled,
      spendLimitDuffs,
      passphraseMaxAgeSecs: 7 * 24 * 60 * 60,
      lastPassphraseAt: world.lastPassphraseAt ?? null,
      signingWindowOpen: windowOpen(world),
      signingWindowRemainingDuffs: windowOpen(world) ? Math.max(0, spendLimitDuffs - (world.windowCharged ?? 0)) : null,
      signingWindowSecs: world.phone ? 0 : SIGNING_WINDOW_MS / 1000,
      spendLimitUnreadable: false,
    };
  },
  destroy_vault: ({ credential }, ctx) => {
    const { world } = ctx;
    if (world.lock.state === "noVault") return world.lock;
    if (world.lock.walletsWithSecrets.length > 0) throw fail("vault.not_empty", "the vault still holds wallet secrets");
    if (world.lock.encrypted && credential.kind !== "passphrase" && credential.kind !== "device" && credential.kind !== "pin" && credential.kind !== "biometric") throw fail("vault.credential_required", "the passphrase is required");
    if (world.phone?.pin && credential.kind === "biometric") throw fail("app.pin_required", "fixture: Wipe takes the PIN itself");
    checkCredential(world, credential, []);
    endVaultEpoch(ctx, "passphraseChange");
    world.passphrase = "";
    if (world.phone) {
      world.phone.protected = false;
      world.phone.pin = false;
    }
    world.paymentAuth = true;
    world.lock = { ...world.lock, encrypted: false, quickUnlockEnrolled: false, legacyQuickUnlock: false, failedAttempts: 0, retryAfterSecs: null, walletsWithSecrets: [], ...(world.phone ? { replacedVaultCopies: 0 } : {}) };
    setLock(ctx, "noVault");
    return world.lock;
  },
  leases: (_, { world }) => world.leases,
  authorize: ({ purpose, walletId, credential }, { world }) => authorizeSet(world, [purpose], walletId, credential)[0],
  authorize_set: ({ purposes, walletId, credential }, { world }) => authorizeSet(world, purposes, walletId, credential),
  revoke_grant: ({ grantId }, { world }) => {
    useGrant(world, grantId);
    return null;
  },
  // NetworkSession::begin_flow: every grant checked before any is redeemed (lease/session.rs
  // `issue`): unused, the wallet's, usable by a key, one per kind, of a kind the flow allows (a
  // `platformOp`, and for "Accept and pay" a `payment` or a `spend` too; a contact payment's only one of
  // those two; the masternode flows' one `governance` or `masternodeOp`, MG-05).
  begin_flow: ({ walletId, flow, grants, source }, ctx) => {
    const { world } = ctx;
    wallet(world, walletId);
    if ((flow === "acceptAndPay" || flow === "contactPayFromBalance") && source !== null && source !== "core") {
      const feature = `${source}_contact_payment`;
      throw fail("platform.feature_off", feature, { kind: "feature", feature });
    }
    if (flow === "contactPayFromBalance" || (source !== null && flow !== "acceptAndPay"))
      throw fail("invalid_argument", "the payment source does not fit the flow");
    const kinds: GrantPurposeSpec["kind"][] =
      flow === "acceptAndPay"
        ? ["platformOp", "payment", "spend"]
        : flow === "contactPayment"
          ? ["payment", "spend"]
          : flow === "voting"
            ? ["governance"]
            : flow === "masternodeRegistration" ||
                flow === "keyChange" ||
                flow === "sharedMasternode" ||
                flow === "dissolution"
              ? ["masternodeOp"]
              : ["platformOp"];
    const found = grants.map((id) => checkGrant(world, id, walletId, kinds));
    const purposes = new Set(found.map((g) => g?.grant.purpose.kind));
    if (!found.length || found.some((g) => !g) || purposes.size !== found.length) throw grantInvalid();
    const [id, lease] = newLease(ctx, walletId, flow, found as FixtureGrant[]);
    world.flowLeases[id] = lease.id;
    return id;
  },
  // Idempotent; a lease id that does not parse is `platform.grant_invalid`. Ending a live lease
  // signals it twice, as the engine does (the owner's drop, then the table's `end`).
  end_flow: ({ lease: id }, ctx) => {
    const key = leaseKey(id);
    if (key === null) throw grantInvalid();
    const lease = ctx.world.leases.find((l) => l.id === ctx.world.flowLeases[key]);
    if (lease && lease.state.kind !== "ended") {
      const ended = setLease(ctx, { ...lease, state: { kind: "ended" }, keyExpiresInSecs: null });
      leaseChanged(ctx, ended);
    }
    return null;
  },
  dispatch_status: ({ walletId, artifact }, { world }) => {
    wallet(world, walletId);
    // The engine's DashPay::dispatch_status: a txid, a transition hash or a step id.
    if (!isCheckable(artifact)) throw fail("invalid_argument", "not a txid, transition hash or step id");
    return world.dispatch[artifact] ?? null;
  },

  // The shell (U-01): links are queued already routed (FixtureHandle.deliverLinks).
  take_links: ({ network }, { world }) => {
    if (network !== world.launch.network.dirName) throw fail("invalid_argument", `not the window's network: ${network}`);
    return world.links.splice(0).map((route) => takeSign(world, takeConnect(world, intake(world.stash, route, hasWallet(world)))));
  },
  route_link: ({ text }, { world }) => takeSign(world, takeConnect(world, connectRoute(text) ?? signRoute(text) ?? intake(world.stash, routeLink(text), hasWallet(world)))),
  // The link stash (DP5-01): its entries without their text.
  stashed_links: (_, { world }) => world.stash.map((s) => s.info),
  open_stashed_link: ({ linkId }, { world }) => {
    const i = stashIndex(world, linkId);
    if (i < 0) return null;
    const { info, route } = world.stash[i];
    if (info.kind === "invitation") return route;
    if (world.lock.state === "locked") throw fail("platform.signer_unavailable", "the vault is locked");
    world.stash.splice(i, 1);
    return route;
  },
  // DP5-02 `invitation_status` and `stash_invitation` (Join's paste, DP5-03 D14).
  invitation_status: ({ linkId }, { world }) => {
    stashIndex(world, linkId);
    return invitationOf(world, linkId);
  },
  stash_invitation: ({ link }, { world }) => {
    const route = routeLink(link);
    // invitations.rs: other text, or a link with a control character, is `InvitationError::Invalid`.
    if (route.kind !== "invitation" || /\p{Cc}/u.test(link.trim())) throw fail("invitation.invalid", "not an invitation link");
    return stashRoute(world.stash, route).id;
  },
  dismiss_stashed_link: ({ linkId }, { world }) => {
    // DP5-03 D12: the vault keeps an invitation an open claim row of any wallet holds.
    const claims = [world.dashpay, ...Object.values(world.dashpayOf ?? {})].flatMap((dp) => dp.registrations);
    const held = claims.some((r) => r.invitation?.linkId === linkId && r.phase !== "done" && !(r.phase === "failed" && r.failure?.retryable === false));
    if (held) throw fail("invalid_argument", "the invitation is in use by a claim in progress");
    const i = stashIndex(world, linkId);
    if (i >= 0) world.stash.splice(i, 1);
    return null;
  },
  shell_sync: ({ sync }, { world }) => {
    world.shellSync = sync;
    if (world.captureUnavailable && sync.secretShown) throw fail("app.screen_capture_unavailable", "unsupported: screenshots cannot be blocked here");
    return null;
  },

  // Wallets and chain
  list_wallets: (_, { world }) => world.wallets.filter((x) => !isClosed(world, x.summary.walletId)).map((x) => walletSummaryOf(world, x)),
  wallet_names: (_, { world }) =>
    world.wallets
      .filter((x) => !isClosed(world, x.summary.walletId))
      .map((x) => walletSummaryOf(world, x))
      .map(({ walletId, name, customName, dpnsUsername }) => ({ walletId, name, customName, dpnsUsername })),
  wallet_info: ({ walletId }, { world }) => walletSummaryOf(world, wallet(world, walletId)),
  balance: ({ walletId }, { world }) => wallet(world, walletId).summary.balances,
  wallet_scan_height: ({ walletId }, { world }) => {
    const w = wallet(world, walletId);
    if (w.scanHeight !== undefined) return w.scanHeight;
    return world.sync.caughtUp ? world.sync.tipHeight : null;
  },
  import_wallet: ({ mnemonic, options }, ctx) => importWallet(ctx, mnemonic, options.name),
  sync_status: (_, { world }) => world.sync,
  payment_sync: (_, { world }) => {
    if (world.paymentSync === "unread") throw fail("internal", "[fixture engine] the sync could not be asked");
    return world.paymentSync ?? "ready";
  },
  history_page: ({ walletId, request }, { world }) => historyPage(wallet(world, walletId).rows, request),
  export_history_csv: ({ walletId, filter, sort, unit, utcOffsetSecs }, { world }) => historyCsv(wallet(world, walletId).rows, filter, sort, unit, utcOffsetSecs),
  // The rows a `newTransactions` event names, in dash-qt's popup shape.
  tx_notices: ({ walletId, txids }, { world }) =>
    wallet(world, walletId)
      .rows.filter((r) => txids.includes(r.txid))
      .map((r) => ({
        txid: r.txid,
        recordIndex: r.recordIndex,
        amount: r.amount,
        timestamp: r.timestamp,
        txType: r.txType,
        address: r.address,
        label: r.label,
        coinjoinInternal: r.txType === "coinJoinMixing" || r.txType === "coinJoinCollateralPayment" || r.txType === "coinJoinMakeCollaterals" || r.txType === "coinJoinCreateDenominations",
      })),
  // The engine's notices of payments dropped because what they spent was never valid: those whose
  // coins are back, not dismissed, one per payee, without the fee.
  dropped_notices: ({ walletId }, { world }) => {
    const w = wallet(world, walletId);
    return w.rows
      .filter((r) => r.status.dropped?.cause === "invalidSource" && r.status.dropped.state.kind === "released" && r.category === "sent" && !w.droppedSeen?.includes(r.txid))
      .map((r) => ({
        txid: r.txid,
        recordIndex: r.recordIndex,
        amount: Math.abs(r.amount) - (r.recordIndex === 0 ? (r.fee ?? 0) : 0),
        timestamp: r.timestamp,
        address: r.address,
        label: r.label,
        counterparty: r.counterparty ?? null,
      }));
  },
  dismiss_dropped_notices: ({ walletId, txids }, { world }) => {
    const w = wallet(world, walletId);
    w.droppedSeen = [...new Set([...(w.droppedSeen ?? []), ...txids])];
    return null;
  },
  tx_detail: ({ walletId, txid }, { world }) => {
    const row = wallet(world, walletId).rows.find((r) => r.txid === txid);
    if (!row) throw fail("tx_not_found", `transaction not found: ${txid}`);
    return txDetails(row);
  },
  // The app's window network, never an argument. Regtest and devnet have no Insight page.
  open_tx_in_explorer: ({ txid }, { world }) => {
    const kind = world.launch.network.kind;
    if (kind === "regtest" || kind === "devnet") throw fail("invalid_argument", "this network has no block explorer");
    if (!/^[0-9a-f]{64}$/.test(txid)) throw fail("invalid_argument", "txid is not 64 lowercase hex");
    world.explorerOpened = [...(world.explorerOpened ?? []), txid];
    return null;
  },

  // DashPay: identities and registration
  dashpay_status: ({ walletId }, { world }) => dashpay(world, walletId).status,
  // A pass is asked for; the fixture's world is always past it.
  dashpay_sync_soon: () => null,
  dashpay_startup: ({ walletId }, { world }) => dashpay(world, walletId).startup,
  // DashPay::sync_status (startup.rs): the bring-up, its contact-crypto queue, the loops and the
  // session's quorum source (DP6-03).
  dashpay_sync_status: ({ walletId }, { world }) => {
    const d = dashpay(world, walletId);
    if (d.syncStatusFails) throw fail("storage", "the fixture's sync read failed");
    return {
      startup: d.startup.startup,
      lastPass: d.lastPass ?? null,
      pendingContactCrypto: d.startup.contactAccountsPending,
      contactsPaused: d.contactsPaused ?? false,
      loops: fixtureLoops(world.sync.running),
      quorumSource: world.trust.source,
      platformEnabled: true,
      addresses: d.addresses ?? "done",
    };
  },
  quorum_source: (_, { world }) => world.trust.source,
  trusted_quorums_only: (_, { world }) => world.trust.trustedOnly,
  identities: ({ walletId }, { world }) => dashpay(world, walletId).identities,
  main_name: ({ walletId, identity }, { world }) =>
    dashpay(world, walletId, identity).identities.find((i) => i.identity === identity)!.mainName,
  // DashPay::registration_quote (registration.rs `plan`): the label's rules, the funding kinds this
  // build takes, then the lock floor for the name's kind (contested 0.25, else 0.03 Dash) and a
  // fee for the wallet's coins. The fixture's contested quote reads no contenders.
  registration_quote: ({ walletId, request }, { world }) => {
    dashpay(world, walletId);
    const { label, funding } = request;
    checkRegistration(request);
    // A claim (DP5-02 §3): the invitation pays it all, so nothing in duffs.
    if (funding.kind === "invitation") {
      const plan = claimPlan(world, dashpay(world, walletId), request);
      const held = plan.status.kind === "valid" ? plan.status.fundingDuffs : 0;
      return {
        contested: checkUsername(label).contested,
        lockDuffs: held,
        feeDuffs: 0,
        totalDuffs: 0,
        remainingCredits: String(BigInt(held * 1000) - plan.credits),
        writesCredits: String(plan.credits),
        availableDuffs: 0,
        tooManyCoins: false,
        grant: { maxDuffs: 0, maxCredits: String(plan.credits) },
        readiness: null,
        platform: null,
      };
    }
    if (funding.kind === "faucetAssetLock") throw fail("platform.feature_off", "faucet", { kind: "feature", feature: "faucet" });
    if (funding.kind === "shielded") {
      // Settings can turn a username paid from the Shielded balance off.
      if (!isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.shieldedRegistration)) throw shieldedOff();
      const spendsOff = shieldedSpendsOff(world);
      if (spendsOff) throw spendsOff;
      if (world.pending.shielded?.quoteHangs) return new Promise(() => undefined) as never;
      return shieldedQuote(label, world.pending.shielded, request.temporaryLabel);
    }
    if (funding.kind === "existingIdentity") return existingNameQuote(dashpay(world, walletId), request);
    if (funding.kind === "platformAddresses") return platformQuote(label, world.pending.platform, !isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.platformRegistration), dashpay(world, walletId), request.temporaryLabel);
    if (funding.kind === "coreBalance" && wallet(world, walletId).coins.some(refusesFunding)) throw fail("registration.coins_locked", "coins locked");
    const { contested, lockDuffs } = costs(label, request.temporaryLabel);
    const { feeDuffs, totalDuffs, refusal } = lockPaidBy(wallet(world, walletId), lockDuffs);
    const credits = request.identityOnly ? CREATE_CREDITS : newNamesCost(label, request.temporaryLabel).credits;
    return {
      contested,
      lockDuffs,
      feeDuffs,
      totalDuffs,
      remainingCredits: String(BigInt(lockDuffs * 1000) - credits),
      writesCredits: String(credits),
      availableDuffs: funding.kind === "coreBalance" ? fundable(wallet(world, walletId)) : 0,
      tooManyCoins: funding.kind === "coreBalance" && refusal !== null,
      // D30: one duff past the total for a lock, the identity step's proof authority (registration.rs).
      grant: { maxDuffs: funding.kind === "coreBalance" ? totalDuffs + 1 : totalDuffs, maxCredits: String(credits) },
      readiness: null,
      platform: null,
    };
  },
  search_users: ({ walletId, prefix, limit }, { world }) => {
    const dp = dashpay(world, walletId);
    if (dp.searchOffline) throw fail("platform.unavailable", "DAPI did not answer");
    return dp.directory
      .filter((u) => u.username.startsWith(prefix.trim().toLowerCase()))
      .slice(0, limit)
      .map((u) => ({ ...u, relation: relationOf(dp, u.identity) }));
  },
  resolve_user: ({ walletId, username }, ctx) => {
    const dp = dashpay(ctx.world, walletId);
    const { [username.trim()]: _, ...others } = dp.provedNames ?? {};
    dp.provedNames = others;
    const hit = lookup(dp, username);
    const take = () => takeName(ctx, walletId, dp, username, hit?.identity ?? null);
    if (hit) dp.provedNames = { ...others, [username.trim()]: hit.identity };
    if (ctx.whenAnswered) ctx.whenAnswered(take);
    else take();
    return hit;
  },

  // DashPay: contacts
  dashpay_contacts: ({ walletId, identity, query }, { world }) => contactList(dashpay(world, walletId, identity), query),
  dashpay_contact: ({ walletId, identity, contact: id }, { world }) =>
    dashpay(world, walletId, identity).contacts.find((c) => c.summary.contact === id) ?? null,
  dashpay_pending_setup_count: ({ walletId }, { world }) =>
    dashpay(world, walletId).contacts.filter((c) => c.summary.channel === "setupPending").length,
  dashpay_eligibility: ({ walletId, identity, contact: id }, { world }) => eligibility(dashpay(world, walletId, identity), identity, id),
  // DashPay::send_request (requests.rs `send`), in the engine's order: the ids, the scan's claim,
  // the identity, eligibility, its credits, then the grant (`writeLease`), consumed only once the
  // write goes out; from there the scan is spent. The request is a new outgoing one, `pending`.
  // The contact shows by the `username` it was added by, or a contested name it holds
  // (contact_names.rs `pick`).
  dashpay_send_request: ({ walletId, identity, to, scan, username, grant }, ctx) => {
    const { world } = ctx;
    const dp0 = dashpay(world, walletId);
    if (username !== null && !dpnsUsernameValid(username.trim().replace(/\.dash$/i, ""))) throw fail("invalid_argument", "not a username");
    if (!isIdentityId(identity) || !isIdentityId(to)) throw fail("invalid_argument", "not an identity id");
    let claim: FixtureScan | undefined;
    if (scan !== null) {
      claim = dp0.scans.find((x) => x.id === scan && !x.spent);
      if (!claim) throw fail("contact.scan_expired", "scan expired");
      if (claim.recipient !== to) throw fail("invalid_argument", "the scan is for another identity");
    }
    const dp = dashpay(world, walletId, identity);
    const reason = eligibility(dp, identity, to);
    if (reason !== "ok") throw fail("contact.ineligible", `contact ineligible: ${reason}`, { kind: "ineligible", reason });
    const me = dp.identities.find((i) => i.identity === identity)!;
    const available = me.balance ?? "0";
    if (BigInt(available) < CONTACT_REQUEST_CREDITS)
      throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(CONTACT_REQUEST_CREDITS), available });
    // The claim needs a minute left once the grant is in (`SCAN_MARGIN_SECS`).
    const consume = writeLease(ctx, walletId, grant, ["contactRequest"], CONTACT_REQUEST_CREDITS);
    if (claim && claim.expiresAt <= secs(FIXTURE_NOW) + SCAN_MARGIN_SECS) throw fail("contact.scan_expired", "scan expired");
    consume();
    if (claim) claim.spent = true;
    const hit = dp.directory.find((u) => u.identity === to)!;
    const usernames = namesOf(dp, to);
    const shown = (otherwise: string | null) => pickName(usernames, username) ?? otherwise;
    const createdAt = FIXTURE_NOW.getTime();
    const since = Math.floor(createdAt / 1000);
    // An ignored sender's request is in: the library joins the two (`established`).
    const ignored = dp.contacts.find((c) => c.summary.contact === to);
    if (ignored) {
      dp.requestTimes[to] = { incoming: dp.requestTimes[to]?.incoming ?? null, outgoing: createdAt };
      if (username !== null) ignored.summary.username = shown(ignored.summary.username);
      Object.assign(ignored.summary, { relation: "contact", hidden: false, channel: "ready", lastActivityAt: since });
      ignored.requestSentAt = since;
      contactsChanged(ctx, walletId, identity);
      return { kind: "established", request: String(createdAt) };
    }
    dp.requestTimes[to] = { incoming: null, outgoing: createdAt };
    dp.contacts.push({
      summary: {
        contact: to,
        username: shown(hit.username),
        displayName: hit.displayName,
        alias: null,
        relation: "pendingOutgoing",
        hidden: false,
        channel: "notEstablished",
        since,
        lastActivityAt: since,
        unverified: hit.unverified,
      },
      profile: null,
      privateDetails: { alias: null, note: null, hidden: false },
      publishState: "local",
      requestSentAt: since,
      requestReceivedAt: null,
      paymentLock: null,
      usernames,
    });
    contactsChanged(ctx, walletId, identity);
    return { kind: "pending", request: String(createdAt) };
  },
  // DashPay::accept_request (requests.rs `accept`), in the engine's order: the ids, itself, the
  // identity, a contact already, their request, its DashPay keys, its credits, then the grant
  // (`writeLease`), consumed only once the write goes out. The request it returns is the
  // `$createdAt` (decimal ms) of the reverse request it writes (journal.rs `request_ref`).
  dashpay_accept_request: ({ walletId, identity, from, grant }, ctx) => {
    const { world } = ctx;
    wallet(world, walletId);
    if (!isIdentityId(identity) || !isIdentityId(from)) throw fail("invalid_argument", "not an identity id");
    if (from === identity) throw fail("contact.self", "contact is the identity itself");
    const dp = dashpay(world, walletId, identity);
    const me = dp.identities.find((i) => i.identity === identity)!;
    const c = dp.contacts.find((x) => x.summary.contact === from);
    if (c?.summary.relation === "contact") throw fail("contact.already_contact", "already a contact");
    if (c?.summary.relation !== "pendingIncoming") throw fail("invalid_argument", "no contact request from this identity");
    if (dp.privateRequests?.includes(from)) throw privateRequest();
    if (!me.hasDashpayKeys) throw fail("contact.ineligible", "contact ineligible: NoDashPayKeys", { kind: "ineligible", reason: "noDashPayKeys" });
    // The engine reads the balance from Platform; the fixture's summary is its copy.
    const quote = CONTACT_REQUEST_CREDITS;
    const available = me.balance ?? "0";
    if (BigInt(available) < quote) throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(quote), available });
    writeLease(ctx, walletId, grant, ["accept", "acceptAndPay"], quote)();
    const createdAt = FIXTURE_NOW.getTime();
    dp.requestTimes[from] = { incoming: dp.requestTimes[from]?.incoming ?? null, outgoing: createdAt };
    const since = Math.floor(createdAt / 1000);
    c.summary = { ...c.summary, relation: "contact", channel: "setupPending", since };
    c.requestSentAt = since;
    contactsChanged(ctx, walletId, identity);
    return { kind: "established", request: String(createdAt) };
  },
  // An ignore drops the request and mutes the sender: their unread rows are marked read.
  dashpay_ignore_contact: ({ walletId, identity, contact: id }, ctx) => {
    const c = contact(ctx.world, walletId, identity, id);
    c.summary = { ...c.summary, relation: "ignored" };
    contactsChanged(ctx, walletId, identity);
    markRead(ctx, walletId, dashpay(ctx.world, walletId), identity, Number.MAX_SAFE_INTEGER, id);
    return null;
  },
  // The request is back at once: platform-wallet refetches it on its next sweep, which the
  // fixture's world is always past. The sender's rows stay read.
  dashpay_unignore_contact: ({ walletId, identity, contact: id }, ctx) => {
    const c = contact(ctx.world, walletId, identity, id);
    c.summary = { ...c.summary, relation: "pendingIncoming" };
    contactsChanged(ctx, walletId, identity);
    return null;
  },
  // DashPay::set_private_details (DP2-04, m4 §2.4): established contacts only; trimmed, blank is
  // none; fewer than two contacts defer the publish; without a grant an edit of published details
  // needs one and is not saved; with one, unchanged published details send nothing.
  dashpay_set_private_details: ({ walletId, identity, contact: id, details, grant }, ctx) => {
    if (id === identity) throw fail("contact.self", "contact is the identity itself");
    // The size first, then the relation, as the engine checks them.
    const clean = (v: string | null) => v?.trim() || null;
    const d: PrivateContactDetails = { alias: clean(details.alias), note: clean(details.note), hidden: details.hidden };
    const bytes = new TextEncoder().encode(JSON.stringify({ alias: d.alias, note: d.note })).length;
    if (bytes > DETAILS_MAX_BYTES)
      throw fail("contact.details_too_long", "contact details too long", { kind: "size", bytes, max: DETAILS_MAX_BYTES });
    const c = contact(ctx.world, walletId, identity, id);
    if (c.summary.relation !== "contact") throw fail("invalid_argument", "not a contact of this identity");
    const dp = dashpay(ctx.world, walletId, identity);
    const same = JSON.stringify(d) === JSON.stringify(c.privateDetails);
    const save = (state: ContactDetailInfo["publishState"]) => {
      c.privateDetails = d;
      c.publishState = state;
      c.summary = { ...c.summary, alias: d.alias, hidden: d.hidden };
      contactsChanged(ctx, walletId, identity);
      return state;
    };
    if (dp.contacts.filter((x) => x.summary.relation === "contact").length < 2) return save("deferredUntilTwoContacts");
    if (grant === null) {
      if (c.publishState === "published" && !same) throw fail("platform.needs_grant", "needs a grant", { kind: "needsGrant", purpose: "credits" });
      return save(c.publishState === "published" ? "published" : "local");
    }
    if (same && c.publishState === "published") return "published";
    const me = dp.identities.find((i) => i.identity === identity)!;
    if (!me.hasDashpayKeys) throw fail("contact.ineligible", "contact ineligible: NoDashPayKeys", { kind: "ineligible", reason: "noDashPayKeys" });
    if (BigInt(me.balance ?? "0") < DOCUMENT_10K_CREDITS)
      throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(DOCUMENT_10K_CREDITS), available: me.balance ?? "0" });
    writeLease(ctx, walletId, grant, ["privateDetails"], DOCUMENT_10K_CREDITS)();
    return save("published");
  },
  contact_payment_lock: ({ walletId, identity, contact: id }, { world }) => contact(world, walletId, identity, id).paymentLock,
  // DashPay::resolve_payment_lock (DP3-01 D9): no lock is `invalid_argument`; `World.send.lockEvidence`
  // answers when set, else a payment the fixture handed over is `sent` and any other `unknown`.
  // `sent` and `notSent` clear the lock.
  resolve_contact_payment_lock: ({ walletId, identity, contact: id }, ctx) => {
    const c = contact(ctx.world, walletId, identity, id);
    if (!c.paymentLock) throw fail("invalid_argument", "no payment lock for this contact");
    const found = ctx.world.send.lockEvidence ?? (ctx.world.send.sent[c.paymentLock.txid] || payoutSettled(ctx.world, c.paymentLock.reference) ? "sent" : "unknown");
    if (found !== "unknown") sendDeps.setPaymentLock(ctx, walletId, { identity, contact: id }, null);
    return found;
  },
  frequent_contacts: ({ walletId, identity, limit }, { world }) => frequent(dashpay(world, walletId, identity), limit),
  // DashPay::contact_activity (DP3-02): the ids, itself, the identity's wallet, then the page; a
  // contact never paid is an empty page.
  contact_activity: ({ walletId, identity, contact: id, cursor, filter }, { world }) => {
    wallet(world, walletId);
    if (!isIdentityId(identity) || !isIdentityId(id)) throw fail("invalid_argument", "not an identity id");
    if (id === identity) throw fail("contact.self", "contact is the identity itself");
    const dp = dashpay(world, walletId, identity);
    try {
      return activityPage(dp.activity[id] ?? [], cursor, filter, id);
    } catch {
      throw fail("invalid_argument", "not a cursor of this query");
    }
  },
  // DashPay::enable_dashpay_keys (DP2-02): nothing missing sends nothing and leaves the grant;
  // else the balance against the quote, the grant, then the identity has its keys.
  dashpay_enable_keys: ({ walletId, identity, grant }, ctx) => {
    const dp = dashpay(ctx.world, walletId, identity);
    const me = dp.identities.find((i) => i.identity === identity)!;
    if (me.hasDashpayKeys) return null;
    if (BigInt(me.balance ?? "0") < KEY_UPDATE_CREDITS)
      throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(KEY_UPDATE_CREDITS), available: me.balance ?? "0" });
    writeLease(ctx, walletId, grant, ["enableDashPayKeys"], KEY_UPDATE_CREDITS)();
    dp.identities = dp.identities.map((i) => (i.identity === identity ? { ...i, hasDashpayKeys: true } : i));
    ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "identities" } });
    return null;
  },
  // DashPay::grant_request (flows.rs): only an empty identity is refused; `registerName` is the
  // name's credits (registration.ts), including the contest fund for contested labels.
  grant_request: ({ identity, action }) => {
    if (!identity.trim()) throw fail("invalid_argument", "identity is empty");
    const credits =
      action.kind === "registerName" ? registerNameCredits(action.label) : action.kind === "marketplacePurchase" ? BigInt(action.price) + DOCUMENT_10K_CREDITS : GRANT_CREDITS[action.kind];
    return { maxDuffs: 0, maxCredits: String(credits) };
  },
  credits_cost_table: ({ walletId }, { world }) => {
    wallet(world, walletId);
    return COST_TABLE;
  },
  // DashPay::my_user_link (users.rs): the identity's main name as iOS's link; none is
  // `contact.no_username`, names being updated or not yet checked `platform.unavailable`.
  dashpay_my_user_link: ({ walletId, identity }, { world }) => {
    const me = dashpay(world, walletId, identity).identities.find((i) => i.identity === identity)!;
    if (me.namesUpdating || me.namesCheck !== null) throw fail("platform.unavailable", "names are being updated");
    if (!me.mainName) throw fail("contact.no_username", "the identity has no username");
    return userLinkText(identity, me.mainName);
  },
  // DashPay::verify_scanned (users.rs): a user link must name the identity that owns its username
  // now; a DIP-15 code must not have expired (checked before any query), and its username must
  // exist. Anything else is `invalid_argument`, which never quotes the text. The fixture's `dapk`
  // is its expiry in UNIX seconds, not the 38-byte key blob.
  dashpay_verify_scanned: ({ walletId, text }, { world }) => {
    const dp = dashpay(world, walletId);
    const link = parseUserLink(text);
    if (link) {
      const hit = lookup(dp, link.username);
      if (hit?.identity !== link.identity) throw fail("contact.scan_unverified", "the scanned code could not be verified");
      return scanned(hit, { kind: "userLink" });
    }
    const code = parseContactCode(text);
    if (!code) throw fail("invalid_argument", "text: no contact code");
    if (code.expiresAt <= secs(FIXTURE_NOW)) throw fail("contact.scan_expired", "scan expired");
    const hit = lookup(dp, code.username);
    if (!hit) throw fail("contact.scan_unverified", "the scanned code could not be verified");
    const id = `scan-${dp.scans.length + 1}`;
    dp.scans.push({ id, recipient: hit.identity, expiresAt: code.expiresAt, spent: false });
    return scanned(hit, { kind: "autoAcceptClaim", scan: id, expiresAt: code.expiresAt });
  },
  dashpay_profile: ({ walletId, identity }, { world }) =>
    dashpay(world, walletId, identity).identities.find((i) => i.identity === identity)!.profile,
  // DP4-02: an own identity's picture shows with the toggle off too (from the engine's cache),
  // another user's only once they are a contact (D44).
  // Each read is counted by identity, so a spec can tell the renderer asked nothing (D13).
  dashpay_avatar: ({ walletId, identity, size }, { world }) => {
    const dp = dashpay(world, walletId);
    const reads = (dp.avatarReads ??= {});
    reads[identity] = (reads[identity] ?? 0) + 1;
    const own = dp.identities.some((i) => i.identity === identity);
    const shown = own || ((world.loadContactPictures ?? true) && dp.contacts.some(({ summary: c }) => c.contact === identity && c.relation === "contact" && !c.hidden));
    const png = shown ? dp.avatars?.[identity] : undefined;
    return png === undefined ? null : { png, size };
  },
  dashpay_tip_addresses: ({ walletId, identity, username }, { world }) => {
    const dp = dashpay(world, walletId);
    if (dp.searchOffline || (username && !dp.directory.some(u => u.identity === identity && u.username === username)))
      throw fail("platform.proof_invalid", "could not verify tip recipient");
    return dp.tips?.[identity] ?? { revision: "", core: null, platform: null, shielded: null };
  },
  dashpay_preview_tip_address: previewTip,
  dashpay_update_tip_address: ({ walletId, identity, change, grant }, ctx) => {
    const dp = dashpay(ctx.world, walletId, identity);
    const tips = dp.tips ??= {};
    const current = tips[identity] ?? { revision: "", core: null, platform: null, shielded: null };
    if (current.revision !== change.revision) throw fail("profile.conflict", "stale tip address revision");
    const w = wallet(ctx.world, walletId);
    if (change.address && change.address !== previewTip({ walletId, identity, kind: change.kind }, ctx))
      throw fail("invalid_argument", "receive address changed");
    // As the engine, before the approval is used.
    if (change.address && change.kind === "platform" && ctx.world.pending.platform?.preCheck === "rulesUnsupported") throw fail("credits.rules_unsupported", "newer rules");
    writeLease(ctx, walletId, grant, ["profileEdit"], DOCUMENT_10K_CREDITS)();
    if (change.address && change.kind === "core") (w.receive.tipIndices ??= []).push(++w.receive.issued);
    if (change.address && change.kind === "platform") dp.platformTipIndex = (dp.platformTipIndex ?? 0) + 1;
    tips[identity] = { ...current, [change.kind]: change.address, revision: String(Number(current.revision) + 1) };
    ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "identities" } });
    return null;
  },
  // DashPay::unowned_tip_addresses: `unowned` marks the kinds of an own profile whose address is not the wallet's.
  dashpay_unowned_tip_addresses: ({ walletId, identity }, { world }) => {
    const dp = dashpay(world, walletId);
    const published = dp.tips?.[identity] ?? { revision: "", core: null, platform: null, shielded: null };
    const only = (kind: TipKindName) => (dp.unowned?.[identity]?.includes(kind) ? published[kind] : null);
    return { revision: published.revision, core: only("core"), platform: only("platform"), shielded: only("shielded") };
  },
  dashpay_replace_tip_addresses: ({ walletId, identity, changes, grant }, ctx) => {
    const dp = dashpay(ctx.world, walletId, identity);
    const tips = dp.tips ??= {};
    const current = tips[identity] ?? { revision: "", core: null, platform: null, shielded: null };
    if (changes.length === 0) throw fail("invalid_argument", "no address to publish");
    if (changes.some((c) => c.revision !== current.revision)) throw fail("profile.conflict", "stale tip address revision");
    if (changes.some((c) => c.address !== null && c.address !== previewTip({ walletId, identity, kind: c.kind }, ctx))) throw fail("invalid_argument", "receive address changed");
    writeLease(ctx, walletId, grant, ["profileEdit"], DOCUMENT_10K_CREDITS)();
    const next = { ...current, revision: String(Number(current.revision) + 1) };
    const { receive } = wallet(ctx.world, walletId);
    for (const { kind, address } of changes) {
      if (address && kind === "core") (receive.tipIndices ??= []).push(++receive.issued);
      if (address && kind === "platform") dp.platformTipIndex = (dp.platformTipIndex ?? 0) + 1;
      next[kind] = address;
    }
    tips[identity] = next;
    const left = (dp.unowned?.[identity] ?? []).filter((kind) => !changes.some((c) => c.kind === kind));
    if (dp.unowned) dp.unowned[identity] = left;
    ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "identities" } });
    return null;
  },
  dashpay_profile_limits: () => PROFILE_LIMITS,
  // DashPay::update_profile (DP4-01): texts trimmed and counted in characters, the candidate,
  // nothing changed sends nothing, a baseline Platform no longer shows is a conflict, an empty
  // profile, then the balance and the grant; Platform's profile and the thumbnail follow.
  dashpay_update_profile: ({ walletId, identity, edit, grant }, ctx) => {
    const dp = dashpay(ctx.world, walletId, identity);
    const me = dp.identities.find((i) => i.identity === identity)!;
    const text = (field: ProfileFieldName, value: string | null, max: number) => {
      const t = value?.trim() ?? "";
      const length = Array.from(t).length;
      if (length > max) throw fail("profile.too_long", `fixture: ${field} over its maxLength`, { kind: "profileTooLong", field, length, max });
      return t || null;
    };
    const displayName = text("displayName", edit.displayName, PROFILE_LIMITS.displayNameMax);
    const publicMessage = text("publicMessage", edit.publicMessage, PROFILE_LIMITS.publicMessageMax);
    const set = edit.avatar.kind === "set" ? published(dp, edit.avatar.candidate) : null;
    const held = me.profile;
    const picture =
      edit.avatar.kind === "keep"
        ? { avatarUrl: held?.avatarUrl ?? null, avatarHash: held?.avatarHash ?? null, avatarFingerprint: held?.avatarFingerprint ?? null }
        : { avatarUrl: set?.url ?? null, avatarHash: set?.hash ?? null, avatarFingerprint: set?.fingerprint ?? null };
    const wanted: DashPayProfile = { displayName, publicMessage, ...picture, updatedAt: null };
    const empty = Object.values(wanted).every((v) => v === null);
    if (sameProfile(held, empty ? null : wanted)) return null;
    if (edit.baseline && !sameProfile(edit.baseline.profile, held))
      throw fail("profile.conflict", "profile changed since it was read", { kind: "profileConflict", current: held ? { ...held, updatedAt: null } : null });
    if (empty) throw fail("profile.empty", "profile empty");
    if (BigInt(me.balance ?? "0") < DOCUMENT_10K_CREDITS)
      throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(DOCUMENT_10K_CREDITS), available: me.balance ?? "0" });
    const write = writeLease(ctx, walletId, grant, ["profileEdit"], DOCUMENT_10K_CREDITS);
    if (dp.profileSaveFailures) {
      dp.profileSaveFailures -= 1;
      throw fail("platform.unavailable", "platform unavailable: no DAPI node answered");
    }
    write();
    const updatedAt = (held?.updatedAt ?? FIXTURE_NOW.getTime()) + 60_000;
    dp.identities = dp.identities.map((i) => (i.identity === identity ? { ...i, profile: { ...wanted, updatedAt } } : i));
    const avatars = { ...dp.avatars };
    if (set) avatars[identity] = set.png;
    else if (edit.avatar.kind === "remove") delete avatars[identity];
    dp.avatars = avatars;
    ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "identities" } });
    return null;
  },
  // DashPay::prepare_avatar (DP4-02) as DP4-03 D19 plays it: every source is recorded (with its
  // crop); only https URLs are fetched, and one with `missing` is not there, `.webp` is not a
  // format, `huge` is too large; a Gravatar for `nobody@…` has none; a file is sniffed and sized,
  // and a PNG's or GIF's crop must lie inside it. Each preview is AVATAR_PNG.
  dashpay_prepare_avatar: ({ walletId, source }, { world }) => {
    const dp = dashpay(world, walletId);
    const pictures = (dp.pictures ??= { upload: false, candidates: [], prepares: [] });
    pictures.prepares.push(source);
    let url: string | null = null;
    if (source.kind === "url") {
      if (!/^https:\/\/[^/\s]+/.test(source.url)) throw fail("invalid_argument", "url: not https");
      if (source.url.includes("missing")) throw fail("avatar.fetch_failed", "fetch failed: 404");
      if (source.url.endsWith(".webp")) throw fail("avatar.unsupported", "unsupported image format");
      if (source.url.includes("huge")) throw fail("avatar.too_large", "image too large");
      url = source.url;
    } else if (source.kind === "gravatar") {
      if (!/^[^@\s]+@[^@\s]+$/.test(source.email)) throw fail("invalid_argument", "invalid argument: not an e-mail address");
      if (source.email.startsWith("nobody@")) throw fail("avatar.fetch_failed", "fetch failed: 404");
      url = `https://gravatar.com/avatar/fixture-${pictures.prepares.length}?s=400&d=404`;
    } else {
      const bytes = atob(source.bytes);
      if (bytes.length > MAX_FILE_BYTES) throw fail("avatar.too_large", "image too large");
      const head = Array.from(bytes.slice(0, 4), (c) => c.charCodeAt(0));
      const known = [[0x89, 0x50, 0x4e, 0x47], [0xff, 0xd8, 0xff], [0x47, 0x49, 0x46, 0x38]].some((m) => m.every((b, i) => head[i] === b));
      if (!known) throw fail("avatar.unsupported", "unsupported image format");
      const size = pictureSize(bytes);
      const c = source.crop;
      if (size && c && !(c.width > 0 && c.height > 0 && c.x + c.width <= size[0] && c.y + c.height <= size[1]))
        throw fail("invalid_argument", `the crop is outside the ${size[0]} x ${size[1]} picture`);
    }
    const n = pictures.candidates.length + 1;
    const id = `avatar-${n}`;
    pictures.candidates.push({ id, url, png: AVATAR_PNG, hash: n.toString(16).padStart(2, "0").repeat(32), fingerprint: "c3".repeat(8) });
    return { id, preview: { png: AVATAR_PNG, size: "large" }, url, needsUpload: url === null };
  },
  dashpay_avatar_upload_available: ({ walletId }, { world }) => dashpay(world, walletId).pictures?.upload ?? false,
  // DashPay::upload_avatar (DP4-02 D2): unconfigured unless a scenario has a host; an unknown
  // candidate, or one with a URL, is `invalid_argument`.
  dashpay_upload_avatar: ({ walletId, candidate }, { world }) => {
    const pictures = dashpay(world, walletId).pictures;
    if (!pictures?.upload) throw fail("avatar.upload_unconfigured", "no upload service configured");
    const c = pictures.candidates.find((x) => x.id === candidate);
    if (!c) throw fail("invalid_argument", `invalid argument: ${CANDIDATE_GONE[0]}`);
    if (c.url !== null) throw fail("invalid_argument", "invalid argument: the avatar candidate already has a URL");
    c.url = `https://i.imgur.com/fixture-${c.id}.png`;
    return c.url;
  },
  load_contact_pictures: (_, { world }) => world.loadContactPictures ?? true,
  set_load_contact_pictures: ({ on }, { world }) => {
    world.loadContactPictures = on;
    return null;
  },

  // DashPay: notifications (the bell, above).
  dashpay_events: ({ walletId, identity, cursor, limit }, { world }) => eventPage(bell(world, walletId, identity), identity, cursor, limit),
  dashpay_unread_count: ({ walletId, identity }, { world }) =>
    bell(world, walletId, identity).journal.filter((r) => r.identity === identity && r.readAt === null).length,
  dashpay_mark_read: ({ walletId, identity, upTo }, ctx) => {
    markRead(ctx, walletId, bell(ctx.world, walletId, identity), identity, upTo);
    return null;
  },
};

/** A registration run's steps, where the network would answer (FixtureHandle's
 * `advanceRegistration` and `failRegistration`). */
export const registrationRun = {
  advance: (ctx: Ctx, walletId: string, draft: string) => advance(ctx, walletId, draft, { dashpay, setLease }),
  fail: (ctx: Ctx, walletId: string, draft: string, code: string, retryable: boolean) => failRun(ctx, walletId, draft, code, retryable, { dashpay, setLease }),
};
