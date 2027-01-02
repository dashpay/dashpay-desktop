// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture backend (U-07): an engine-free stand-in for dw-app at the IPC boundary. It
// installs Tauri's mock IPC, so the renderer runs its real code path (the generated command
// wrappers and the `engine://event` listener) against a scenario's `World`.
//
// Never part of a production build: main.tsx reaches this module only through
// `if (__DW_FIXTURES__) await import(...)`, which `vite build` drops, and
// scripts/check-bundle.mjs fails the build if `FIXTURE_SENTINEL` shows up in `dist/`.

import { mockIPC } from "@tauri-apps/api/mocks";
import { HELD_PER_WALLET, HELD_TOTAL } from "../payments/heldNews";
import { agreeToServices } from "../services/agreed";
import { grantActivity } from "../tools/grant";
import { emit } from "@tauri-apps/api/event";
import { COMMANDS, ENGINE_EVENT, LOCKED_COMMANDS, SHELL_EVENT, type AppError, type AppEvent, type CommandName, type ShellEvent } from "../api/generated/commands";
import type { ConnectStep, HeldTransaction, PaymentSyncName, ConnectStepStatus, LinkRoute, MoveProgressStatus, MoveStage, MoveToCoreOutcome, PlatformFundOutcome, ShieldOutcome, ShieldedMoveOutcome, ShieldedSpendOutcome, ShellCommand, ThemeName, NetworkKind, UpdatePhase, SendRouteView } from "../api/generated/types";
import { NOT_PRIVATE_REASONS, type NotPrivateReason } from "../api/storeOpen";
import { startingPhase, UPDATE_FAULTS, type UpdateFault, type UpdatesWorld } from "./updates";
import {
  isErrorClass,
  notPrivateFailure,
  RESTORE_FAILURE_NAMES,
  restoreFailure,
  sampleError,
  STORE_SCREEN_NAMES,
  STORE_SCREENS,
  UPGRADE_NOTICE_NAMES,
  UPGRADE_NOTICES,
  type ErrorClass,
  type StoreScreenName,
  type UpgradeNoticeName,
} from "./errors";
import { landSend, pendingHandlers, switchedWorld } from "./pending";
import { landIncoming } from "./incoming";
import { CONNECT_REQUEST, CONNECT_STEP_DELAY_MS } from "./connect";
import { acceptOutgoing, HANDLERS, recordPhraseBackup, registrationRun, type Ctx } from "./handlers";
import { restarted } from "./registration";
import { buildWorld, DEFAULT_SCENARIO, FIXTURE_WALLET_ID, isScenario, type ScenarioName, type World } from "./scenarios";
import { withPrices } from "./rates";
import { lockPayment, receivePayment, type PaymentSource } from "./send";
import { moveAlias } from "./shielded";
import { answerRoute, payRoute } from "./sendRoute";
import { replaceWalletConnectProposals } from "./walletconnect";
import { FIXTURE_NOW } from "./wallet";
import { pageLanded } from "../app/shellBridge";
import { ui } from "../app/ui";
import { isLanguage, loadLanguage } from "../i18n";
import { FIXTURE_DATA_DIR, isLanguageTag } from "./settings";
import { trezorPromptsFor } from "./trezor";
import { forgetPricesDefault } from "../fiat/consent";
import { applyPhoneCoinJoin } from "./coinjoin";
import { answerPrompt, applyPhone, PHONE_LOCKS, PHONE_WALLETS, PROMPT_ANSWERS, promptFor, systemPrompt, type PhoneOptions, type PromptAnswer } from "./phone";

/** Present in every fixture build and in no production build (scripts/check-bundle.mjs). */
export const FIXTURE_SENTINEL = "dw-fixture-backend:U-07";

export interface FixtureOptions {
  scenario: ScenarioName;
  theme?: ThemeName | null;
  network?: NetworkKind;
  /** The fixture phone (`device=ios|android` with `phoneLock=`, `unlock=`, `prompt=`, `promptMs=`;
   * fixture/phone.ts): its lock, the vault's kind and the system prompt's answers. */
  phone?: PhoneOptions;
  /** The page runs behind dw-app's lock gate (`locked.rs`), as in the app: `main.tsx` asks for it. A
   * test of the handlers alone reaches the engine behind it. */
  lockGate?: boolean;
  /** `coinjoin=on|off`: a phone's CoinJoin option, which is off by default. */
  coinjoin?: "on" | "off";
  /** `spendUnconfirmed=off`: Settings ▸ Spend unconfirmed funds starts off. */
  spendUnconfirmedOff?: boolean;
  /** `unit=milliDash|microDash|duffs`: Settings ▸ Unit starts there. */
  unit?: "milliDash" | "microDash" | "duffs";
  /** `services=ask`: the swap services and the gift card sellers are not agreed to yet (services/agreed.ts);
   * every other fixture starts agreed. */
  servicesUnasked?: boolean;
  /** `giftCards=on`: the CTX gift cards already turned on for the scenario's network. */
  giftCards?: boolean;
  /** `paymentSync=starting|checking|stopped|rescanning|rescanInterrupted|rescanFirst|onHold|unread`: payments that move Dash to
   * the Dash wallet first are refused, or the question goes unanswered. */
  paymentSync?: PaymentSyncName | "unread";
  /** `offline=1`: SPV runs with no peers and has made no progress for a while (airplane mode). */
  offline?: boolean;
  /** `replacedVault=N` (1–9): N copies of earlier vaults a recovery left stay beside the vault. */
  replacedVault?: number;
  /** Commands that reject with a sample of the error class instead of running. */
  failures?: Partial<Record<CommandName, ErrorClass>>;
  /** Every engine command answers after this many ms (loading states). `launch_info` does not
   * wait: dw-app answers it from its launch options, before the window shows anything. */
  delayMs?: number;
  /** Commands held from the page's start (`hold=<command>`): every call to `command` waits until
   * `release(command)` is called, so a refetch under load cannot overtake the held first read.
   * A relaunch holds them again. */
  holds?: CommandName[];
  /** The saved language (`lang=<tag>`, MP-14): a shipped one or a pseudo-locale (`en-XA` long,
   * `ar-XB` right to left). Applied on every load, a relaunch's included. */
  language?: string;
  /** `savedLang=<tag>`: any well-formed tag as a hand-edited or older settings file may hold it
   * (`EN`, `pt-BR`), shipped or not. Seeds a fresh world only, so a relaunch keeps what was saved. */
  savedLanguage?: string;
  /** This copy's update availability (`updates=<availability>`, PK-03); with `update=<version>`, the
   * version the stable feed serves, `updatePhase=<kind>` the phase it starts in and
   * `updateFault=<fault>` what goes wrong next. `updateCandidate=<version>` makes the build a release
   * candidate (`<appVersion>-rc.1`) that reads both feeds, the candidate one serving `<version>`;
   * `updateTrack=candidate` saves the choice of release candidates. */
  updates?: UpdatesWorld["availability"];
  updateServes?: string;
  updateCandidate?: string;
  updateTrack?: "stable" | "candidate";
  updatePhase?: UpdatePhase["kind"];
  updateFault?: UpdateFault;
  /** `openRefused=<screen>`: `open_network` refuses the wallet data with one of `screen_for`'s screens
   * (a fresh world only). */
  openRefused?: StoreScreenName;
  /** `notPrivate=<reason>`: `open_network` refuses the data root as one others can change (a fresh world only). */
  notPrivate?: NotPrivateReason;
  /** `capture=unavailable`: the shell cannot keep a shown secret out of screenshots (iOS, Linux). */
  captureUnavailable?: boolean;
  /** `pin=unsupported`: no PIN flow is offered and the PIN commands refuse, as in the app today.
   * `pin=noHardware` is a phone's: the build offers PINs, the device can't keep one (PhoneOptions). */
  pinUnsupported?: boolean;
  /** `backup=pending`: the open wallet was made with "Later" (its phrase not yet backed up). */
  backupPending?: boolean;
  /** `storageInUse=retry|restart`: `open_network` finds the data still held, once or until a restart
   * (a fresh world only). */
  storageInUse?: "retry" | "restart";
  /** `openRestore=<state>:<cause>`: `open_network` stops at a restore the user asked for (a fresh world
   * only). */
  openRestore?: string;
  /** `openRetry=yes`: `open_network` stops on the machine while it upgrades the store (a fresh world only). */
  openRetry?: boolean;
  /** `addressSendsOff=yes`: a build that keeps the Platform addresses' funds paths off on mainnet (a fresh
   * world only). */
  addressSendsOff?: boolean;
  /** `upgradeNotice=<name>`: `open_network` carries the store upgrade's notice (a fresh world only). */
  upgradeNotice?: UpgradeNoticeName;
  /** `restoreAvailable=yes|no`: whether a verified snapshot is there to restore (a fresh world only). */
  restoreAvailable?: boolean;
  /** `restored=yes`: the network's wallet data was restored and RESTORED is still set (a fresh world only). */
  restored?: boolean;
  /** `mainnetLook=1`: deterministic mainnet presentation for release screenshots (mainnet network,
   * fresh USD prices, 1.0.0 version label, and mainnet-shaped seeded addresses and masternode ports
   * on the initial fixture world). */
  mainnetLook?: boolean;
  /** `wcConfigured=yes|no`: whether DW_WALLETCONNECT_PROJECT_ID is configured in the fixture world. */
  wcConfigured?: boolean;
  /** `wcPersistenceBlocked=yes|no`: simulate an unreadable saved WalletConnect state file. */
  wcPersistenceBlocked?: boolean;
  /** `wcVerify=verified|unverified|domainMismatch|scam`: verification status on paired proposals. */
  wcVerify?: "verified" | "unverified" | "domainMismatch" | "scam";
  /** `trezorPin=<positions>`: the Trezor asks for its PIN, these grid positions (7 8 9 / 4 5 6 / 1 2 3). */
  trezorPin?: string;
  /** `trezorPassphrase=standard|hidden`: the Trezor asks for a passphrase; the account added is the standard or a hidden wallet's. */
  trezorPassphrase?: "standard" | "hidden";
}

export interface FixtureHandle {
  readonly sentinel: string;
  /** How the phone's next system prompts end (fixture/phone.ts); the last one stays. */
  setPromptAnswers(answers: PromptAnswer[]): void;
  /** Ends a held system prompt (`prompt=hold`). */
  answerPrompt(answer: Exclude<PromptAnswer, "hold">): void;
  /** Grants asked for and ended so far (`tools/grant.ts`'s `grantActivity`). */
  grants(): { asked: number; settled: number };
  readonly scenario: ScenarioName;
  readonly world: World;
  /** Injects an event at the renderer boundary. */
  emit(event: AppEvent): void;
  /** A payment of `duffs` arrives at the wallet's current receiving address (the next one is current
   * from then on), learned live or by the catch-up scan (`source`). Returns the address paid. */
  receivePayment(duffs: number, walletId?: string, to?: string, source?: PaymentSource): string;
  /** The InstantSend lock of an `unlocked` payment arrives. */
  lockPayment(txid: string, walletId?: string): void;
  /** Queues links as dw-app's shell routed them and says so (`linksPending`), as a clicked link
   * or a second launch would. */
  deliverLinks(routes: LinkRoute[]): void;
  /** A native menu or tray command. Settles once the newest page landing is over (the focus a
   * navigation moves to its page), so a step after it never races that move. Under a paused page
   * clock no frame runs: send `shellEvent({ kind: "command", command })` instead. */
  shellCommand(command: ShellCommand): Promise<void>;
  /** Any other shell event (`pasted` from the system Paste button, `presence`). */
  shellEvent(event: ShellEvent): void;
  /** Every pending WalletConnect proposal goes away and a different dapp proposes. */
  replaceWalletConnectProposals(): void;
  /** The app's language as Settings ▸ General sets it, with no navigation: what is open stays open. */
  setLanguage(tag: string | null): Promise<void>;
  /** Makes `command` reject with a sample of `cls` from now on (`null` clears it). */
  fail(command: CommandName, cls: ErrorClass | AppError | null): void;
  /** Holds the next call of `command`: it answers from the world as it is when called, a result
   * or an error, but only once the returned function is called (a reply that arrives late).
   * `untilReleased`: every call until then, not the next alone. */
  hold(command: CommandName, atMoveStage?: MoveStage, untilReleased?: boolean): () => void;
  /** Delays the next successful move's settled event while allowing its reply through. */
  holdMoveSettlement(): () => void;
  /** Releases the call a `hold=` URL option held at the start (no-op when none is out). */
  release(command: CommandName): void;
  /** Every command called so far, in order. */
  readonly calls: string[];
  /** The engine's automatic step 2 pays the two-step payment `id` (`sendRoute.ts`); `false` when
   * no such payment is armed and on its way. */
  payRoute(id: string, walletId?: string): boolean;
  /** The hand-off of two-step payment `id` ends: it reads `state` and `auto`. */
  answerRoute(id: string, state: SendRouteView["state"], auto?: SendRouteView["auto"], walletId?: string): void;
  /** Platform takes a held send after all (its row becomes `done`, the credits are debited), with
   * no signal to the app, as the engine settles it between two reads. */
  landPlatformSend(id: string): void;
  /** Holds back the arrival of each later move between two balances (`incoming_transfers` lists it). */
  deferArrivals(): void;
  /** Every held arrival reaches its destination. */
  landIncoming(): void;
  /** One step of `draft`'s registration run, where the network would answer (DP1-09);
   * `false` when it has no run. */
  advanceRegistration(draft: string, walletId?: string): boolean;
  /** `draft`'s run fails with `code`: `retryable` keeps it for Continue; a `name.*` code ends it
   * with the identity but no name. */
  failRegistration(draft: string, code: string, retryable: boolean, walletId?: string): boolean;
  /** The other side accepts the main identity's pending request to `contact` (DP2-02);
   * `false` when none waits. */
  acceptRequest(contact: string, walletId?: string): boolean;
  /** Quits and relaunches the app (DP1-09): the world as the engine left it on disk, without
   * its grants, leases and runs, and the vault locked. Reloads the page. */
  relaunch(): void;
  /** The renderer's clock (`Backend.now`). A test may move it; the handlers keep FIXTURE_NOW. */
  now: Date;
  readonly locale: string;
  /** `pin=unsupported`: the build makes no PIN wallets, as the app's until its PIN commands land. */
  readonly pinSupported: boolean;
}

const notImplemented = (call: string): AppError => ({
  code: "platform.not_implemented",
  message: `the fixture backend has no handler for ${call}`,
  data: { kind: "call", call },
});

/** As dw-app's `REFUSED_AFTER`. */
const REFUSED_AFTER_MS = 2_000;

const UPDATE_AVAILABILITIES: UpdatesWorld["availability"][] = ["available", "notInThisBuild", "flatpak", "packageManager", "notInstalled", "moveToApplications"];
const UPDATE_PHASES: UpdatePhase["kind"][] = ["idle", "checking", "upToDate", "found", "downloaded", "downloading", "installing", "installed", "restartRequired"];

function oneOf<T extends string>(p: URLSearchParams, name: string, allowed: readonly T[]): T | undefined {
  const v = p.get(name);
  if (v !== null && !allowed.includes(v as T)) throw new Error(`unknown ${name}=${v}`);
  return (v ?? undefined) as T | undefined;
}

/** Where `relaunch` leaves the world for the next page load (one tab's session). */
const RELAUNCH_KEY = "dw-fixture-relaunch";
const MOVE_COMMANDS = new Set(["shield_from_core", "unshield_to_core", "unshield_to_platform", "platform_fund", "resume_platform_fund", "platform_move_to_core", "platform_shield", "shielded_move", "shielded_move_finish", "cardsrelay_gift_card_pay_shielded"]);

type FixtureAnswer = { result: unknown } | { error: unknown };

/** The call's closing progress, or `null` for none: a move that stopped with no refusal (the user's). */
function moveOutcome(answer: FixtureAnswer): MoveProgressStatus | null {
  if ("error" in answer) {
    const code = (answer.error as Partial<AppError> | null)?.code ?? "internal";
    return code === "platform.broadcast_unknown" ? { kind: "pending" } : { kind: "failed", code };
  }
  const result = answer.result as ShieldOutcome | ShieldedSpendOutcome | PlatformFundOutcome | MoveToCoreOutcome | ShieldedMoveOutcome;
  if ("txid" in result && !("state" in result)) return { kind: "done" };
  // A move out of Shielded as the engine reports it (`move_progress::move_outcome`).
  if ("view" in result) {
    const v = result.view.state;
    if (v === "done") return { kind: "done" };
    if (v === "stopped" || v === "unreadable") return result.stopped === null ? null : { kind: "failed", code: result.stopped };
    return { kind: "pending" };
  }
  const { state } = result;
  if (typeof state === "string") {
    const confirmed = state === "done" && (!("winnerKnown" in result) || result.winnerKnown !== false);
    return { kind: confirmed ? "done" : "pending" };
  }
  if (state.kind === "applied" || state.kind === "alreadyAdded") return { kind: "done" };
  if (state.kind === "notApplied") return { kind: "failed", code: state.error };
  return { kind: "pending" };
}

/** The world `relaunch` left, if this load is one; consumed. */
function relaunchedWorld(): World | null {
  if (typeof sessionStorage === "undefined") return null;
  const saved = sessionStorage.getItem(RELAUNCH_KEY);
  if (saved === null) return null;
  sessionStorage.removeItem(RELAUNCH_KEY);
  return restarted(JSON.parse(saved) as World);
}

/** Rewrites seeded testnet-shaped fixture fields (Shielded, Platform, wallet rows/coins and
 * masternode addresses/ports) to mainnet-shaped values for product screenshots. */
function applyMainnetLook(world: World) {
  const mainnetAddr = (address: string | null) => (address?.startsWith("y") ? `X${address.slice(1)}` : address);
  const mainnetBech32 = (address: string | null) => (address?.startsWith("tdash1") ? address.slice(1) : address);
  const mainnetService = (service: string | null) => (service ? service.replace(/:19999$/, ":9999") : service);

  withPrices(world);
  world.launch = { ...world.launch, appVersion: "1.0.0", buildVersion: "1.0.0" };

  if (world.pending.shielded) {
    world.pending.shielded.address = mainnetBech32(world.pending.shielded.address) ?? world.pending.shielded.address;
    for (const item of world.pending.shielded.activity) {
      item.counterparty = mainnetBech32(item.counterparty);
    }
  }

  if (world.pending.platform) {
    const p = world.pending.platform;
    p.receive = { ...p.receive, address: mainnetBech32(p.receive.address) ?? p.receive.address };
    p.addresses = p.addresses.map((a) => ({ ...a, address: mainnetBech32(a.address) ?? a.address }));
    p.activity = p.activity.map((item) => ({
      ...item,
      address: mainnetBech32(item.address),
      to: mainnetBech32(item.to),
    }));
  }

  for (const w of world.wallets) {
    for (const row of w.rows) row.address = mainnetAddr(row.address);
    for (const coin of w.coins) coin.address = mainnetAddr(coin.address) ?? coin.address;
  }

  const m = world.masternodes;
  if (m.listState.height !== null) m.listState = { ...m.listState, height: 2_184_880 };
  for (const item of m.listed) {
    item.facts = {
      ...item.facts,
      service: mainnetService(item.facts.service),
      votingAddress: mainnetAddr(item.facts.votingAddress) ?? item.facts.votingAddress,
      platformHttpPort: item.facts.platformHttpPort === 1443 ? 443 : item.facts.platformHttpPort,
    };
  }
  for (const row of m.rows) {
    row.service = mainnetService(row.service);
    row.payoutAddress = mainnetAddr(row.payoutAddress);
  }
  for (const list of Object.values(m.payouts)) {
    for (const p of list) p.address = mainnetAddr(p.address) ?? p.address;
  }
}

export function installFixture(opts: FixtureOptions): FixtureHandle {
  const carried = relaunchedWorld() ?? switchedWorld();
  const world = carried ?? buildWorld(opts.scenario, opts.theme ?? null);
  if (!opts.servicesUnasked) agreeToServices(["swap", "ctx", "piggy", "bitrefill", "cardsrelay"]);
  // A new world is a fresh install: prices' once-per-install default (fiat/consent.tsx) is due again.
  if (!carried) forgetPricesDefault();
  if (!carried && opts.mainnetLook) applyMainnetLook(world);
  // Before the phone: its PIN failures read the backup (a pending one never destroys the PIN).
  if (!carried && opts.backupPending) for (const w of world.wallets.filter((x) => !x.summary.watchOnly).slice(0, 1)) recordPhraseBackup(world, w.summary.walletId, "pending");
  if (!carried && opts.phone) applyPhone(world, opts.phone);
  if (!carried && opts.phone) applyPhoneCoinJoin(world, opts.coinjoin);
  if (!carried && opts.spendUnconfirmedOff) world.settings.spendUnconfirmedChange = false;
  if (!carried && opts.unit) world.settings.ui = { ...world.settings.ui, unit: opts.unit };
  if (world.phone && opts.phone?.promptMs !== undefined) world.phone.promptMs = opts.phone.promptMs;
  if (!carried && opts.savedLanguage) world.settings.ui = { ...world.settings.ui, language: opts.savedLanguage };
  if (opts.language) world.settings.ui = { ...world.settings.ui, language: opts.language };
  if (opts.updates) world.updates.availability = opts.updates;
  if (opts.updateServes) world.updates.serves = opts.updateServes;
  if (opts.updateCandidate) {
    world.updates.feeds = { stable: true, candidate: true };
    world.updates.servesCandidate = opts.updateCandidate;
    world.launch.buildVersion = `${world.launch.appVersion}-rc.1`;
  }
  if (opts.updateTrack) world.settings.ui = { ...world.settings.ui, updateChannel: opts.updateTrack };
  if (opts.updatePhase) {
    const onCandidates = world.updates.feeds.candidate && world.settings.ui.updateChannel === "candidate";
    world.updates.phaseChannel = onCandidates ? "candidate" : "stable";
    world.updates.phase = startingPhase(opts.updatePhase, (onCandidates ? world.updates.servesCandidate : world.updates.serves) ?? "0.0.0");
  }
  if (opts.updateFault) world.updates.fault = opts.updateFault;
  if (opts.network) {
    world.launch.network = { kind: opts.network, dirName: opts.network, unitName: opts.network === "mainnet" ? "DASH" : "tDASH" };
    world.pending.networkChoice = { chosen: opts.network === "testnet" ? "mainnet" : "testnet", saved: true };
    world.networkForced = true;
  }
  if (!carried && opts.replacedVault) world.lock = { ...world.lock, replacedVaultCopies: opts.replacedVault };
  if (!carried && opts.paymentSync) world.paymentSync = opts.paymentSync;
  if (!carried && opts.offline) world.sync = { ...world.sync, running: true, connectedPeers: 0, caughtUp: false, secondsSinceProgress: 90 };
  if (!carried && opts.giftCards) world.settings.ui = { ...world.settings.ui, ctxGiftCardsNetworks: [world.launch.network.dirName] };
  const dataDir = `${FIXTURE_DATA_DIR}/${world.launch.network.dirName}`;
  if (!carried && opts.openRefused) world.openRefusal = STORE_SCREENS[opts.openRefused](dataDir);
  if (!carried && opts.notPrivate) world.openNotPrivate = notPrivateFailure(opts.notPrivate, FIXTURE_DATA_DIR);
  if (opts.captureUnavailable) world.captureUnavailable = true;
  if (!carried && opts.storageInUse) world.storageHeld = { retryable: opts.storageInUse === "retry" };
  if (!carried && opts.openRestore) world.openRestore = restoreFailure(opts.openRestore, dataDir);
  if (!carried && opts.openRetry) world.openRetry = true;
  if (!carried && opts.addressSendsOff) world.addressSendsOff = true;
  if (!carried && opts.upgradeNotice) world.upgradeNotice = UPGRADE_NOTICES[opts.upgradeNotice];
  if (!carried && opts.restoreAvailable !== undefined) world.restoreAvailable = opts.restoreAvailable;
  if (!carried && opts.restored) world.restored = true;
  if (opts.wcConfigured !== undefined) world.walletConnect = { ...world.walletConnect, configured: opts.wcConfigured };
  if (opts.wcPersistenceBlocked !== undefined) {
    world.walletConnect = { ...world.walletConnect, persistenceBlocked: opts.wcPersistenceBlocked };
  }
  if (opts.wcVerify !== undefined) {
    world.walletConnect = { ...world.walletConnect, verifyStatus: opts.wcVerify };
  }
  if (!carried && (opts.trezorPin || opts.trezorPassphrase)) {
    world.settings.trezor = { pin: opts.trezorPin, passphrase: opts.trezorPassphrase !== undefined, account: opts.trezorPassphrase };
  }
  const failures = new Map(Object.entries(opts.failures ?? {}) as [CommandName, ErrorClass | AppError][]);
  const calls: string[] = [];
  let heldSettlement: Promise<void> | null = null;
  const held = new Map<string, { promise: Promise<void>; atMoveStage?: MoveStage; untilReleased?: boolean }>();
  const startHold = (command: string, atMoveStage?: MoveStage, untilReleased = false) => {
    let release = () => {};
    const entry = { promise: new Promise<void>((r) => (release = r)), atMoveStage, untilReleased };
    held.set(command, entry);
    return () => {
      if (held.get(command) === entry) held.delete(command);
      release();
    };
  };
  /** The moves held in their check, each with what ends it for `cancel_move_check`. */
  const checks = new Map<number, () => void>();
  const startReleases = new Map<string, () => void>();
  for (const c of opts.holds ?? []) startReleases.set(c, startHold(c, undefined, true));
  const relaunch = () => {
    sessionStorage.setItem(RELAUNCH_KEY, JSON.stringify(world));
    location.reload();
  };
  const deliverEvent = (event: AppEvent) => void emit(ENGINE_EVENT, event);
  let heldTransactions: HeldTransaction[] = [];
  const ctx: Ctx = {
    world,
    emit: (event) => {
      const { kind } = event;
      if (kind === "sessionOpened" || kind === "sessionClosed" || (kind === "vaultLockState" && event.state === "noVault"))
        heldTransactions = [];
      if (kind === "walletRemoved") heldTransactions = heldTransactions.filter((payment) => payment.walletId !== event.walletId);
      if (world.lock.state === "locked" && kind === "newTransactions") {
        const fresh = new Set(event.txids.filter((_, i) => !event.catchUp || event.live[i] === true));
        heldTransactions = heldTransactions.filter((p) => p.walletId !== event.walletId || !fresh.has(p.txid));
        heldTransactions.push(...[...fresh].map((txid) => ({ walletId: event.walletId, txid })));
        let walletCount = 0;
        heldTransactions = heldTransactions.reverse().filter((p) => p.walletId !== event.walletId || ++walletCount <= HELD_PER_WALLET).slice(0, HELD_TOTAL).reverse();
        return;
      }
      if (opts.lockGate && world.lock.state === "locked") {
        if (kind === "moveProgress" || kind === "appConnectProgress") return;
        if (kind === "historyChanged") return deliverEvent({ kind: "receiveAddressChanged", network: event.network });
        if (kind === "leaseChanged" || kind === "dispatchResolved") return deliverEvent({ kind: "lockReconcileChanged", network: event.network });
      }
      deliverEvent(event);
    },
    emitShell: (event) => void emit(SHELL_EVENT, event),
    relaunch,
  };

  const UNDELAYED = new Set(["launch_info", "ui_settings"]);
  mockIPC(
    async (cmd, payload) => {
      // A move out of Shielded of one transition is the ordinary spend: it is booked as that command.
      const key = moveAlias(world, cmd, payload) ?? cmd;
      calls.push(key);
      if (opts.lockGate && world.lock.state === "locked" && !LOCKED_COMMANDS.includes(cmd as CommandName) && cmd in COMMANDS) {
        await new Promise((r) => setTimeout(r, REFUSED_AFTER_MS));
        throw { code: "vault.locked", message: "the wallet is locked", data: { kind: "lockGate" } } satisfies AppError;
      }
      // `delay` is a slow engine; the launch reads are dw-app's own, before any engine (U-04 D29).
      if (opts.delayMs && !UNDELAYED.has(cmd)) await new Promise((r) => setTimeout(r, opts.delayMs));
      if (cmd === "take_held_transactions") {
        if (world.lock.state === "locked")
          throw { code: "vault.locked", message: "the wallet is locked", data: { kind: "lockGate" } } satisfies AppError;
        const { network } = payload as { network: string };
        return network === world.launch.network.dirName ? heldTransactions.splice(0) : [];
      }
      const cls = failures.get(key as CommandName);
      const { walletId, progressId } = (payload ?? {}) as { walletId?: string; progressId?: number };
      if (cmd === "cancel_move_check") {
        const end = checks.get(progressId!);
        end?.();
        return end !== undefined;
      }
      const network = world.launch.network.dirName;
      const progress = (MOVE_COMMANDS.has(key) && walletId && typeof progressId === "number")
        ? (stage: MoveStage, status: MoveProgressStatus, approved = false) => ctx.emit({
          kind: "moveProgress", network, walletId, progressId, stage, status,
          canCancel: stage === "checkTransfer" && status.kind === "running" && !approved,
        })
        : null;
      // A held call that is set to fail fails late, as it answers.
      if (cls && !held.has(key) && !progress) throw typeof cls === "string" ? sampleError(cls) : cls;
      const handler = (HANDLERS[cmd as CommandName] ?? pendingHandlers()[cmd]) as ((args: unknown, ctx: Ctx) => unknown) | undefined;
      if (!handler) throw notImplemented(cmd);
      // The phone's system prompt comes first, as dw-app shows it before it reads the device secret.
      const asked = promptFor(world, cmd, (payload ?? {}) as Record<string, unknown>);
      if (asked && world.phone) await systemPrompt(world.phone, asked.prompt, asked.biometricOnly);
      const inCheck = held.get(key);
      if (progress && inCheck?.atMoveStage === "checkTransfer") {
        // Held before anything of it ran, as the engine checks it: what its world is by then decides.
        held.delete(key);
        progress("checkTransfer", { kind: "running" });
        const cancelled = await Promise.race([inCheck.promise.then(() => false), new Promise<boolean>((r) => checks.set(progressId!, () => r(true)))]);
        checks.delete(progressId!);
        if (!cancelled) progress("checkTransfer", { kind: "running" }, true);
        else {
          progress("checkTransfer", { kind: "failed", code: "platform.cancelled" });
          throw { code: "platform.cancelled", message: "fixture: cancelled before anything was sent", data: null } satisfies AppError;
        }
      }
      const stages: MoveStage[] = ["checkTransfer"];
      const answered: (() => void)[] = [];
      const callContext: Ctx = { ...ctx, whenAnswered: (then) => void answered.push(then), ...(progress ? { moveStage: (stage) => stages.push(stage) } : {}) };
      let answer: FixtureAnswer;
      try {
        if (cls === "artifact" && progress) {
          if (cmd === "shield_from_core" || cmd === "platform_fund") stages.push("coreAssetLock");
          else if (cmd === "resume_platform_fund") stages.push("confirmCoreLock", "platformSubmission");
          else if (cmd === "platform_move_to_core") stages.push("buildPlatformWithdrawal", "platformSubmission");
          else stages.push("shieldedProof", "platformSubmission");
        }
        if (cls) throw typeof cls === "string" ? sampleError(cls) : cls;
        const prompts = trezorPromptsFor(world, cmd, payload);
        if (prompts) await prompts;
        // A command that answers nothing answers `null` over the app's IPC.
        answer = { result: handler(payload ?? {}, callContext) ?? null };
      } catch (error) {
        answer = { error };
      }
      const last = stages[stages.length - 1];
      const release = held.get(key);
      if (release) {
        if (!release.untilReleased) held.delete(key);
        const pause = release.atMoveStage ? stages.indexOf(release.atMoveStage) : Math.min(1, stages.length - 1);
        for (const stage of stages.splice(0, Math.max(1, pause + 1))) progress?.(stage, { kind: "running" });
        // A refusal that comes meanwhile is the caller's, once the answer is let go.
        if ("result" in answer) Promise.resolve(answer.result).catch(() => null);
        await release.promise;
      }
      for (const then of answered) then();
      if (cmd === "app_connect_approve" && walletId) {
        const { linkId } = (payload ?? {}) as { linkId?: string };
        const link = linkId ? world.connect?.[linkId] : undefined;
        const emitConnect = (step: ConnectStep, status: ConnectStepStatus) =>
          ctx.emit({ kind: "appConnectProgress", network, walletId, request: CONNECT_REQUEST, step, status });
        if (link?.outcome === "slowSteps" && !("error" in answer)) {
          const wait = () => new Promise((r) => setTimeout(r, link.stepDelayMs ?? CONNECT_STEP_DELAY_MS));
          await wait();
          emitConnect("keys", "active");
          await wait();
          emitConnect("keys", "done");
          emitConnect("confirm", "active");
          await wait();
          emitConnect("confirm", "done");
          emitConnect("send", "active");
          await wait();
          emitConnect("send", "done");
        } else if (!("error" in answer)) {
          emitConnect("keys", "active");
          emitConnect("keys", "done");
          emitConnect("confirm", "active");
          emitConnect("confirm", "done");
          emitConnect("send", "active");
          emitConnect("send", "done");
        }
      }
      if (progress) {
        for (const stage of stages) progress(stage, { kind: "running" });
        const status = moveOutcome(answer);
        if (status?.kind === "done" && heldSettlement) {
          void heldSettlement.then(() => progress(last, status));
          heldSettlement = null;
        } else if (status) progress(last, status);
      }
      if ("error" in answer) throw answer.error;
      return answer.result;
    },
    { shouldMockEvents: true },
  );

  return {
    sentinel: FIXTURE_SENTINEL,
    setPromptAnswers: (answers) => {
      if (world.phone) world.phone.answers = answers.length > 0 ? answers : ["ok"];
    },
    answerPrompt,
    grants: () => ({ ...grantActivity }),
    scenario: opts.scenario,
    world,
    emit: deliverEvent,
    receivePayment: (duffs, walletId = FIXTURE_WALLET_ID, to, source) => receivePayment(ctx, walletId, duffs, to, source),
    lockPayment: (txid, walletId = FIXTURE_WALLET_ID) => lockPayment(ctx, walletId, txid),
    deliverLinks: (routes) => {
      world.links.push(...routes);
      void emit(SHELL_EVENT, { kind: "linksPending" } satisfies ShellEvent);
    },
    shellCommand: async (command) => {
      await emit(SHELL_EVENT, { kind: "command", command } satisfies ShellEvent);
      await pageLanded();
    },
    shellEvent: (event) => void emit(SHELL_EVENT, event),
    replaceWalletConnectProposals: () => {
      replaceWalletConnectProposals(world);
      void emit(SHELL_EVENT, { kind: "walletConnectChanged" } satisfies ShellEvent);
    },
    setLanguage: (language) => {
      ui.set({ prefs: { ...ui.get().prefs, language } });
      return loadLanguage();
    },
    fail: (command, cls) => (cls ? failures.set(command, cls) : failures.delete(command)),
    hold: startHold,
    holdMoveSettlement: () => {
      let release = () => {};
      heldSettlement = new Promise<void>((resolve) => (release = resolve));
      return release;
    },
    release: (command) => {
      startReleases.get(command)?.();
      startReleases.delete(command);
    },
    advanceRegistration: (draft, walletId = FIXTURE_WALLET_ID) => registrationRun.advance(ctx, walletId, draft),
    failRegistration: (draft, code, retryable, walletId = FIXTURE_WALLET_ID) => registrationRun.fail(ctx, walletId, draft, code, retryable),
    acceptRequest: (contact, walletId = FIXTURE_WALLET_ID) => acceptOutgoing(ctx, walletId, contact),
    relaunch,
    calls,
    deferArrivals: () => void (world.incoming = { defer: true, arrivals: world.incoming?.arrivals ?? [] }),
    landIncoming: () => landIncoming(ctx),
    payRoute: (id, walletId = FIXTURE_WALLET_ID) => payRoute(ctx, walletId, id),
    answerRoute: (id, state, auto, walletId = FIXTURE_WALLET_ID) => answerRoute(ctx, walletId, id, state, auto),
    landPlatformSend: (id) => {
      if (world.pending.platform) landSend(world.pending.platform, id);
    },
    now: FIXTURE_NOW,
    locale: "en-US",
    pinSupported: !opts.pinUnsupported,
  };
}

const PIN_OPTIONS = ["unsupported", "noHardware"] as const;

/** `?scenario=<name>&theme=light|dark&network=mainnet|testnet|regtest&mainnetLook=1&lang=<tag>&savedLang=<tag>&updates=<availability>&update=<version>&updatePhase=<kind>&updateFault=<fault>&fail=<command>:<class>&hold=<command>&delay=<ms>&openRefused=<screen>&notPrivate=<reason>&capture=unavailable&pin=unsupported|noHardware&pinUnknown=<n>&backup=pending&storageInUse=retry|restart&openRestore=<state>:<cause>&restoreAvailable=yes|no&restored=yes&trezorPin=<positions>&trezorPassphrase=standard|hidden`. `fail` and `hold` repeat; an
 * `error-<class>` scenario is `funded` with `list_wallets` failing with that class. Unknown
 * names throw, so a typo in a test URL fails loudly instead of showing the default. */
export function fixtureOptionsFromUrl(search: string): FixtureOptions {
  const p = new URLSearchParams(search);
  const t = p.get("theme");
  const theme: ThemeName | null = t === "light" || t === "dark" ? t : null;
  const n = p.get("network");
  const network: NetworkKind | undefined = n === "mainnet" || n === "testnet" || n === "regtest" ? n : undefined;
  const failures: Partial<Record<CommandName, ErrorClass>> = {};
  let scenario: ScenarioName = DEFAULT_SCENARIO;
  const name = p.get("scenario");
  if (name?.startsWith("error-")) {
    const cls = name.slice("error-".length);
    if (!isErrorClass(cls)) throw new Error(`unknown error class ${cls}`);
    failures.list_wallets = cls;
  } else if (name !== null) {
    if (!isScenario(name)) throw new Error(`unknown fixture scenario ${name}`);
    scenario = name;
  }
  for (const f of p.getAll("fail")) {
    const [command, cls] = f.split(":");
    if (!Object.hasOwn(COMMANDS, command) || !cls || !isErrorClass(cls)) throw new Error(`bad fail=${f}: expected <command>:<error class>`);
    failures[command as CommandName] = cls;
  }
  const holds: CommandName[] = [];
  for (const c of p.getAll("hold")) {
    if (!Object.hasOwn(COMMANDS, c)) throw new Error(`bad hold=${c}: not a command`);
    holds.push(c as CommandName);
  }
  const saved = p.get("savedLang");
  if (saved !== null && !isLanguageTag(saved)) throw new Error(`bad savedLang=${saved}: not a language tag`);
  if (saved !== null && p.has("lang")) throw new Error("give lang= or savedLang=, not both");
  const savedLanguage = saved ?? undefined;
  const language = p.get("lang") ?? undefined;
  if (language !== undefined && !isLanguage(language)) throw new Error(`unknown language ${language}`);
  const servicesUnasked = oneOf(p, "services", ["ask"] as const) === "ask" || undefined;
  const updates = oneOf(p, "updates", UPDATE_AVAILABILITIES);
  const updateServes = p.get("update") ?? undefined;
  const updateCandidate = p.get("updateCandidate") ?? undefined;
  const updateTrack = oneOf(p, "updateTrack", ["stable", "candidate"] as const);
  const updatePhase = oneOf(p, "updatePhase", UPDATE_PHASES);
  const updateFault = oneOf(p, "updateFault", UPDATE_FAULTS);
  const delay = Number(p.get("delay") ?? 0);
  const openRefused = oneOf(p, "openRefused", STORE_SCREEN_NAMES);
  const notPrivate = oneOf(p, "notPrivate", NOT_PRIVATE_REASONS);
  const captureUnavailable = oneOf(p, "capture", ["unavailable"] as const) === "unavailable" || undefined;
  const storageInUse = oneOf(p, "storageInUse", ["retry", "restart"] as const);
  const openRestore = oneOf(p, "openRestore", RESTORE_FAILURE_NAMES);
  const available = oneOf(p, "restoreAvailable", ["yes", "no"] as const);
  const openRetry = oneOf(p, "openRetry", ["yes"] as const) === "yes" || undefined;
  const addressSendsOff = oneOf(p, "addressSendsOff", ["yes"] as const) === "yes" || undefined;
  const upgradeNotice = oneOf(p, "upgradeNotice", UPGRADE_NOTICE_NAMES);
  const restored = oneOf(p, "restored", ["yes"] as const) === "yes" || undefined;
  const mainnetLook = oneOf(p, "mainnetLook", ["1", "yes"] as const) !== undefined || undefined;
  const wcCfg = oneOf(p, "wcConfigured", ["yes", "no"] as const);
  const wcBlocked = oneOf(p, "wcPersistenceBlocked", ["yes", "no"] as const);
  const wcVerify = oneOf(p, "wcVerify", ["verified", "unverified", "domainMismatch", "scam"] as const);
  const trezorPin = p.get("trezorPin") ?? undefined;
  if (trezorPin !== undefined && !/^[1-9]{1,50}$/.test(trezorPin)) throw new Error(`bad trezorPin=${trezorPin}: expected 1 to 50 grid positions 1-9`);
  const trezorPassphrase = oneOf(p, "trezorPassphrase", ["standard", "hidden"] as const);
  const os = oneOf(p, "device", ["ios", "android"] as const);
  const promptMs = p.has("promptMs") ? Number(p.get("promptMs")) : undefined;
  const answers = p.getAll("prompt").map((a) => {
    if (!(PROMPT_ANSWERS as readonly string[]).includes(a)) throw new Error(`bad prompt=${a}: expected ${PROMPT_ANSWERS.join("|")}`);
    return a as PromptAnswer;
  });
  const biometricsAlias = p.get("biometrics") === "1" ? ("biometric" as const) : undefined;
  const phone: PhoneOptions | undefined = os && {
    os,
    lock: oneOf(p, "phoneLock", PHONE_LOCKS) ?? "biometric",
    wallet: oneOf(p, "unlock", PHONE_WALLETS) ?? biometricsAlias ?? "pin",
    answers,
    shortPin: oneOf(p, "pinDigits", ["4", "6"] as const) === "4" || undefined,
    pinLengthUnread: p.has("pinLengthUnread") ? Math.max(0, Math.min(10, Math.trunc(Number(p.get("pinLengthUnread"))) || 0)) : undefined,
    pinFailed: p.has("pinFailed") ? Math.max(0, Math.min(10, Math.trunc(Number(p.get("pinFailed"))) || 0)) : undefined,
    pinInvalidated: p.get("pinInvalidated") === "1" || undefined,
    keyGone: p.get("keyGone") === "1" || undefined,
    noHardware: oneOf(p, "pin", PIN_OPTIONS) === "noHardware" || undefined,
    pinUnknownReads: p.has("pinUnknown") ? Math.max(0, Math.min(20, Math.trunc(Number(p.get("pinUnknown"))) || 0)) : undefined,
    promptMs: promptMs !== undefined && Number.isFinite(promptMs) && promptMs >= 0 ? promptMs : undefined,
  };
  return {
    scenario,
    theme,
    network,
    failures,
    holds,
    language,
    savedLanguage,
    updates,
    updateServes,
    updateCandidate,
    updateTrack,
    updatePhase,
    updateFault,
    delayMs: Number.isFinite(delay) && delay > 0 ? delay : undefined,
    openRefused,
    notPrivate,
    captureUnavailable,
    pinUnsupported: oneOf(p, "pin", PIN_OPTIONS) === "unsupported" || undefined,
    backupPending: oneOf(p, "backup", ["pending"] as const) === "pending" || undefined,
    storageInUse,
    openRestore,
    openRetry,
    addressSendsOff,
    upgradeNotice,
    restoreAvailable: available === undefined ? undefined : available === "yes",
    restored,
    mainnetLook,
    wcConfigured: wcCfg === undefined ? undefined : wcCfg === "yes",
    wcPersistenceBlocked: wcBlocked === undefined ? undefined : wcBlocked === "yes",
    wcVerify,
    trezorPin,
    trezorPassphrase,
    phone,
    coinjoin: oneOf(p, "coinjoin", ["on", "off"] as const),
    spendUnconfirmedOff: p.get("spendUnconfirmed") === "off" || undefined,
    unit: oneOf(p, "unit", ["milliDash", "microDash", "duffs"] as const),
    servicesUnasked,
    giftCards: p.get("giftCards") === "on" || undefined,
    offline: p.get("offline") === "1" || undefined,
    paymentSync: oneOf(p, "paymentSync", ["ready", "starting", "checking", "stopped", "rescanning", "rescanInterrupted", "rescanFirst", "onHold", "unread"] as const),
    replacedVault: p.has("replacedVault") ? Math.max(0, Math.min(9, Math.trunc(Number(p.get("replacedVault"))) || 0)) || undefined : undefined,
  };

}
