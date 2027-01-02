// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// Username registration in the fixture (DP1-09): the engine's DP1-02 flow and DP1-03 names as
// the wizard reaches them. A start writes a funded row and broadcasts one asset lock
// (`DashPayWorld.assetLocks` counts them, so a test proves a resume sends none); the run then
// moves one step per `advance`, which a test calls where the network would answer. A run lives in
// the session (`DashPayWorld.runs`) under its lease: a relaunch (`restarted`) drops it with every
// grant and lease, and a lock or passphrase change revokes the lease and parks it; the row then
// waits for the user again (`unlock` or `authorize`) until `resume_registration`.
// An invitation's claim (DP5-02, DP5-03 D17) is a row of its own kind: no asset lock and no duffs,
// its identity the claim's answer (the link wiped then), and the request to the inviter at the
// end, refused when `DashPayWorld.requestRefusal` says so. `World.invitations` sets a stashed
// invitation's status; one not set there is valid, from Bob.
// A start from the Platform balance (C-funding F4) stores its plan (`DashPayWorld.platformPlans`)
// and writes a row that commits nothing until its create; `DashPayWorld.platformCreates` says what
// each create comes to.
// A temporary name beside a contested label (D4 reversed) is priced with it and registered right
// after its contest starts, unless `DashPayWorld.temporaryRefused`.
// Not modelled: profiles (F2), the funding's coin selection and its debit
// from the balance, InstantSend timeouts, and proofs (a resumed `fundingSent` row waits for its
// InstantSend lock again).

import type { AppError, AppEvent } from "../api/generated/commands";
import type { FlowKindName, IdentitySummary, InvitationInviter, InvitationStatus, Lease, NameAvailability, NetworkKind, RegistrationFailure, RegistrationPhaseName, RegistrationRequest, RegistrationStatus, RegistrationQuote, RegistrationWaitName, ShieldedCheckName, ShieldedReadiness, UsernameCheck } from "../api/generated/types";
import { isExistingNamePair, onlyLocalCompletionRemains } from "../dashpay/registration";
import { EXP, experimentalOverride, isExperimentalEnabled } from "../settings/experimental";
import type { UsernameRuleName } from "../api/generated/types";
import { IDENTITY, type DashPayWorld } from "./dashpay";
import type { Ctx, Handlers } from "./handlers";
import { finishRestored, reportOf } from "./recovery";
import { isHeldOp } from "../platform/move";
import { fundingHeld, paysALock, refusesFunding } from "./send";
import type { PlatformWorld } from "./pending";
import type { FixtureGrant, FixtureWallet, World } from "./scenarios";
import type { ShieldedWorld } from "./shielded";
import { FIXTURE_NOW, lockCoins, secs } from "./wallet";
import { openVotes, voteOn } from "../dashpay/status";

/** names.rs `MIN_LENGTH` and `MAX_LENGTH` (DP1-03's cap below DPNS's 63). */
const MIN_LENGTH = 3;
const MAX_LENGTH = 23;
/** The credits a name costs (the fixture quote's `credits`, contested or not). */
export const NAME_CREDITS = 2_000_000_000n;
/** What `grant_request(registerName)` and `register_name` budget for `label`: the base name fee,
 * plus the contest fund when the label is contested. */
export const registerNameCredits = (label: string): bigint => (checkUsername(label).contested ? NAME_CREDITS + CONTEST_FUND : NAME_CREDITS);
/** How long the fixture's contests run: DPNS's two weeks on mainnet. */
const CONTEST_SECS = 14 * 24 * 3600;

/** The identity a fixture registration creates. */
export const NEW_IDENTITY = IDENTITY.alice;

/** The fixture invitation's inviter, as `invitation_status` proves one: DPNS name and profile. */
export const INVITER: InvitationInviter = { identity: IDENTITY.bob, username: "bob", displayName: "Bob Builder", avatarUrl: null };
/** What the fixture invitation funds (0.05 Dash: an uncontested claim, not a contested one). */
export const INVITATION_DUFFS = 5_000_001;
/** The credits a claim's identity and its request to the inviter cost (flows.rs's constants). */
const IDENTITY_CREDITS = 1_200_000_000n;
const REQUEST_CREDITS = 300_000_000n;
/** registration_rows.rs `Phase`'s order (`failed` is not a step). */
const PHASE_ORDER: RegistrationPhaseName[] = ["draft", "keysPrepared", "fundingSent", "proofWaiting", "identityRegistered", "nameRequested", "nameRegistered", "contested", "profileCreated", "done"];

/** A valid invitation from Bob, with `over` changed. */
export const validInvitation = (over: Partial<Extract<InvitationStatus, { kind: "valid" }>> = {}): InvitationStatus => ({
  kind: "valid",
  inviter: INVITER,
  fundingDuffs: INVITATION_DUFFS,
  contestedAllowed: false,
  expiresAt: null,
  ...over,
});

/** invitations.rs `invitation_status`: a link no longer stashed reads `expired`. */
export function invitationOf(world: World, linkId: string): InvitationStatus {
  if (!world.stash.some((s) => s.info.id === linkId && s.info.kind === "invitation")) return { kind: "expired" };
  return world.invitations?.[linkId] ?? validInvitation();
}

/** registration.rs `invitation_plan`: a claim's refusals, then its credits and the inviter it
 * asks (`requestInviter: false`, none: DP5-03 D7). */
export function claimPlan(world: World, dp: DashPayWorld, request: RegistrationRequest) {
  if (request.funding.kind !== "invitation") throw invalid("not a claim");
  if (dp.identities.length > 0) throw fail("invitation.already_has_identity", "the wallet has an identity");
  const status = invitationOf(world, request.funding.linkId);
  if (status.kind === "claimed") throw fail("invitation.claimed", "the invitation was claimed");
  if (status.kind === "expired") throw fail("invitation.expired", "the invitation is not stashed");
  if (status.kind === "invalid") throw fail("invitation.invalid", "the invitation is not valid");
  const check = validLabel(request.label);
  if (check.contested && !status.contestedAllowed) throw fail("name.unavailable_for_invite", "the invitation cannot pay for a contested name");
  const inviter = request.funding.requestInviter ? (status.inviter?.identity ?? null) : null;
  const credits = registrationNameCredits(request) + IDENTITY_CREDITS + (inviter ? REQUEST_CREDITS : 0n);
  const needed = Number((credits + 999n) / 1000n);
  if (status.fundingDuffs < needed)
    throw fail("registration.funding_insufficient", "invitation funding insufficient", { kind: "duffs", needed, available: status.fundingDuffs });
  return { status, inviter, credits, linkId: request.funding.linkId };
}

function registrationNameCredits(request: RegistrationRequest): bigint {
  checkTemporary(request);
  const temp = request.temporaryLabel;
  return registerNameCredits(request.label) + (temp !== null && checkUsername(request.label).contested ? registerNameCredits(temp) : 0n);
}

export function existingNameQuote(dp: DashPayWorld, request: RegistrationRequest): RegistrationQuote {
  if (request.funding.kind !== "existingIdentity") throw invalid("not an existing identity");
  const { identity } = request.funding;
  const owner = dp.identities.find((i) => i.identity === identity);
  if (!owner) throw fail("identity.not_found", "identity not found");
  const credits = registrationNameCredits(request);
  const balance = BigInt(owner.balance ?? "0");
  if (request.temporaryLabel !== null && balance < credits)
    throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(credits), available: String(balance) });
  return {
    contested: checkUsername(request.label).contested,
    lockDuffs: 0,
    feeDuffs: 0,
    totalDuffs: 0,
    availableDuffs: 0,
    tooManyCoins: false,
    remainingCredits: String(balance > credits ? balance - credits : 0n),
    writesCredits: String(credits),
    grant: { maxDuffs: 0, maxCredits: String(credits) },
    readiness: null,
    platform: null,
  };
}

/** Names the fixture network already knows, by their homograph-safe form: taken, contested
 * and locked (DP1-03's `name_availability` answers). The wallet's directory counts as taken. */
export const NETWORK_NAMES: Record<string, NameAvailability> = {
  b0b: { kind: "taken", owner: IDENTITY.bob },
  "ma11ory": { kind: "taken", owner: IDENTITY.mallory },
  car01: { kind: "contestOpen", endsAt: secs(FIXTURE_NOW) + 5 * 24 * 3600, contenders: 2, joinable: true },
  // A vote that takes no one new any more, one that is over, and one whose end could not be read.
  n1na: { kind: "contestOpen", endsAt: secs(FIXTURE_NOW) + 5 * 24 * 3600, contenders: 2, joinable: false },
  peggy: { kind: "contestOpen", endsAt: null, contenders: 1, joinable: false },
  "0scar": { kind: "contestOpen", endsAt: null, contenders: 1, joinable: null },
  "sat0sh1": { kind: "locked" },
  // A plain name taken, for the instant username's form (DP1-09 D4 reversed).
  a11ce3: { kind: "taken", owner: IDENTITY.mallory },
};

/** dpp's `convert_to_homograph_safe_chars`: lower case, `o` → `0`, `i` and `l` → `1`. */
export const homographSafe = (label: string) => label.toLowerCase().replace(/o/g, "0").replace(/[il]/g, "1");

/** users.rs `dpns_may_hold`, which contacts.rs `chosen_label` asks of a request's username: 3–63
 * characters, letters, digits and inner hyphens. The desktop's 23, and no two hyphens in a row, hold only
 * for a name it registers. */
export const dpnsUsernameValid = (label: string): boolean =>
  /^[A-Za-z0-9](?:[A-Za-z0-9-]{1,61})[A-Za-z0-9]$/.test(label);

/** names.rs `username_check`. */
export function checkUsername(label: string): UsernameCheck {
  const length = [...label].length;
  const rules: [UsernameRuleName, boolean][] = [
    ["minLength", length >= MIN_LENGTH],
    ["maxLength", length <= MAX_LENGTH],
    ["allowedCharacters", /^[A-Za-z0-9-]*$/.test(label)],
    ["noEdgeHyphen", !label.startsWith("-") && !label.endsWith("-")],
    ["noDoubleHyphen", !label.includes("--")],
  ];
  const valid = rules.every(([, passed]) => passed);
  return {
    valid,
    normalized: homographSafe(label),
    contested: valid && /^[a-z01-]{3,19}$/.test(homographSafe(label)),
    rules: rules.map(([rule, passed]) => ({ rule, passed })),
  };
}

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });

/** The engine refuses a Shielded-funded start until its flow step lands (m4 item 94). */
export const shieldedOff = (): AppError =>
  fail("platform.feature_off", "shielded_registration", { kind: "feature", feature: "shielded_registration" });
/** shielded_pool.rs `registration_facts`: while this build cannot spend from Shielded (m4 item 114). */
export const shieldedSpendsOff = (world: Pick<World, "pending" | "settings" | "launch">): AppError | null => {
  const s = world.pending.shielded;
  if (!s) return null;
  const override = experimentalOverride(world.settings.ui, world.launch.network.dirName, EXP.shieldedSpends);
  const off = override !== undefined ? !override : s.spendsAvailable === false;
  return off ? fail("platform.unavailable", "this build cannot spend from Shielded") : null;
};
const platformOff = () => fail("platform.feature_off", "platform_registration", { kind: "feature", feature: "platform_registration" });
const invalid = (detail: string) => fail("invalid_argument", detail);

/** `name.invalid` with the rules `label` breaks, if it breaks one. */
function validLabel(label: string): UsernameCheck {
  const check = checkUsername(label);
  if (!check.valid) throw fail("name.invalid", `invalid username: ${label}`, { kind: "usernameRules", rules: check.rules.filter((r) => !r.passed).map((r) => r.rule) });
  return check;
}

function availability(dp: DashPayWorld, label: string, network: NetworkKind = "testnet"): NameAvailability {
  const check = checkUsername(label);
  if (!check.valid) return { kind: "invalid", rules: check.rules.filter((r) => !r.passed).map((r) => r.rule) };
  const own = voteOn(dp.status, label);
  if (own) return { kind: "contestOpen", endsAt: own.endsAt, contenders: 1, joinable: true };
  if (dp.blockedNames?.includes(check.normalized)) return { kind: "locked" };
  if (dp.closedVotes?.includes(check.normalized)) return { kind: "contestOpen", endsAt: null, contenders: 1, joinable: false };
  const closes = dp.openVotes?.[check.normalized];
  if (closes !== undefined) return { kind: "contestOpen", endsAt: closes + (network === "mainnet" ? 7 * 86_400 + 3_600 : 45 * 60 + 600), contenders: 1, joinable: Date.now() / 1000 < closes };
  const known = NETWORK_NAMES[check.normalized];
  if (known) return known;
  const owner = dp.directory.find((u) => homographSafe(u.username) === check.normalized);
  if (owner) return { kind: "taken", owner: owner.identity };
  return { kind: "available", contested: check.contested, votePollMs: check.contested ? (network === "mainnet" ? 1_209_600_000 : 5_400_000) : null };
}

/** registration_flow.rs `check_vote_open`: a voted name that nobody new gets, or whose vote could not
 * be read, is refused before anything is written or paid. */
function checkVoteOpen(dp: DashPayWorld, label: string, network: NetworkKind) {
  if (!checkUsername(label).contested) return;
  const known: NameAvailability = dp.searchOffline ? { kind: "unknown" } : availability(dp, label, network);
  if (known.kind === "taken") throw fail("name.taken", "another identity holds the label");
  if (known.kind === "locked") throw fail("name.locked", "name locked");
  if (known.kind === "unknown" || (known.kind === "contestOpen" && known.joinable === null)) throw fail("platform.unavailable", "fixture: the vote was not read");
  if (known.kind === "contestOpen" && !known.joinable) throw fail("name.contest_open", "username contest open");
}

function rememberRegisteredName(dp: DashPayWorld, identity: string, username: string) {
  dp.directory.push({ identity, username, displayName: null, avatarUrl: null, relation: "isSelf", unverified: false });
}

const finished = (r: RegistrationStatus) => r.phase === "done" || r.phase === "failed";

/** The live lease of the wallet's registration run. */
function runLease(world: World, walletId: string): Lease | undefined {
  return world.leases.find((l) => l.walletId === walletId && l.flow === "registration" && l.state.kind !== "ended" && l.state.kind !== "revoked");
}

/** `draft` has a run this session that can sign: a lock or a new credential (a passphrase
 * change) revokes its lease and parks it. A scenario's run without any lease counts as running. */
function active(world: World, walletId: string, dp: DashPayWorld, draft: string): boolean {
  if (!dp.runs.includes(draft)) return false;
  // F12: a named Shielded payment's check runs on its evidence alone, with no lease.
  if (dp.registrations.some((row) => row.draft === draft && (onlyLocalCompletionRemains(row) || (row.fromShielded && row.waiting === "paymentUnknown")))) return true;
  return runLease(world, walletId) !== undefined || !world.leases.some((l) => l.walletId === walletId && l.flow === "registration");
}

/** The row as `registrations` reports it: an unfinished row without an active run (none this
 * session, or one parked) says what it lacks first, as the engine's `idle_wait`: its funds' decision
 * (`needsFinish`, `fundingUnknown`), its lock's proof (`chainLock`: the fixture models none), then
 * the user's unlock or grant; its key went with the run (D21). */
export function reported(world: World, walletId: string, dp: DashPayWorld, r: RegistrationStatus): RegistrationStatus {
  // A copy: `advance` changes the world's row in place, and a read answering the same object
  // would look unchanged to the query cache. A parked run has ended, as the engine's does (D26).
  const running = active(world, walletId, dp, r.draft);
  if (r.phase === "done" || running) return { ...r, running };
  // A failed row that still owns an outstanding funding step (the engine's `Awaiting` standing)
  // keeps that step's wait; any other failed row waits for nothing (f1, Sol r1 P2).
  if (r.phase === "failed") return { ...r, waiting: awaitingWait(r.waiting), holdsKey: false, running: false };
  // A Platform-funded row's payment reads its create's record (C-funding F7, F22).
  const kept = r.waiting === "needsFinish" || r.waiting === "fundingUnknown" || (r.fromPlatform && (r.waiting === "paymentHeld" || r.waiting === "paymentUnknown")) || (r.fromShielded && r.waiting === "paymentUnknown");
  // A parked run (its lease revoked or parked, D14) says what it parks for; an idle row its proof.
  const proofless = !dp.runs.includes(r.draft) && (r.phase === "fundingSent" || r.phase === "proofWaiting");
  const keyless = world.lock.state === "locked" || world.lock.state === "unlockedMixingOnly";
  const waiting: RegistrationWaitName = kept ? r.waiting! : proofless ? "chainLock" : keyless ? "unlock" : "authorize";
  return { ...r, waiting, holdsKey: false, running: false };
}

/** The waits registration.rs keeps on a failed `Awaiting` row: its funding's unknown outcome, or
 * its lock's proof (`chainLock`, `network`). */
const awaitingWait = (w: RegistrationStatus["waiting"]): RegistrationWaitName | null =>
  w === "fundingUnknown" || w === "chainLock" || w === "network" ? w : null;

/** What a running row waits for in `phase`: the funding's InstantSend lock, else nothing. */
const runningWait = (phase: RegistrationStatus["phase"]): RegistrationWaitName | null =>
  phase === "fundingSent" || phase === "proofWaiting" ? "instantSend" : null;

/** The engine after a relaunch: no grant, no lease, no run and no mixer survive, and an encrypted vault
 * opens locked. The rows and the asset-lock count are on disk, so they stay. */
export function restarted(world: World): World {
  world.grants = [];
  world.leases = [];
  world.flowLeases = {};
  world.leasePays = {};
  if (world.lock.encrypted && world.lock.state !== "noVault") world.lock = { ...world.lock, state: "locked" };
  for (const dp of [world.dashpay, ...Object.values(world.dashpayOf ?? {})]) dp.runs = [];
  // Mixing is memory too: nothing resumes it (U-06 D5).
  world.coinjoin.mixers = {};
  // The store upgrade's notice is one start's: the next start is past the between state.
  world.upgradeNotice = undefined;
  if (world.phraseBackupsSaved) world.phraseBackups = world.phraseBackupsSaved;
  world.phraseBackupsSaved = undefined;
  return world;
}

export interface RegistrationDeps {
  wallet(w: World, walletId: string): FixtureWallet;
  dashpay(w: World, walletId: string, identity?: string): DashPayWorld;
  grant(w: World, id: string, walletId: string, kinds: ["platformOp"]): FixtureGrant | null;
  newLease(ctx: Ctx, walletId: string, flow: FlowKindName, grants: FixtureGrant[]): [string, Lease];
  setLease(ctx: Ctx, lease: Lease): Lease;
  writeLease(ctx: Ctx, walletId: string, grant: string, flows: FlowKindName[], quote: bigint): () => void;
}

/** The wallet's eligible coins for a `CoreBalance` funding (the quote's `availableDuffs`). */
export function fundable(w: FixtureWallet): number {
  return w.coins.filter(paysALock).reduce((total, coin) => total + coin.amount, 0);
}

/** PV13's smallest member, 0.03 Dash in credits: a plain name's Shielded registration (C-funding F14). */
export const SHIELDED_DENOMINATION = 3_000_000_000n;
/** registration_flow.rs `IDENTITY_CREATE_CREDITS`: the create's fee bound the quote takes from it. */
export const CREATE_CREDITS = 300_000_000n;
const CONTEST_FUND = 20_000_000_000n;
const SHIELDED_DENOMINATIONS = [SHIELDED_DENOMINATION, 10_000_000_000n, 25_000_000_000n];

/** Platform's floor of pool notes before a payment may leave it (`minimum_pool_notes_for_outgoing`). */
export const POOL_REQUIRED = 250;

/** What the notes a create selects for `denomination` hold above it, in credits: the notes in order
 * until they cover it (one note of the whole balance when the world lists none). */
function changeOf(s: ShieldedWorld, denomination: bigint): bigint | null {
  const notes = (s.notes ?? [s.balance]).map(BigInt);
  let total = 0n;
  for (const n of notes) {
    total += n;
    if (total >= denomination) return total - denomination;
  }
  return null;
}

/** registration.rs `shielded_readiness` over the fixture's Shielded world (C-funding F16, F17). */
export function shieldedReadiness(
  s: ShieldedWorld | null | undefined,
  denomination = SHIELDED_DENOMINATION,
): ShieldedReadiness {
  const active = s?.active === true;
  const synced = active && s.ready && s.scanning !== true;
  const resting = s?.restingUntil !== undefined && s.restingUntil > secs(FIXTURE_NOW) ? s.restingUntil : null;
  const poolNotes = s?.poolNotes ?? (s?.poolTooSmall ? 120 : null);
  const change = active ? changeOf(s, denomination) : null;
  // A landed move's note, until the refresh after it finds it (shielded.ts `ledgerBalance`).
  const unseen = s?.refreshUntil !== undefined && Date.now() < s.refreshUntil ? BigInt(s.unseenCredits ?? "0") : 0n;
  const checks: [ShieldedCheckName, boolean][] = [
    ["poolActive", active],
    ["featureOn", true],
    ["denomination", active],
    ["balance", active && BigInt(s.balance) - unseen >= denomination],
    ["noUnsettledSpend", active && s.unresolved.length === 0 && s.unrecorded.length === 0 && (s.held ?? []).length === 0],
    ["synced", synced],
    ["rested", synced && resting === null],
    ["poolSize", poolNotes === null || poolNotes >= POOL_REQUIRED],
  ];
  return {
    denomination: active ? String(denomination) : null,
    checks: checks.map(([check, ready]) => ({ check, ready })),
    readyAt: resting,
    poolNotes,
    poolRequired: POOL_REQUIRED,
    change: change === null ? null : String(change),
  };
}

/** What the names take from a new identity: a voted one its contest fund too. */
export function newNamesCost(label: string, temporaryLabel: string | null = null) {
  const { contested, credits } = costs(label, temporaryLabel);
  return { contested, credits: contested ? credits + CONTEST_FUND : credits };
}

function shieldedDenomination(credits: bigint): bigint {
  return SHIELDED_DENOMINATIONS.find((denomination) => denomination - CREATE_CREDITS >= credits)!;
}

/** A Shielded-funded quote (registration.rs `shielded_plan`): nothing in duffs; the grant is the
 * denomination, which pays the names too. */
export function shieldedQuote(label: string, s: ShieldedWorld | null | undefined, temporaryLabel: string | null = null): RegistrationQuote {
  if (s?.quoteFails || s?.closed) throw fail("platform.unavailable", "the Shielded balance could not be read");
  const { contested, credits } = newNamesCost(label, temporaryLabel);
  const readiness = shieldedReadiness(s, shieldedDenomination(credits));
  const denomination = readiness.denomination === null ? 0n : BigInt(readiness.denomination);
  const held = denomination > CREATE_CREDITS ? denomination - CREATE_CREDITS : 0n;
  return {
    contested,
    lockDuffs: 0,
    feeDuffs: 0,
    totalDuffs: 0,
    remainingCredits: String(held > credits ? held - credits : 0n),
    writesCredits: String(credits),
    availableDuffs: 0,
    tooManyCoins: false,
    grant: { maxDuffs: 0, maxCredits: String(denomination) },
    readiness,
    platform: null,
  };
}

/** dpp's minimum fee for an identity create from `inputs` addresses with six keys (2,000,000 +
 * 500,000 per input + 6 × 6,500,000), and its funding rules: the least an input claims, the least
 * the identity receives, and the most inputs one transition takes. */
const registerFee = (inputs: number) => 2_000_000n + 500_000n * BigInt(inputs) + 6n * 6_500_000n;
const MIN_INPUT = 100_000n;
const MIN_IDENTITY_FUNDING = 200_000n;
const MAX_INPUTS = 16;
/** registration_platform.rs `REGISTER_FEE_BAND`: input 0 keeps three fees. */
const FEE_BAND = 3n;
/** The engine's bound on the fee Platform meters for an identity create from `inputs` addresses with
 * the six registration keys (`registration_platform::register_metered` at the fixture's fee version,
 * rounded up). */
const registerBound = (inputs: number) => 450_000_000n + 31_500_000n * BigInt(inputs);

/** One input of a plan: the address and the credits it claims. */
type PlanInput = { address: string; claim: bigint };

/** A Platform-funded row's stored funding (C-funding F3): what the identity receives, the most the
 * create's fee can take (`reserve`: the bound), and each
 * input's claim in address order, input 0 first. */
export interface PlatformRegisterPlan {
  funding: bigint;
  fee: bigint;
  reserve: bigint;
  inputs: PlanInput[];
}

/** `registered`: the create's proved result; `unknown`: no answer (F7); `held`: failed by height
 * and able to land still (F22); `paidFailure`: executed and failed in a block, and nothing
 * retries (F10, F12); `replanRefused`: a new plan no longer gives the quoted numbers, refused
 * before anything is signed (platform_register.rs `new_plan`). */
export type PlatformCreateOutcome = "registered" | "unknown" | "held" | "paidFailure" | "replanRefused";

/** What a Shielded-funded identity create comes to (C-funding F12): proved, unknown (waits),
 * executed without the identity (`registration.refunded`), its notes spent with no identity
 * (`registration.payment_consumed`), or spent by another device's create, whose identity the
 * wallet then finds, or does not (`registration.registered_elsewhere`). */
export type ShieldedCreateOutcome = "registered" | "unknown" | "refunded" | "consumed" | "elsewhere" | "notFound";

const short = (needed: bigint, available: bigint) =>
  fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(needed), available: String(available) });

/** input0.rs `plan` for `funding` with input 0 keeping `reserve`: the first funded address above
 * the reserve, then the later ones that hold at least an input's minimum. A refusal says what the quote
 * would: `funding` and the fee's `bound`. */
function input0Plan(addresses: [string, bigint][], funding: bigint, reserve: bigint, bound: bigint): PlanInput[] {
  const funded = addresses.filter(([, c]) => c > 0n);
  const first = funded.findIndex(([, c]) => c > reserve);
  const usable = first < 0 ? [] : [funded[first], ...funded.slice(first + 1).filter(([, c]) => c >= MIN_INPUT)].slice(0, MAX_INPUTS);
  const held = usable.reduce((n, [, c]) => n + c, 0n);
  if (usable.length === 0 || funding > held - reserve) {
    throw short(funding + bound, usable.length === 0 ? funded.reduce((n, [, c]) => (c > n ? c : n), 0n) : held);
  }
  const inputs: PlanInput[] = [];
  let left = funding;
  for (const [i, [address, balance]] of usable.entries()) {
    if (left === 0n) break;
    const room = i === 0 ? balance - reserve : balance;
    const claim = room < left ? room : left;
    left -= claim;
    inputs.push({ address, claim: i === 0 || claim >= MIN_INPUT ? claim : MIN_INPUT });
  }
  if (inputs[0].claim < MIN_INPUT) throw short(MIN_INPUT + reserve, usable[0][1]);
  const total = inputs.reduce((n, x) => n + x.claim, 0n);
  if (total < MIN_IDENTITY_FUNDING) throw short(MIN_IDENTITY_FUNDING + reserve, funded.reduce((n, [, c]) => n + c, 0n));
  return inputs;
}

/** registration_platform.rs `register_plan` over the addresses in address order (the fixture's
 * addresses have no bytes: their strings' order stands in for `PlatformAddress`'s): the identity
 * receives at least `funding`; input 0 keeps three fees for exactly the inputs the plan takes. The
 * engine's walk, then any count and input 0 that pays with that count's reserve, fewest first. */
function registerPlan(addresses: PlatformWorld["addresses"], funding: bigint): PlatformRegisterPlan {
  const ordered: [string, bigint][] = [...addresses].sort((a, b) => (a.address < b.address ? -1 : 1)).map((a) => [a.address, BigInt(a.credits)]);
  const wanted = funding > MIN_IDENTITY_FUNDING ? funding : MIN_IDENTITY_FUNDING;
  const planned = (from: [string, bigint][], inputs: number) => {
    const reserve = FEE_BAND * registerFee(inputs);
    const taken = input0Plan(from, wanted, reserve, registerBound(inputs));
    return { taken, reserve };
  };
  // The grant covers the create's fee bound.
  const done = ({ taken }: { taken: PlanInput[]; reserve: bigint }): PlatformRegisterPlan => ({
    funding: taken.reduce((n, x) => n + x.claim, 0n),
    fee: registerFee(taken.length),
    reserve: registerBound(taken.length),
    inputs: taken,
  });
  let candidates = ordered;
  let inputs = 1;
  let refusal: unknown = null;
  const tried = new Set<string>();
  for (;;) {
    let plan;
    try {
      plan = planned(candidates, inputs);
    } catch (e) {
      refusal = e;
      break;
    }
    if (plan.taken.length === inputs) return done(plan);
    // A reserve sized for more inputs left the addresses before input 0 out: plan again for fewer
    // without them, so input 0 stays the same address.
    if (plan.taken.length < inputs) candidates = candidates.filter(([a]) => a >= plan.taken[0].address);
    const key = `${inputs}:${candidates.length}`;
    if (tried.has(key)) {
      refusal = short(wanted + registerBound(inputs), ordered.reduce((n, [, c]) => n + c, 0n));
      break;
    }
    tried.add(key);
    inputs = plan.taken.length;
  }
  for (let n = 1; n <= MAX_INPUTS; n++) {
    for (let i = 0; i < ordered.length; i++) {
      try {
        const plan = planned(ordered.slice(i), n);
        if (plan.taken.length === n) return done(plan);
      } catch {
        // Another count or input 0 may pay.
      }
    }
  }
  throw refusal;
}

/** A Platform-funded row whose create may still execute: its `Register` move holds the addresses
 * until the create settles (C-funding F9, F10). */
const creating = (r: RegistrationStatus) => r.fromPlatform && r.phase === "keysPrepared" && r.fundsCommitted;

/** registration_platform.rs `register_quote`: the plan of a Platform-funded registration of
 * `label` and the temporary name beside it, whose identity receives the names' credits, at least dpp's minimum, from one or more
 * addresses. Refused while a move, or a registration's create, holds the addresses, and off on
 * mainnet (registration_platform.rs `FEATURE`). */
function platformPlan(label: string, temporaryLabel: string | null, p: PlatformWorld | null, mainnet: boolean, dp: DashPayWorld): PlatformRegisterPlan {
  if (label) validLabel(label);
  if (mainnet) throw platformOff();
  if (p === null) throw fail("platform.feature_off", "platform", { kind: "feature", feature: "platform" });
  if (p.quoteFails) throw fail("platform.unavailable", "DAPI did not answer");
  const held = p.activity.find(isHeldOp)?.id ?? dp.registrations.find(creating)?.draft;
  if (held !== undefined) throw fail("credits.move_pending", "a move is pending", { kind: "artifact", artifact: held });
  return registerPlan(p.addresses, newNamesCost(label, temporaryLabel).credits);
}

/** A Platform-funded quote: nothing in duffs; the grant is the debit (the funding and the fee's
 * cover), which pays the names too. */
export function platformQuote(label: string, p: PlatformWorld | null, mainnet: boolean, dp: DashPayWorld, temporaryLabel: string | null = null): RegistrationQuote {
  const plan = platformPlan(label, temporaryLabel, p, mainnet, dp);
  const { contested, credits } = newNamesCost(label, temporaryLabel);
  const debit = plan.funding + plan.reserve;
  return {
    contested,
    lockDuffs: 0,
    feeDuffs: 0,
    totalDuffs: 0,
    remainingCredits: String(plan.funding - credits),
    writesCredits: String(credits),
    availableDuffs: 0,
    tooManyCoins: false,
    grant: { maxDuffs: 0, maxCredits: String(debit) },
    readiness: null,
    platform: { fundingCredits: String(plan.funding), feeCredits: String(plan.fee), feeReserveCredits: String(plan.reserve), debitCredits: String(debit) },
  };
}

/** What a Platform-funded row's create takes from the addresses (its stored funding and reserve); a
 * scenario's row without a stored plan, one input's. */
function platformDebit(dp: DashPayWorld, row: RegistrationStatus) {
  const stored = dp.platformPlans?.[row.draft];
  const { credits } = newNamesCost(row.label, row.temporaryLabel);
  const funding = stored?.funding ?? (credits > MIN_IDENTITY_FUNDING ? credits : MIN_IDENTITY_FUNDING);
  const reserve = stored?.reserve ?? registerBound(1);
  return { funding, reserve, debit: funding + reserve };
}

/** The fixture quote's costs for `label` (handlers.ts `registration_quote`), and for the temporary
 * name beside it (registration.rs `plan`: only a contested label takes one). The contested lock
 * floor covers both names' credits, so the total does not change. */
export function costs(label: string, temporaryLabel: string | null = null) {
  const contested = checkUsername(label).contested;
  const lockDuffs = contested ? 25_000_000 : 3_000_000;
  const credits = !label ? 0n : contested && temporaryLabel !== null ? 2n * NAME_CREDITS : NAME_CREDITS;
  return { contested, lockDuffs, credits };
}

/** What `w` pays for a lock of `lockDuffs` (registration.rs `plan`): its fee, the total, and why its coins won't do. */
export function lockPaidBy(w: FixtureWallet, lockDuffs: number) {
  const { feeDuffs, refusal } = lockCoins(w.coins.filter(paysALock).map((c) => c.amount), lockDuffs);
  return { feeDuffs, totalDuffs: lockDuffs + feeDuffs, refusal };
}

export function checkRegistration(request: RegistrationRequest) {
  if (request.identityOnly) {
    if (request.label !== "" || request.temporaryLabel !== null || request.initialProfile !== null || !["coreBalance", "platformAddresses", "shielded"].includes(request.funding.kind))
      throw invalid("identity-only registration requires wallet funding and no name or profile");
    return;
  }
  validLabel(request.label);
  checkTemporary(request);
}

/** names.rs `check_temporary_name` as registration.rs `plan` applies it: valid, not contested. */
export function checkTemporary(request: RegistrationRequest) {
  const temp = request.temporaryLabel;
  if (temp === null || !checkUsername(request.label).contested) return;
  if (validLabel(temp).contested) throw invalid("the temporary name must not be contested");
}

function changed({ world, emit }: Ctx, walletId: string, draft: string | null) {
  const network = world.launch.network.dirName;
  emit({ kind: "platform", network, walletId, change: { domain: "registration", draft } } satisfies AppEvent);
}

/** The engine's `in_progress` (banner.rs): short of done, and not failed for good. */
const inProgress = (r: RegistrationStatus) => r.phase !== "done" && !(r.failure && !r.failure.retryable);

/** What refuses a start (`registration.in_progress`): a row in progress, or one stopped for good
 * with its funds committed (D22). */
const blocks = (r: RegistrationStatus) => inProgress(r) || (r.phase === "failed" && r.fundsCommitted);

/** The status the banner shows once `rows` changed (m4 §2.1): a finished row's identity, else
 * the row in progress. */
function settleStatus(dp: DashPayWorld) {
  const open = dp.registrations.findLast((r) => inProgress(r) && !isExistingNamePair(r));
  if (open) dp.status = { kind: "registering", draft: open.draft };
  else if (dp.identities.length === 0) dp.status = { kind: "noIdentity", reason: null };
}

/** registration_look.rs: an identity of the phrase the wallet did not know is stored and shown
 * instead of a second one being paid for. */
function lookElsewhere(ctx: Ctx, walletId: string, dp: DashPayWorld) {
  const found = dp.elsewhere;
  if (found === undefined) return;
  if (found === "unreachable") throw fail("registration.identity_unchecked", "whether the wallet already has an identity could not be checked");
  if (found === "notFound") throw fail("registration.registered_elsewhere", "another device registered with this wallet's notes, and its identity is not found");
  dp.elsewhere = undefined;
  if (found === "outOfReach") throw fail("registration.identity_out_of_reach", "the wallet's phrase has an identity this wallet cannot find");
  dp.identities = [found];
  dp.status = { kind: "ready", main: found.identity };
  ctx.emit({ kind: "platform", network: ctx.world.launch.network.dirName, walletId, change: { domain: "identities" } });
  throw fail("registration.identity_found", "the wallet already has an identity");
}

export function registrationHandlers(d: RegistrationDeps): Handlers {
  /** Starts a funded run of `request` under `grant` (registration.rs `start`), skipping the
   * wedged blockers in `past`. */
  function start(ctx: Ctx, walletId: string, request: RegistrationRequest, grantId: string, past: string[]): string {
    const { world } = ctx;
    const w = d.wallet(world, walletId);
    const dp = d.dashpay(world, walletId);
    checkRegistration(request);
    if (request.identityOnly && dp.identities.length) throw invalid("this wallet already has an identity");
    checkVoteOpen(dp, request.label, world.launch.network.kind);
    if (request.funding.kind === "invitation") return startClaim(ctx, walletId, request, grantId);
    if (request.funding.kind === "faucetAssetLock") throw fail("platform.feature_off", "faucet", { kind: "feature", feature: "faucet" });
    if (request.funding.kind === "existingIdentity") {
      const quote = existingNameQuote(dp, request);
      return startWithoutCoins(ctx, walletId, request, grantId, BigInt(quote.grant.maxCredits), request.funding.identity, null);
    }
    if (request.funding.kind === "shielded") return startFromShielded(ctx, walletId, request, grantId, request.funding.denomination);
    let plan: PlatformRegisterPlan | null = null;
    if (request.funding.kind === "platformAddresses") {
      plan = platformPlan(request.label, request.temporaryLabel, world.pending.platform, !isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.platformRegistration), dp);
      // F4: the numbers the quote showed, or nothing is written.
      if (String(plan.funding) !== request.funding.fundingCredits || String(plan.reserve) !== request.funding.feeReserveCredits)
        throw fail("registration.quote_changed", "the quote changed");
    }
    const blocker = dp.registrations.find((r) => blocks(r) && !(past.includes(r.draft) && reported(world, walletId, dp, r).waiting === "fundingUnknown"));
    if (blocker) throw fail("registration.in_progress", "a registration is in progress", { kind: "draft", draft: blocker.draft });
    lookElsewhere(ctx, walletId, dp);
    if (plan) return startFromPlatform(ctx, walletId, request, grantId, plan);
    const { lockDuffs, credits: names } = costs(request.label, request.temporaryLabel);
    const { totalDuffs, refusal } = lockPaidBy(w, lockDuffs);
    const credits = request.identityOnly ? CREATE_CREDITS : names;
    const g = d.grant(world, grantId, walletId, ["platformOp"]);
    if (g?.grant.purpose.kind !== "platformOp") throw fail("platform.grant_invalid", "grant invalid");
    const { maxDuffs, maxCredits } = g.grant.purpose;
    // D30: the identity step needs a duff past the total.
    if (maxDuffs < totalDuffs + 1)
      throw fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "funding", needed: String(totalDuffs + 1), remaining: String(maxDuffs) });
    if (BigInt(maxCredits) < credits)
      throw fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "credits", needed: String(credits), remaining: maxCredits });
    if (w.coins.some(refusesFunding)) throw fail("registration.coins_locked", "coins locked");
    const available = fundable(w);
    if (available < totalDuffs) {
      const held = fundingHeld(world, w);
      throw fail("registration.funding_insufficient", "funding insufficient", { kind: "duffs", needed: totalDuffs, available, ...held });
    }
    if (refusal) throw fail("invalid_argument", refusal);

    const [, lease] = d.newLease(ctx, walletId, "registration", [g]);
    d.setLease(ctx, { ...lease, fundsCommitted: true, budgets: lease.budgets.map((b) => (b.purpose === "funding" ? { ...b, spent: String(totalDuffs) } : b)) });
    dp.assetLocks += 1;
    const draft = `reg-${dp.assetLocks + dp.registrations.length}`;
    const now = secs(FIXTURE_NOW);
    dp.registrations = [
      ...dp.registrations,
      {
        draft,
        phase: "fundingSent",
        identityOnly: request.identityOnly,
        label: request.label,
        temporaryLabel: request.temporaryLabel,
        identity: null,
        txid: dp.assetLocks.toString(16).padStart(2, "0").repeat(32),
        waiting: "instantSend",
        // D26: a run holds a key of its own only under a passphrase grant (`ownKey`); on an
        // unlocked vault it signs with the vault's.
        holdsKey: g.ownKey,
        running: true,
        fundsCommitted: true,
        contestEndsAt: null,
        failure: null,
        nameFailure: null,
        profileFailure: null,
        invitation: null,
        fromPlatform: false,
        fromShielded: false,
        createdAt: now,
        updatedAt: now,
      },
    ];
    dp.runs = [...dp.runs, draft];
    settleStatus(dp);
    changed(ctx, walletId, draft);
    return draft;
  }

  /** registration.rs `start` from the Shielded balance (C-funding F5, F16): every readiness check
   * again, the quote's denomination, a grant with no duffs that covers it and the names, and a row
   * that commits nothing until its create is named. */
  function startFromShielded(ctx: Ctx, walletId: string, request: RegistrationRequest, grantId: string, denomination: string): string {
    const { world } = ctx;
    // Settings can turn a username paid from the Shielded balance off.
    if (!isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.shieldedRegistration)) throw shieldedOff();
    const spendsOff = shieldedSpendsOff(world);
    if (spendsOff) throw spendsOff;
    const dp = d.dashpay(world, walletId);
    const quote = shieldedQuote(request.label, world.pending.shielded, request.temporaryLabel);
    const readiness = quote.readiness!;
    const failed = readiness.checks.find((c) => !c.ready);
    if (failed && ["poolActive", "featureOn", "denomination"].includes(failed.check)) throw shieldedOff();
    if (failed)
      throw fail("registration.shielded_not_ready", "shielded readiness failed", { kind: "shieldedNotReady", reason: failed.check, readyAt: failed.check === "rested" ? readiness.readyAt : null });
    if (denomination !== readiness.denomination) throw fail("registration.quote_changed", "the quote changed");
    const credits = BigInt(quote.grant.maxCredits);
    const g = d.grant(world, grantId, walletId, ["platformOp"]);
    if (g?.grant.purpose.kind !== "platformOp" || g.grant.purpose.maxDuffs !== 0) throw fail("platform.grant_invalid", "grant invalid");
    if (BigInt(g.grant.purpose.maxCredits) < credits)
      throw fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "credits", needed: String(credits), remaining: g.grant.purpose.maxCredits });
    const blocker = dp.registrations.find(blocks);
    if (blocker) throw fail("registration.in_progress", "a registration is in progress", { kind: "draft", draft: blocker.draft });
    lookElsewhere(ctx, walletId, dp);
    d.newLease(ctx, walletId, "registration", [g]);
    const draft = `reg-${dp.assetLocks + dp.registrations.length + 1}`;
    const now = secs(FIXTURE_NOW);
    dp.registrations = [
      ...dp.registrations,
      {
        draft,
        phase: "draft",
        identityOnly: request.identityOnly,
        label: request.label,
        temporaryLabel: request.temporaryLabel,
        identity: null,
        txid: null,
        waiting: null,
        holdsKey: g.ownKey,
        running: true,
        fundsCommitted: false,
        contestEndsAt: null,
        failure: null,
        nameFailure: null,
        profileFailure: null,
        invitation: null,
        fromPlatform: false,
        fromShielded: true,
        createdAt: now,
        updatedAt: now,
      },
    ];
    dp.runs = [...dp.runs, draft];
    settleStatus(dp);
    changed(ctx, walletId, draft);
    return draft;
  }

  /** registration.rs `start` from the Platform balance (C-funding F4, F5): a grant with no duffs
   * that covers the debit, which pays the names too, and a row whose funding and plan are stored and
   * commit nothing until its create is signed. */
  function startFromPlatform(ctx: Ctx, walletId: string, request: RegistrationRequest, grantId: string, plan: PlatformRegisterPlan): string {
    const { world } = ctx;
    const dp = d.dashpay(world, walletId);
    const credits = plan.funding + plan.reserve;
    const g = d.grant(world, grantId, walletId, ["platformOp"]);
    if (g?.grant.purpose.kind !== "platformOp" || g.grant.purpose.maxDuffs !== 0) throw fail("platform.grant_invalid", "grant invalid");
    if (BigInt(g.grant.purpose.maxCredits) < credits)
      throw fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "credits", needed: String(credits), remaining: g.grant.purpose.maxCredits });
    d.newLease(ctx, walletId, "registration", [g]);
    const draft = `reg-${dp.assetLocks + dp.registrations.length + 1}`;
    const now = secs(FIXTURE_NOW);
    dp.platformPlans = { ...dp.platformPlans, [draft]: plan };
    dp.registrations = [
      ...dp.registrations,
      {
        draft,
        phase: "draft",
        identityOnly: request.identityOnly,
        label: request.label,
        temporaryLabel: request.temporaryLabel,
        identity: null,
        txid: null,
        waiting: null,
        holdsKey: g.ownKey,
        running: true,
        fundsCommitted: false,
        contestEndsAt: null,
        failure: null,
        nameFailure: null,
        profileFailure: null,
        invitation: null,
        fromPlatform: true,
        fromShielded: false,
        createdAt: now,
        updatedAt: now,
      },
    ];
    dp.runs = [...dp.runs, draft];
    settleStatus(dp);
    changed(ctx, walletId, draft);
    return draft;
  }

  /** registration.rs `start` of a claim: its plan, a grant with no duffs (D8 of DP5-02), and a
   * row at `draft` that commits nothing. */
  function startClaim(ctx: Ctx, walletId: string, request: RegistrationRequest, grantId: string): string {
    const plan = claimPlan(ctx.world, d.dashpay(ctx.world, walletId), request);
    return startWithoutCoins(ctx, walletId, request, grantId, plan.credits, null, { linkId: plan.linkId, inviter: plan.inviter, requestFailure: null });
  }

  function startWithoutCoins(
    ctx: Ctx,
    walletId: string,
    request: RegistrationRequest,
    grantId: string,
    credits: bigint,
    identity: string | null,
    invitation: RegistrationStatus["invitation"],
  ): string {
    const { world } = ctx;
    const dp = d.dashpay(world, walletId);
    const blocker = dp.registrations.find(blocks);
    if (blocker) throw fail("registration.in_progress", "a registration is in progress", { kind: "draft", draft: blocker.draft });
    const g = d.grant(world, grantId, walletId, ["platformOp"]);
    if (g?.grant.purpose.kind !== "platformOp" || g.grant.purpose.maxDuffs !== 0) throw fail("platform.grant_invalid", "grant invalid");
    if (BigInt(g.grant.purpose.maxCredits) < credits)
      throw fail("platform.grant_exceeded", "grant exceeded", { kind: "budget", purpose: "credits", needed: String(credits), remaining: g.grant.purpose.maxCredits });
    d.newLease(ctx, walletId, "registration", [g]);
    const draft = `${invitation ? "claim" : "reg"}-${dp.registrations.length + 1}`;
    const now = secs(FIXTURE_NOW);
    dp.registrations = [
      ...dp.registrations,
      {
        draft,
        phase: "draft",
        label: request.label,
        temporaryLabel: checkUsername(request.label).contested ? request.temporaryLabel : null,
        identity,
        txid: null,
        waiting: null,
        holdsKey: g.ownKey,
        running: true,
        fundsCommitted: false,
        contestEndsAt: null,
        failure: null,
        nameFailure: null,
        profileFailure: null,
        invitation,
        fromPlatform: false,
        fromShielded: false,
        createdAt: now,
        updatedAt: now,
      },
    ];
    dp.runs = [...dp.runs, draft];
    settleStatus(dp);
    changed(ctx, walletId, draft);
    return draft;
  }

  return {
    // names.rs: pure and offline.
    check_username: ({ label }) => checkUsername(label),
    name_availability: ({ walletId, label }, { world }) => {
      const dp = d.dashpay(world, walletId);
      if (dp.searchOffline) return { kind: "unknown" };
      return availability(dp, label, world.launch.network.kind);
    },
    registrations: ({ walletId }, { world }) => {
      const dp = d.dashpay(world, walletId);
      return dp.registrations.map((r) => reported(world, walletId, dp, r));
    },
    start_registration: ({ walletId, request, grant }, ctx) => start(ctx, walletId, request, grant, []),
    start_registration_past_unknown_funding: ({ walletId, request, grant, past }, ctx) => start(ctx, walletId, request, grant, past),
    // registration.rs `resume`: a finished or running row asks nothing; an idle one runs again
    // under the grant (none: its keyless waits only, which the fixture has none of). No second
    // asset lock: the row's funding is the one it has.
    resume_registration: ({ walletId, draft, grant }, ctx) => {
      const { world } = ctx;
      const dp = d.dashpay(world, walletId);
      const row = dp.registrations.find((r) => r.draft === draft);
      if (!row) throw invalid("unknown draft");
      // F5: a Platform-funded row is off on mainnet before anything else, its grant unredeemed.
      if (row.fromPlatform && !isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.platformRegistration)) throw platformOff();
      // A Shielded-funded row whose create is not yet named too; a named one settles from its evidence.
      if (row.fromShielded && !row.fundsCommitted && !isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.shieldedRegistration)) throw shieldedOff();
      if (row.phase === "failed" && !row.failure?.retryable) throw invalid(`registration ${draft} failed for good (${row.failure?.code})`);
      if (row.phase === "done" || active(world, walletId, dp, draft)) return null;
      // F12: a named Shielded payment's check runs again from its evidence alone, with no grant.
      if (grant === null && (onlyLocalCompletionRemains(row) || (row.fromShielded && row.waiting === "paymentUnknown" && !row.failure))) {
        Object.assign(row, { running: true, updatedAt: secs(FIXTURE_NOW) });
        dp.runs = [...dp.runs.filter((x) => x !== draft), draft];
        settleStatus(dp);
        changed(ctx, walletId, draft);
        return null;
      }
      if (grant === null) return null;
      // F5: a Platform-funded row's grant carries no duffs.
      const g = d.grant(world, grant, walletId, ["platformOp"]);
      if (!g) throw fail("platform.grant_invalid", "grant invalid");
      if ((row.fromPlatform || row.invitation || isExistingNamePair(row)) && (g.grant.purpose.kind !== "platformOp" || g.grant.purpose.maxDuffs !== 0))
        throw fail("platform.grant_invalid", "grant invalid");
      // A parked run takes the grant (a new lease); an idle row runs again.
      d.newLease(ctx, walletId, "registration", [g]);
      const phase = row.phase === "failed" ? row.failure!.phase : row.phase;
      Object.assign(row, { phase, failure: null, waiting: runningWait(phase), holdsKey: g.ownKey, running: true, updatedAt: secs(FIXTURE_NOW) });
      dp.runs = [...dp.runs.filter((x) => x !== draft), draft];
      settleStatus(dp);
      changed(ctx, walletId, draft);
      return null;
    },
    // registration.rs `resume_grant` (DP5-03 D20): a claim row's or a Platform-funded row's
    // grant from the row alone, no duffs and the credits of the steps it has left.
    registration_resume_grant: ({ walletId, draft }, { world }) => {
      const row = d.dashpay(world, walletId).registrations.find((r) => r.draft === draft);
      if (!row) throw invalid("unknown draft");
      if (!row.invitation && !row.fromPlatform && !row.fromShielded && !isExistingNamePair(row)) throw invalid("not an invitation, existing identity, Shielded or Platform registration");
      if (row.fromPlatform && !isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.platformRegistration)) throw platformOff();
      const at = PHASE_ORDER.indexOf(row.phase === "failed" ? row.failure!.phase : row.phase);
      let credits = row.identity ? 0n : row.fromPlatform ? platformDebit(d.dashpay(world, walletId), row).debit
        : row.fromShielded ? shieldedDenomination(newNamesCost(row.label, row.temporaryLabel).credits) : IDENTITY_CREDITS;
      // A Platform- or Shielded-funded identity still to be created pays its names out of its funding.
      if (!row.identity && (row.fromPlatform || row.fromShielded)) return { maxDuffs: 0, maxCredits: String(credits) };
      if (!row.identityOnly && at < PHASE_ORDER.indexOf("nameRegistered")) {
        credits += registerNameCredits(row.label);
        if (row.temporaryLabel !== null) credits += registerNameCredits(row.temporaryLabel);
      }
      if (row.invitation?.inviter && at < PHASE_ORDER.indexOf("done")) credits += REQUEST_CREDITS;
      return { maxDuffs: 0, maxCredits: String(credits) };
    },
    // registration.rs `discard`: only a row whose funds are not committed.
    discard_registration: ({ walletId, draft }, ctx) => {
      const dp = d.dashpay(ctx.world, walletId);
      const row = dp.registrations.find((r) => r.draft === draft);
      if (!row) throw invalid("unknown draft");
      if (row.fundsCommitted) throw invalid("the registration's funds are committed");
      // DP5-03 D11: a claim whose identity exists finishes its name first.
      if (row.invitation && row.identity && row.phase !== "done") throw invalid("the claim's identity exists; its name is not registered yet");
      dp.registrations = dp.registrations.filter((r) => r !== row);
      dp.runs = dp.runs.filter((x) => x !== draft);
      settleStatus(dp);
      changed(ctx, walletId, draft);
      return null;
    },
    // Tools ▸ Repair "Finish transfers": every row whose funds wait for a decision runs again, and so does every ready lock and every restored checking one.
    finish_asset_locks: ({ walletId, grant }, ctx) => {
      const { world } = ctx;
      const dp = d.dashpay(world, walletId);
      const g = d.grant(world, grant, walletId, ["platformOp"]);
      if (!g) throw fail("platform.grant_invalid", "grant invalid");
      const stranded = dp.registrations.filter((r) => !dp.runs.includes(r.draft) && r.waiting === "needsFinish");
      d.newLease(ctx, walletId, "registration", [g]);
      for (const row of stranded) {
        Object.assign(row, { waiting: runningWait(row.phase), holdsKey: g.ownKey, running: true });
        dp.runs = [...dp.runs, row.draft];
        changed(ctx, walletId, row.draft);
      }
      return reportOf({ resumed: stranded.length, completed: 0, stillPending: 0 }, finishRestored(ctx, walletId), world.pending.recovery.unread);
    },
    // names.rs `register_name`: a name for an identity that has one or none, paid from its credits.
    register_name: ({ walletId, identity, label, grant }, ctx) => {
      const dp = d.dashpay(ctx.world, walletId, identity);
      const check = validLabel(label);
      const known = availability(dp, label, ctx.world.launch.network.kind);
      if (known.kind === "taken" && known.owner === identity) return { kind: "registered" };
      if (known.kind === "taken") throw fail("name.taken", "another identity holds the label");
      if (known.kind === "locked") throw fail("name.locked", "name locked");
      checkVoteOpen(dp, label, ctx.world.launch.network.kind);
      // names.rs `registration_step`: a contest the identity is in is answered, at no charge.
      const running = dp.status.kind === "contestPending" && dp.status.identity === identity ? voteOn(dp.status, label) : undefined;
      if (running) return { kind: "contestStarted", endsAt: running.endsAt };
      const me = dp.identities.find((i) => i.identity === identity)!;
      const cost = registerNameCredits(label);
      if (BigInt(me.balance ?? "0") < cost)
        throw fail("platform.insufficient_credits", "insufficient credits", { kind: "credits", needed: String(cost), available: me.balance ?? "0" });
      d.writeLease(ctx, walletId, grant, ["nameRegistration"], cost)();
      const network = ctx.world.launch.network.dirName;
      const nextBalance = me.balance !== null ? String(BigInt(me.balance) - cost) : null;
      if (check.contested) {
        const endsAt = secs(FIXTURE_NOW) + CONTEST_SECS;
        dp.identities = dp.identities.map((i) => (i.identity === identity ? { ...i, balance: nextBalance } : i));
        if (me.isMain && dp.status.kind === "contestPending") dp.status = { ...dp.status, others: [...dp.status.others, { label, endsAt }] };
        else if (me.isMain) dp.status = { kind: "contestPending", identity, label, endsAt, votePollMs: ctx.world.launch.network.kind === "mainnet" ? 1_209_600_000 : 5_400_000, others: [] };
        ctx.emit({ kind: "platform", network, walletId, change: { domain: "names" } });
        ctx.emit({ kind: "platform", network, walletId, change: { domain: "identities" } });
        return { kind: "contestStarted", endsAt };
      }
      dp.identities = dp.identities.map((i) =>
        i.identity === identity ? { ...i, names: [...i.names, label], mainName: i.mainName ?? label, namesCheck: null, balance: nextBalance } : i,
      );
      rememberRegisteredName(dp, identity, label);
      for (const row of dp.registrations) {
        if (row.identity === identity && row.temporaryLabel !== null
            && (row.phase === "contested" || row.phase === "done")
            && checkUsername(row.temporaryLabel).normalized === check.normalized) {
          row.temporaryNameOutcome = "registered";
          changed(ctx, walletId, row.draft);
        }
      }
      if (dp.status.kind !== "contestPending" && dp.status.kind !== "ready") dp.status = { kind: "ready", main: identity };
      ctx.emit({ kind: "platform", network, walletId, change: { domain: "names" } });
      ctx.emit({ kind: "platform", network, walletId, change: { domain: "identities" } });
      return { kind: "registered" };
    },
  };
}

/** One step of `draft`'s run, where the network would answer (a test's `advance`): the
 * InstantSend lock arrives, its proof creates the identity, then the name goes out and is
 * registered (or its contest starts) and the row is done. `false` when it has no active run. */
export function advance(ctx: Ctx, walletId: string, draft: string, d: Pick<RegistrationDeps, "dashpay" | "setLease">): boolean {
  const { world } = ctx;
  const dp = d.dashpay(world, walletId);
  const row = dp.registrations.find((r) => r.draft === draft);
  if (!row || !active(world, walletId, dp, draft)) return false;
  const now = secs(FIXTURE_NOW);
  const network = world.launch.network.dirName;
  // A claim checks its invitation (draft), then claims it (keysPrepared): no lock, no proof.
  const claim = row.invitation !== null;
  const existing = isExistingNamePair(row);
  // A Platform-funded row's funding step is its identity create (C-funding F9, F10).
  const step = row.phase === "keysPrepared" ? (claim ? "proofWaiting" : row.fromPlatform ? "platformCreate" : row.fromShielded ? "shieldedCreate" : row.phase) : row.phase;
  switch (step) {
    case "draft":
      if (existing) row.phase = "identityRegistered";
      else if (claim || row.fromPlatform || row.fromShielded) row.phase = "keysPrepared";
      else Object.assign(row, { phase: "proofWaiting", waiting: runningWait("proofWaiting") });
      break;
    case "platformCreate": {
      if (!row.fundsCommitted && !isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.platformRegistration)) {
        const failure: RegistrationFailure = { phase: row.phase, code: "platform.feature_off", retryable: true, needed: null, available: null };
        Object.assign(row, { phase: "failed", failure });
        end(ctx, walletId, dp, row, d);
        settleStatus(dp);
        break;
      }
      const outcome = dp.platformCreates?.shift() ?? "registered";
      const plan = dp.platformPlans?.[row.draft];
      const p = world.pending.platform;
      if (outcome === "paidFailure") {
        // registration_flow.rs `PaidFailure` with no identity at the row's index: the fee leaves
        // input 0 (dpp's penalty is not modelled) and the row is cleared with `registration.refunded`.
        if (plan && p) {
          const source = plan.inputs[0].address;
          p.addresses = p.addresses.map((a) => (a.address === source ? { ...a, credits: String(BigInt(a.credits) - plan.fee) } : a));
          ctx.emit({ kind: "platform", network, walletId, change: { domain: "platformAddresses" } });
        }
        const failure: RegistrationFailure = { phase: row.phase, code: "registration.refunded", retryable: false, needed: null, available: null };
        Object.assign(row, { phase: "failed", fundsCommitted: false, failure });
        end(ctx, walletId, dp, row, d);
        settleStatus(dp);
        break;
      }
      if (outcome === "replanRefused") {
        const failure: RegistrationFailure = { phase: row.phase, code: "registration.quote_changed", retryable: false, needed: null, available: null };
        Object.assign(row, { phase: "failed", fundsCommitted: false, failure });
        end(ctx, walletId, dp, row, d);
        settleStatus(dp);
        break;
      }
      if (outcome !== "registered") {
        // F7: an unknown answer waits and reads again; F22: one failed by height parks for the user.
        Object.assign(row, { waiting: outcome === "unknown" ? "paymentUnknown" : "paymentHeld", fundsCommitted: true });
        if (outcome === "held") park(ctx, walletId, dp, row, d);
        break;
      }
      if (plan && p) {
        // Drive takes each claim, and the fee from input 0.
        const taken = new Map(plan.inputs.map((x, i) => [x.address, x.claim + (i === 0 ? plan.fee : 0n)]));
        p.addresses = p.addresses.map((a) => (taken.has(a.address) ? { ...a, credits: String(BigInt(a.credits) - taken.get(a.address)!) } : a));
        ctx.emit({ kind: "platform", network, walletId, change: { domain: "platformAddresses" } });
      }
      Object.assign(row, { phase: "identityRegistered", identity: NEW_IDENTITY, waiting: null, fundsCommitted: true });
      dp.identities = [createdIdentity(String(platformDebit(dp, row).funding))];
      ctx.emit({ kind: "platform", network, walletId, change: { domain: "identities" } });
      break;
    }
    case "shieldedCreate": {
      // registration_shielded.rs: the denomination leaves the pool once the create is named; the
      // change returns to the balance. Unknown waits; executed without the identity is refunded; its
      // notes spent with no identity (two or more notes) is consumed, with no refund claimed.
      const s = world.pending.shielded;
      if (!row.fundsCommitted && !isExperimentalEnabled(world.settings.ui, world.launch.network, EXP.shieldedRegistration)) {
        const failure: RegistrationFailure = { phase: row.phase, code: "platform.feature_off", retryable: true, needed: null, available: null };
        Object.assign(row, { phase: "failed", failure });
        end(ctx, walletId, dp, row, d);
        settleStatus(dp);
        break;
      }
      if (!row.fundsCommitted && shieldedSpendsOff(world)) {
        row.waiting = "network";
        break;
      }
      const denomination = shieldedDenomination(newNamesCost(row.label, row.temporaryLabel).credits);
      const outcome = dp.shieldedCreates?.shift() ?? "registered";
      // A named create's check spends nothing again.
      if (s && !row.fundsCommitted) {
        s.balance = String(BigInt(s.balance) - denomination);
        if (s.notes) s.notes = [s.balance];
        ctx.emit({ kind: "platform", network, walletId, change: { domain: "shielded" } });
      }
      if (outcome === "unknown") {
        Object.assign(row, { waiting: "paymentUnknown", fundsCommitted: true });
        break;
      }
      if (outcome === "refunded" || outcome === "consumed" || outcome === "elsewhere" || outcome === "notFound") {
        const code = { refunded: "registration.refunded", consumed: "registration.payment_consumed", elsewhere: "registration.registered_elsewhere", notFound: "registration.registered_elsewhere" }[outcome] as RegistrationFailure["code"];
        if (outcome === "notFound") dp.elsewhere = "notFound";
        if (outcome === "elsewhere") {
          dp.identities = [createdIdentity(String(denomination - CREATE_CREDITS))];
          ctx.emit({ kind: "platform", network, walletId, change: { domain: "identities" } });
        }
        const failure: RegistrationFailure = { phase: row.phase, code, retryable: false, needed: null, available: null };
        Object.assign(row, { phase: "failed", fundsCommitted: false, failure });
        end(ctx, walletId, dp, row, d);
        if (outcome === "elsewhere") dp.status = { kind: "ready", main: dp.identities[0].identity };
        else settleStatus(dp);
        break;
      }
      Object.assign(row, { phase: "identityRegistered", identity: NEW_IDENTITY, waiting: null, fundsCommitted: true });
      dp.identities = [createdIdentity(String(denomination - CREATE_CREDITS))];
      ctx.emit({ kind: "platform", network, walletId, change: { domain: "identities" } });
      break;
    }
    case "keysPrepared":
    case "fundingSent":
      Object.assign(row, { phase: "proofWaiting", waiting: runningWait("proofWaiting") });
      break;
    case "proofWaiting":
      Object.assign(row, { phase: "identityRegistered", identity: NEW_IDENTITY, waiting: null });
      // DP5-02 D13: the link is wiped once the claim's identity is recorded.
      if (row.invitation) world.stash = world.stash.filter((s) => s.info.id !== row.invitation!.linkId);
      dp.identities = [createdIdentity(String(BigInt(costs(row.label).lockDuffs * 1000) - (row.identityOnly ? CREATE_CREDITS : 0n)))];
      ctx.emit({ kind: "platform", network, walletId, change: { domain: "identities" } });
      break;
    case "identityRegistered":
      if (row.identityOnly) {
        end(ctx, walletId, dp, row, d);
        dp.status = { kind: "ready", main: row.identity! };
        break;
      }
      row.phase = "nameRequested";
      break;
    case "nameRequested": {
      const contested = costs(row.label).contested;
      const temp = contested ? row.temporaryLabel : null;
      const paid = registerNameCredits(row.label) + (temp !== null && !dp.temporaryRefused ? registerNameCredits(temp) : 0n);
      dp.identities = dp.identities.map((i) => (i.identity === row.identity ? { ...i, balance: String(BigInt(i.balance ?? "0") - paid) } : i));
      ctx.emit({ kind: "platform", network, walletId, change: { domain: "identities" } });
      if (contested) {
        Object.assign(row, { phase: "contested", contestEndsAt: now + CONTEST_SECS });
        if (temp !== null) row.temporaryNameOutcome = dp.temporaryRefused ? "name.taken" : "registered";
        if (temp !== null && !dp.temporaryRefused && row.identity !== null) {
          dp.identities = dp.identities.map((i) => (i.identity === row.identity ? { ...i, names: [...i.names, temp], mainName: existing ? (i.mainName ?? temp) : temp } : i));
          rememberRegisteredName(dp, row.identity, temp);
          ctx.emit({ kind: "platform", network, walletId, change: { domain: "names" } });
        }
      } else {
        row.phase = "nameRegistered";
        dp.identities = dp.identities.map((i) => (i.identity === row.identity ? { ...i, names: [row.label], mainName: row.label } : i));
        ctx.emit({ kind: "platform", network, walletId, change: { domain: "names" } });
      }
      break;
    }
    case "nameRegistered":
    case "contested":
    case "profileCreated":
      // DP5-02 D15: the request to the inviter, last; refused for good, the row is done anyway.
      if (row.invitation?.inviter) row.invitation = { ...row.invitation, requestFailure: dp.requestRefusal ?? null };
      end(ctx, walletId, dp, row, d);
      // BL-153 D6: an open contest of the main identity is pending beside the names it owns.
      if (!existing || (row.contestEndsAt !== null && dp.identities.some((i) => i.identity === row.identity && i.isMain)))
        dp.status = row.contestEndsAt !== null
          ? { kind: "contestPending", identity: row.identity!, label: row.label, endsAt: row.contestEndsAt, votePollMs: ctx.world.launch.network.kind === "mainnet" ? 1_209_600_000 : 5_400_000, others: openVotes(dp.status).filter((v) => v.label !== row.label) }
          : { kind: "ready", main: row.identity! };
      break;
    default:
      return false;
  }
  row.updatedAt = now;
  changed(ctx, walletId, draft);
  return true;
}

/** `draft`'s run fails in its phase (a test's `failRegistration`): `retryable` keeps the row for
 * Continue; a name refusal (`name.*`) of a paid row ends it `done` with `nameFailure`, the identity
 * kept, and stops one not paid yet. */
export function failRun(ctx: Ctx, walletId: string, draft: string, code: string, retryable: boolean, d: Pick<RegistrationDeps, "dashpay" | "setLease">): boolean {
  const dp = d.dashpay(ctx.world, walletId);
  const row = dp.registrations.find((r) => r.draft === draft);
  if (!row || finished(row)) return false;
  if ((code.startsWith("name.") && (row.fundsCommitted || row.identity !== null)) || (row.identity && code === "platform.insufficient_credits")) {
    Object.assign(row, { nameFailure: code });
    end(ctx, walletId, dp, row, d);
    if (row.identity) dp.status = { kind: "ready", main: row.identity };
  } else {
    const failure: RegistrationFailure = { phase: row.phase, code, retryable, needed: null, available: null };
    Object.assign(row, { phase: "failed", failure });
    end(ctx, walletId, dp, row, d);
    settleStatus(dp);
  }
  row.updatedAt = secs(FIXTURE_NOW);
  changed(ctx, walletId, draft);
  return true;
}

/** The identity a registration created, holding `balance` credits. */
const createdIdentity = (balance: string): IdentitySummary => ({
  identity: NEW_IDENTITY,
  index: 0,
  names: [],
  mainName: null,
  namesUpdating: false,
  namesCheck: null,
  isMain: true,
  balance,
  balanceAsOf: FIXTURE_NOW.getTime(),
  balanceStale: false,
  hasDashpayKeys: true,
  profile: null,
  unverified: false,
  creditLevel: "ok",
});

/** The run parks (registration_flow.rs `Step::Park`): it ends with its lease, and the row keeps
 * its phase and wait for the user. */
function park(ctx: Ctx, walletId: string, dp: DashPayWorld, row: RegistrationStatus, d: Pick<RegistrationDeps, "setLease">) {
  Object.assign(row, { holdsKey: false, running: false });
  dp.runs = dp.runs.filter((x) => x !== row.draft);
  const lease = runLease(ctx.world, walletId);
  if (lease) d.setLease(ctx, { ...lease, state: { kind: "ended" }, keyExpiresInSecs: null });
}

/** The run ends: its row settles, its lease ends. */
function end(ctx: Ctx, walletId: string, dp: DashPayWorld, row: RegistrationStatus, d: Pick<RegistrationDeps, "setLease">) {
  if (row.phase !== "failed") row.phase = "done";
  row.waiting = null;
  park(ctx, walletId, dp, row, d);
}
