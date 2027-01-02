// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
// The fixture's Tools (U-05): node facts and warnings, a console over a subset of dw-console's
// commands, peers, Repair (rescan, reset, birth height, drop unconfirmed, stuck funding), the
// address book, message signing, PSBTs, coin locks, and files from the OS dialog (dw-app's
// `api/files.rs`, D20). The texts and codes are the engine's (dw-console, dw-message, dw-app).

import type { AddressBookEntry, ConsoleCommand, FilePurpose, GrantPurposeSpec, NodeSummary, NodeWarning, OpenedFile, OutPoint, PeerSummary, PsbtAnalysis, PsbtCode, PsbtOutput, RescanStatus, WalletHistoryGap, StuckShieldFunding, SyncWait, Utxo, VerifyMessageResult } from "../api/generated/types";
import type { AppError, AppEvent } from "../api/generated/commands";
import type { Ctx, Handlers } from "./handlers";
import type { FixtureGrant, FixtureWallet, World } from "./scenarios";
import { coinJoinAccount, DRAIN_STEP, mixerBusy, selfSpendFee } from "./coinjoin";
import { classifyAddress, owns, paymentTerms, refused, refuseRescan, rescanHeld } from "./send";
import { FUND_STEP } from "./pending";
import { SHIELD_STEP } from "./shielded";
import { FIXTURE_DATA_DIR } from "./settings";
import { FIXTURE_NOW, makeIds, prng, secs, TIP } from "./wallet";

/** What Repair spends of the main balance: one coin of the lock, its largest, pays the fee (`repair.rs`). */
const lockCoin = (w: FixtureWallet) => w.coins.filter((u) => u.spendable && !u.coinjoinDenominated && u.coinjoinRounds === null).sort((a, b) => b.amount - a.amount).slice(0, 1);

/** What the OS dialogs answer, and what was saved. */
export interface FilesWorld {
  /** The file the next open dialog picks; `null`: the user cancels. */
  open: OpenedFile | null;
  /** The folder a save dialog picks (the suggested name is kept); `null`: the user cancels. */
  saveDir: string | null;
  /** The next dialog fails to open (`app.file_dialog`), once. */
  dialogFails?: boolean;
  /** Every dialog shown, in order. */
  dialogs: { purpose: FilePurpose; save: boolean; suggestedName: string | null }[];
  /** Every file written, in order (data base64). */
  saved: { purpose: FilePurpose; path: string; data: string }[];
  /** Paths the user chose in an OS open dialog (`choose_file_path` with `!save`), matching dw-app's `ChosenFiles`. */
  chosen: { path: string; purpose: FilePurpose }[];
  /** Backup paths listed by `automatic_backups` or written by `backup_wallet`. */
  listedBackups: string[];
}

/** A PSBT the fixture knows, by its base64. Outputs' `isMine` is the signer's view. */
export interface FixturePsbt {
  outputs: PsbtOutput[];
  /** `null`: an input lacks its previous transaction. */
  fee: number | null;
  inputs: number;
  signedInputs: number;
  /** The wallet holding the inputs' keys; `null`: none of the fixture's. */
  signer: string | null;
  /** Names the unsigned transaction: copies sharing it (signed, or with other PSBT fields) are one
   * payment and analyze to one `unsignedTxid` (U-05 D40). */
  tx: string;
  /** Signing and sending it are refused with this code, for one of its coins. */
  refused?: Extract<PsbtCode, `psbt.coin_${string}`>;
}

export interface ToolsWorld {
  files: FilesWorld;
  warnings: NodeWarning[];
  peers: PeerSummary[];
  /** The running rescan; `null`: none. */
  rescan: RescanStatus | null;
  /** How many blocks each `rescan_progress` poll moves the rescan on. */
  rescanStep: number;
  /** How often `reset_chain_data` ran. */
  resets: number;
  /** A phone's sync waits for Wi-Fi: the number of its last change, and how it waits. */
  wait?: SyncWait;
  /** What `history_gap` answers; a reset clears it. */
  historyGap: WalletHistoryGap | null;
  /** A signed mixing round still holds its inputs: `reset_chain_data` is refused. */
  inputsHeld: boolean;
  addressBook: Record<string, AddressBookEntry[]>;
  messages: Record<string, string>;
  psbts: Record<string, FixturePsbt>;
  /** Every PSBT broadcast, in order. */
  broadcasts: string[];
}

const B64 = (latin1: string) => btoa(latin1);
const PAYEE = "yPsbtPayee1111111111111111111111Ab";
const STARTED_SECS = secs(FIXTURE_NOW) - 3 * 3600;

/** The PSBTs a test can paste or load: one the main wallet can sign, one it cannot, and a fully
 * signed one. Binary (`psbt\xff…`) once decoded, so a file holds the same bytes. */
export const FIXTURE_PSBT = {
  unsigned: B64("psbt\xffunsigned"),
  foreign: B64("psbt\xffforeign"),
  complete: B64("psbt\xffcomplete"),
};

function newPeers(): PeerSummary[] {
  const rand = prng(0x9ee5);
  return Array.from({ length: 8 }, (_, i) => ({
    address: `203.0.113.${10 + i}:19999`,
    userAgent: "/Dash Core:23.1.2/",
    protocolVersion: 70237,
    bestHeight: TIP,
    pingMs: 20 + Math.floor(rand() * 180),
    connectedSince: STARTED_SECS + i * 600,
    inbound: false,
    bytesSent: 40_000 + Math.floor(rand() * 4_000_000),
    bytesReceived: 900_000 + Math.floor(rand() * 90_000_000),
  }));
}

/** The address book: two sending entries, and the wallet's labelled coins' addresses as its
 * receiving entries (the Payroll coin's address is labelled Payroll). */
function newAddressBook(main: FixtureWallet): AddressBookEntry[] {
  const { address } = makeIds(prng(0xb00c));
  const receiving = [...new Map(main.coins.filter((u) => u.label).map((u) => [u.address, u.label!])).entries()];
  return [
    { address: address(), label: "Alice", purpose: "send", createdAt: STARTED_SECS },
    { address: address(), label: "Bob's shop", purpose: "send", createdAt: STARTED_SECS },
    ...receiving.map(([a, label]): AddressBookEntry => ({ address: a, label, purpose: "receive", createdAt: null })),
  ];
}

export function newToolsWorld(main: FixtureWallet): ToolsWorld {
  const walletId = main.summary.walletId;
  const change = main.coins[0]?.address ?? PAYEE;
  return {
    files: { open: null, saveDir: "/home/user/Documents", dialogs: [], saved: [], chosen: [], listedBackups: [] },
    warnings: [],
    peers: newPeers(),
    rescan: null,
    rescanStep: 10_000,
    resets: 0,
    historyGap: null,
    inputsHeld: false,
    addressBook: { [walletId]: newAddressBook(main) },
    messages: {},
    psbts: {
      [FIXTURE_PSBT.unsigned]: {
        outputs: [
          { address: PAYEE, amount: 150_000_000, isMine: false },
          { address: change, amount: 49_999_774, isMine: true },
        ],
        fee: 226,
        inputs: 2,
        signedInputs: 0,
        signer: walletId,
        tx: "unsigned",
      },
      [FIXTURE_PSBT.foreign]: {
        outputs: [{ address: PAYEE, amount: 25_000_000, isMine: false }],
        fee: 1_000,
        inputs: 1,
        signedInputs: 0,
        signer: null,
        tx: "foreign",
      },
      [FIXTURE_PSBT.complete]: {
        outputs: [{ address: PAYEE, amount: 10_000_000, isMine: false }],
        fee: 226,
        inputs: 1,
        signedInputs: 1,
        signer: walletId,
        tx: "complete",
      },
    },
    broadcasts: [],
  };
}

export interface ToolsDeps {
  wallet(w: World, walletId: string): FixtureWallet;
  /** An unused grant of the wallet, of one of `kinds`, that a key can use; or `null`. */
  grant(w: World, grantId: string, walletId: string, kinds: GrantPurposeSpec["kind"][]): FixtureGrant | null;
  /** Redeems (or revokes) a grant. */
  useGrant(w: World, grantId: string): void;
}

const fail = (code: AppError["code"], message: string, data: AppError["data"] = null): AppError => ({ code, message, data });
const rpc = (rpcCode: number, rpcMessage: string) => fail("console.rpc_error", rpcMessage, { kind: "rpc", rpcCode, rpcMessage });

const savePath = (files: FilesWorld, name: string | null) => (files.saveDir === null ? null : `${files.saveDir}/${name || "Untitled"}`);

const TIP_HASH = "00000ab1c3".padEnd(64, "7");

function nodeInfo(world: World): NodeSummary {
  const { sync, launch } = world;
  return {
    // Settings ▸ About and General show these two (U-04).
    userAgent: `/dashpay-desktop:${launch.appVersion}/`,
    dataDir: FIXTURE_DATA_DIR,
    startupTime: STARTED_SECS,
    network: launch.network,
    connectionsIn: 0,
    connectionsOut: sync.running ? world.tools.peers.length : 0,
    localAddresses: [],
    tipHeight: sync.tipHeight,
    tipTime: sync.tipTime,
    tipHash: sync.tipHeight === null ? null : TIP_HASH,
    bestChainlock: sync.chainlockHeight === null ? null : { height: sync.chainlockHeight, blockHash: TIP_HASH, blockTime: sync.tipTime },
    masternodes: { total: 3_241, enabled: 3_187 },
    evonodes: { total: 182, enabled: 179 },
    // SPV keeps no mempool (QT-143: shown as "—").
    mempoolTxCount: null,
    mempoolUsageBytes: null,
  };
}

// ---------------------------------------------------------------- console

/** dash-qt's history filter (dw-console `SENSITIVE`). */
const SENSITIVE = [
  "importprivkey",
  "importmulti",
  "sethdseed",
  "signmessagewithprivkey",
  "signrawtransactionwithkey",
  "upgradetohd",
  "walletpassphrase",
  "walletpassphrasechange",
  "encryptwallet",
];

const command = (name: string, category: string, available: boolean, usage = ""): ConsoleCommand => ({
  name,
  category,
  sensitive: SENSITIVE.includes(name),
  available,
  usage,
});

/** A subset of dw-console's `COMMANDS`, with its categories and usage lines, sorted by name. */
export const CONSOLE_COMMANDS: ConsoleCommand[] = [
  command("dumpwallet", "Wallet", false),
  command("getbalance", "Wallet", true, "getbalance"),
  command("getbestblockhash", "Blockchain", false),
  command("getblock", "Blockchain", false),
  command("getblockcount", "Blockchain", true, "getblockcount"),
  command("getconnectioncount", "Network", true, "getconnectioncount"),
  command("getnetworkinfo", "Network", true, "getnetworkinfo"),
  command("help", "Control", true, 'help ( "command" )'),
  command("listwallets", "Wallet", true, "listwallets"),
  command("signmessage", "Wallet", true, 'signmessage "address" "message"'),
  command("stop", "Control", false),
  command("uptime", "Control", true, "uptime"),
  command("validateaddress", "Util", true, 'validateaddress "address"'),
  command("verifymessage", "Util", true, 'verifymessage "address" "signature" "message"'),
];

/** dw-console's `help-console` text. */
const HELP_CONSOLE =
  "\nThis console accepts RPC commands using the standard syntax.\n   example:    getblockhash 0\n\nThis console can also accept RPC commands using the parenthesized syntax.\n   example:    getblockhash(0)\n\nCommands may be nested when specified with the parenthesized syntax.\n   example:    getblock(getblockhash(0) 1)\n\nA space or a comma can be used to delimit arguments for either syntax.\n   example:    getblockhash 0\n               getblockhash,0\n\nNamed results can be queried with a non-quoted key string in brackets using the parenthesized syntax.\n   example:    getblock(getblockhash(0) 1)[tx]\n\nResults without keys can be queried with an integer in brackets using the parenthesized syntax.\n   example:    getblock(getblockhash(0),1)[tx][0]\n\n";

/** The line's method and arguments: the standard syntax, or one flat parenthesized call. Nested
 * calls and `[key]` indexing are dw-console's and not modelled. */
function parseLine(line: string): [string, string[]] {
  const t = line.trim();
  const call = /^([A-Za-z_-]+)\s*\((.*)\)$/.exec(t);
  const [head, rest] = call ? [call[1], call[2]] : [t.split(/[\s,]/, 1)[0], t.slice(t.split(/[\s,]/, 1)[0].length)];
  if ((rest.match(/"/g)?.length ?? 0) % 2 || /[()]/.test(rest)) throw fail("console.parse_error", "Parse error: unbalanced ' or \"");
  const args = [...rest.matchAll(/"([^"]*)"|([^\s,]+)/g)].map((m) => m[1] ?? m[2]);
  return [head, args];
}

/** dw-console `redact`: a sensitive command's arguments become `(…)`. */
export function redact(line: string): string {
  const [method] = parseLine(line);
  return SENSITIVE.includes(method.toLowerCase()) ? `${line.trim().slice(0, method.length)}(…)` : line;
}

const json = (value: unknown) => ({ text: JSON.stringify(value, null, 2), isJson: true });
const plain = (text: string | number) => ({ text: String(text), isJson: false });
const hash = (text: string) => [...text].reduce((h, c) => (Math.imul(h, 31) + c.charCodeAt(0)) >>> 0, 7);

/** A 65-byte compact signature, base64 as Core's: the same for an address and message every run. */
function signature(address: string, message: string): string {
  const rand = prng(hash(`${address}\n${message}`));
  return B64(String.fromCharCode(0x1f, ...Array.from({ length: 64 }, () => Math.floor(rand() * 256))));
}

function verify(world: World, address: string, sig: string, message: string): VerifyMessageResult {
  const kind = classifyAddress(world.launch.network.dirName, address);
  if (kind.kind !== "core") return { outcome: "invalidAddress", text: "Invalid address: check it and try again." };
  if (kind.scriptHash) return { outcome: "addressNoKey", text: "That address is a script, not a key: check it and try again." };
  if (!/^[A-Za-z0-9+/]{86,88}={0,2}$/.test(sig))
    return { outcome: "malformedSignature", text: "The signature could not be decoded. Please check the signature and try again." };
  if (sig !== signature(address, message)) return { outcome: "notSigned", text: "Message verification failed." };
  return { outcome: "verified", text: "Message verified." };
}

// ---------------------------------------------------------------- PSBT

function psbtOf(world: World, psbt: string): FixturePsbt {
  const p = world.tools.psbts[psbt];
  if (!p) throw fail("psbt.invalid", "PSBT decode failed");
  return p;
}

function analyze(world: World, deps: ToolsDeps, walletId: string | null, p: FixturePsbt, psbt: string): PsbtAnalysis {
  const watchOnly = walletId !== null && deps.wallet(world, walletId).summary.watchOnly;
  const device = watchOnly && walletId === p.signer && p.signedInputs === 0 && p.fee !== null;
  const outputs = p.outputs.map((o) => ({ ...o, isMine: o.isMine && walletId === p.signer }));
  const externalSent = outputs.filter((o) => !o.isMine).reduce((n, o) => n + o.amount, 0);
  return {
    outputs,
    fee: p.fee,
    total: p.fee === null ? null : externalSent + p.fee,
    unsignedInputs: p.inputs - p.signedInputs,
    status: p.fee === null ? "missingInputInfo" : p.signedInputs === p.inputs ? "complete" : "needsSignatures",
    signability: walletId === null ? "noWallet" : device ? "trezor" : watchOnly ? "watchOnly" : walletId === p.signer ? "canSign" : "noMatchingKeys",
    externalSent: p.fee === null ? null : externalSent,
    finalizedTxid: p.inputs === p.signedInputs ? txidOf(psbt) : null,
    unsignedTxid: txidOf(`unsigned:${p.tx}`),
  };
}

/** A fixture txid for a PSBT: the same one for its bytes every run. */
const txidOf = (psbt: string) => makeIds(prng(hash(psbt))).hex(64);

// ---------------------------------------------------------------- handlers

function syncChanged({ world, emit }: Ctx) {
  const event: AppEvent = { kind: "sync", network: world.launch.network.dirName, status: world.sync };
  emit(event);
}

function startRescan(world: World, fromHeight: number) {
  world.tools.rescan = { fromHeight, currentHeight: fromHeight, targetHeight: world.sync.tipHeight ?? TIP, startedAt: secs(FIXTURE_NOW), upgradeWallets: [] };
}

const book = (world: World, walletId: string) => (world.tools.addressBook[walletId] ??= []);

export function toolsHandlers(deps: ToolsDeps): Handlers {
  const { wallet, grant, useGrant } = deps;

  /** dw-console's executor for the fixture's commands. */
  function execute(world: World, walletId: string | null, line: string, grantId: string | null) {
    if (line.trim() === "help-console") return plain(HELP_CONSOLE);
    const [method, args] = parseLine(line);
    const spec = CONSOLE_COMMANDS.find((c) => c.name === method);
    if (!spec?.available) throw fail("console.not_available", `Method not available: ${method}`);
    const arity = (min: number, max: number) => {
      if (args.length < min || args.length > max) throw rpc(-1, spec.usage);
    };
    const own = () => {
      if (walletId === null) throw fail("console.wallet_required", "no wallet selected");
      return wallet(world, walletId);
    };
    switch (method) {
      case "help": {
        arity(0, 1);
        if (args[0]) return plain(CONSOLE_COMMANDS.find((c) => c.name === args[0] && c.available)?.usage || `help: unknown command: ${args[0]}`);
        const categories = [...new Set(CONSOLE_COMMANDS.filter((c) => c.available).map((c) => c.category))].sort();
        return plain(
          categories
            .map((cat) => `== ${cat} ==\n${CONSOLE_COMMANDS.filter((c) => c.available && c.category === cat).map((c) => c.usage).join("\n")}`)
            .join("\n\n"),
        );
      }
      case "getblockcount":
        arity(0, 0);
        if (world.sync.tipHeight === null) throw rpc(-1, "Block height is not known yet");
        return plain(world.sync.tipHeight);
      case "getconnectioncount":
        arity(0, 0);
        return plain(world.sync.connectedPeers);
      case "uptime":
        arity(0, 0);
        return plain(secs(FIXTURE_NOW) - STARTED_SECS);
      case "getnetworkinfo": {
        arity(0, 0);
        const info = nodeInfo(world);
        return json({
          subversion: info.userAgent,
          networkactive: world.sync.running,
          connections: info.connectionsIn + info.connectionsOut,
          connections_in: info.connectionsIn,
          connections_out: info.connectionsOut,
          localaddresses: [],
        });
      }
      case "listwallets":
        arity(0, 0);
        return json(world.wallets.map((w) => w.summary.name));
      case "getbalance":
        arity(0, 4);
        return plain(((own().summary.balances?.confirmed ?? 0) / 1e8).toFixed(8));
      case "validateaddress": {
        arity(1, 1);
        const kind = classifyAddress(world.launch.network.dirName, args[0]);
        return json(kind.kind === "core" ? { isvalid: true, address: args[0], isscript: kind.scriptHash } : { isvalid: false });
      }
      case "verifymessage": {
        arity(3, 3);
        const r = verify(world, args[0], args[1], args[2]);
        if (r.outcome === "invalidAddress") throw rpc(-5, "Invalid address");
        if (r.outcome === "addressNoKey") throw rpc(-3, "Address does not refer to key");
        if (r.outcome === "malformedSignature") throw rpc(-5, "Malformed base64 encoding");
        return plain(String(r.outcome === "verified"));
      }
      case "signmessage": {
        arity(2, 2);
        const w = own();
        // The grant answers the request this line made once without one.
        if (grantId === null) throw fail("console.authorization_required", "authorization required", { kind: "authorize", purpose: { kind: "signMessage" }, walletId });
        if (!grant(world, grantId, w.summary.walletId, ["signMessage"])) throw fail("vault.grant_invalid", "grant invalid");
        useGrant(world, grantId);
        return plain(signMessage(world, w, args[0], args[1]));
      }
    }
    throw fail("console.not_available", `Method not available: ${method}`);
  }

  function signMessage(world: World, w: FixtureWallet, address: string, message: string): string {
    const kind = classifyAddress(world.launch.network.dirName, address);
    if (kind.kind !== "core") throw fail("invalid_address", "invalid address");
    if (kind.scriptHash) throw fail("address_no_key", "a P2SH address has no key");
    if (!owns(w, address)) throw fail("address_not_mine", "address not mine");
    return signature(address, message);
  }

  function signPayment(world: World, walletId: string, psbt: string, grantId: string, device: boolean) {
    const payment = psbtOf(world, psbt);
    const analysis = analyze(world, deps, walletId, payment, psbt);
    const auth = grant(world, grantId, walletId, ["payment"]);
    if (!auth || auth.pays !== paymentTerms(world, walletId, { kind: "psbt", psbt })) throw fail("send.grant_invalid", "grant invalid");
    refuseRescan(world);
    rescanHeld(world);
    if (world.send.catchingUp) throw fail("rescan_in_progress", "a rescan is in progress");
    useGrant(world, grantId);
    if (payment.refused) throw fail(payment.refused, "a coin of it is not free");
    if (device && analysis.signability !== "trezor") throw fail("hardware", "wrong account", { kind: "hardware", reason: "mismatch" });
    if (!device && (analysis.signability === "watchOnly" || analysis.signability === "trezor")) throw fail("psbt.watch_only", "the wallet holds no private keys");
    if (analysis.total === null) throw fail("psbt.fee_unknown", "fee unknown");
    const cap = auth.grant.purpose.kind === "payment" ? auth.grant.purpose.maxDuffs : 0;
    if (analysis.total > cap) throw fail("psbt.grant_exceeded", "grant exceeded", { kind: "spendCap", maxDuffs: cap, outflow: analysis.total });
    if ((!device && analysis.signability !== "canSign") || payment.signedInputs === payment.inputs) return psbt;
    const signed = B64(atob(psbt) + "/signed");
    world.tools.psbts[signed] = { ...payment, signedInputs: payment.inputs };
    return signed;
  }

  /** The connection still charges, as the fixture's phone is asked about it only then. */
  function setWait(ctx: Parameters<typeof syncChanged>[0], waits: boolean): number {
    const { tools } = ctx.world;
    const number = (tools.wait?.number ?? 0) + 1;
    tools.wait = { number, waits, paused: false, waitsLater: false };
    ctx.world.sync = { ...ctx.world.sync, running: !waits, connectedPeers: waits ? 0 : tools.peers.length };
    syncChanged(ctx);
    ctx.emit({ kind: "spvStateChanged", network: ctx.world.launch.network.dirName, running: !waits });
    ctx.emitShell?.({ kind: "syncWait" });
    return number;
  }

  return {
    // Information
    node_info: (_, { world }) => nodeInfo(world),
    warnings: (_, { world }) => world.tools.warnings,

    // Console
    console_commands: () => CONSOLE_COMMANDS,
    console_redact: ({ line }) => redact(line),
    console_execute: ({ walletId, line, grantId }, { world }) => ({ ...execute(world, walletId, line, grantId), filtered: redact(line) }),

    // Peers
    peers: (_, { world }) => (world.sync.running ? world.tools.peers : []),
    rotate_peers: (_, { world }) => {
      if (!world.sync.running || world.tools.peers.length === 0) throw fail("no_peers", "no peers");
      world.tools.peers = world.tools.peers.map((p, i) => ({ ...p, address: `198.51.100.${20 + i}:19999`, connectedSince: secs(FIXTURE_NOW), bytesSent: 0, bytesReceived: 0 }));
      return null;
    },

    // Repair (E0-04.P2b)
    spv_running: (_, { world }) => world.sync.running,
    stop_spv: (_, ctx) => {
      ctx.world.sync = { ...ctx.world.sync, running: false, connectedPeers: 0 };
      ctx.world.tools.rescan = null;
      syncChanged(ctx);
      return null;
    },
    sync_wait: (_, { world }) => world.tools.wait ?? { number: 0, waits: false, paused: false, waitsLater: false },
    answer_wifi: ({ answer }, ctx) => setWait(ctx, answer === "wait"),
    wifi_import_ended: ({ answer, failed }, ctx) => {
      if (failed && ctx.world.tools.wait?.number === answer) setWait(ctx, false);
      return null;
    },
    start_spv: (_, ctx) => {
      // The phone's connection still charges: the wait goes on.
      if (ctx.world.tools.wait?.waits) return null;
      ctx.world.sync = { ...ctx.world.sync, running: true, connectedPeers: ctx.world.tools.peers.length };
      syncChanged(ctx);
      return null;
    },
    reset_chain_data: ({ answer }, ctx) => {
      const { world } = ctx;
      if (world.wallets.some((w) => mixerBusy(world, w.summary.walletId)))
        throw fail("app.network_busy", "mixing", { kind: "networkBusy", flows: [], stalled: false, mixing: true, broadcast: false, draining: false });
      if (world.tools.inputsHeld) throw fail("coinjoin.inputs_held", "a signed mixing round still holds its inputs");
      world.tools.resets += 1;
      world.tools.historyGap = null;
      if (world.sync.stuck) {
        world.sync = { ...world.sync, stuck: false, secondsSinceProgress: 0 };
        syncChanged(ctx);
      }
      if (answer) setWait(ctx, answer === "wait");
      return null;
    },
    history_gap: (_, { world }) => world.tools.historyGap,
    rescan: ({ from, answer }, ctx) => {
      const { world } = ctx;
      if (!world.sync.running) throw fail("spv_not_running", "SPV is not running");
      if (world.tools.rescan) throw fail("rescan_in_progress", "a rescan is running");
      const tip = world.sync.tipHeight ?? TIP;
      const height = from.kind === "genesis" ? 0 : from.kind === "height" ? from.height : Math.min(...world.wallets.map((w) => w.summary.birthHeight ?? 0));
      if (height > tip) throw fail("height_out_of_range", "height above the tip");
      startRescan(world, height);
      if (answer) setWait(ctx, answer === "wait");
      return null;
    },
    // Each poll moves the rescan on by `rescanStep`; it ends at the tip.
    rescan_progress: (_, { world }) => {
      const r = world.tools.rescan;
      if (!r) return null;
      const current = Math.min((r.currentHeight ?? r.fromHeight) + world.tools.rescanStep, r.targetHeight ?? TIP);
      world.tools.rescan = current >= (r.targetHeight ?? TIP) ? null : { ...r, currentHeight: current };
      return r;
    },
    cancel_rescan: (_, { world }) => {
      const running = world.tools.rescan !== null;
      world.tools.rescan = null;
      return running;
    },
    set_birth_height: ({ walletId, height, answer }, ctx) => {
      const { world } = ctx;
      const w = wallet(world, walletId);
      if (height > (world.sync.tipHeight ?? TIP)) throw fail("height_out_of_range", "height above the tip");
      const lower = height < (w.summary.birthHeight ?? Infinity);
      w.summary = { ...w.summary, birthHeight: height };
      // IOS-113: a lower height schedules a rescan from it.
      if (lower && world.sync.running && !world.tools.rescan) startRescan(world, height);
      if (answer) setWait(ctx, answer === "wait");
      return null;
    },
    // Counts the unconfirmed coins that are not InstantSend-locked; they stay listed (not modelled).
    drop_unconfirmed: ({ walletId }, { world }) => {
      if (world.send.recordUnreadable.length) throw refused("recordUnreadable", world.wallets[0].summary.walletId);
      if (world.send.catchingUp) throw fail("rescan_in_progress", "a rescan is in progress");
      const ws = walletId === null ? world.wallets : [wallet(world, walletId)];
      const dropped = ws.flatMap((w) => w.coins).filter((u) => u.confirmations === 0 && !u.instantLocked).length;
      if (dropped && world.sync.running && !world.tools.rescan) startRescan(world, Math.min(...ws.map((w) => w.summary.birthHeight ?? 0)));
      return dropped;
    },
    // A move into Shielded left possibly sent (`drainUnknown: "stuck"`, fixture/coinjoin.ts): Repair
    // sends its CoinJoin coins back. A shield (`shieldUnknown`, fixture/shielded.ts): every spendable
    // coin of the main balance. A network without Shielded has none. An "Add from Dash wallet"
    // (`fundUnknown`, fixture/pending.ts) is priced as a shield is.
    stuck_shield_fundings: ({ walletId }, { world }): StuckShieldFunding[] => {
      const w = wallet(world, walletId);
      const priced = (step: string, mixed: boolean, coins: Utxo[], state: StuckShieldFunding["state"] = "maybeSent"): StuckShieldFunding => ({
        step,
        state,
        repair: { mixed, inputs: coins.length, totalDuffs: coins.reduce((n, u) => n + u.amount, 0), feeDuffs: selfSpendFee(coins.length) },
        blocked: null,
      });
      return [
        ...(world.coinjoin.drainUnknown === "stuck" ? [priced(DRAIN_STEP, true, coinJoinAccount(w))] : []),
        ...(world.pending.shielded?.shieldUnknown === true ? [priced(SHIELD_STEP, false, lockCoin(w))] : []),
        ...(world.pending.shielded?.shieldUnknown === "blocked"
          ? [{ step: SHIELD_STEP, state: "maybeSent" as const, repair: null, blocked: { reason: "noKnownLock" as const, retryLater: false } }]
          : []),
        ...(world.pending.shielded?.shieldWillBeSent === "step" ? [priced(SHIELD_STEP, false, lockCoin(w), "willBeSent")] : []),
        ...(world.pending.shielded?.shieldWillBeSent === "drainStep" ? [priced(DRAIN_STEP, true, coinJoinAccount(w), "willBeSent")] : []),
        ...(world.pending.platform?.fundUnknown === true ? [priced(FUND_STEP, false, lockCoin(w))] : []),
        // The wallet recorded its payment, which is in no block: only a stop is offered, then its coins are checked.
        ...(world.pending.platform?.fundUnknown === "recorded" ? [{ step: FUND_STEP, state: "maybeSent" as const, repair: null, blocked: { reason: "ownLockUnconfirmed" as const, retryLater: true } }] : []),
        ...(world.pending.platform?.fundUnknown === "stopped" ? [{ step: FUND_STEP, state: "maybeSent" as const, repair: null, blocked: { reason: "coinsChecked" as const, retryLater: true } }] : []),
        ...(world.pending.platform?.fundUnknown === "uncounted" ? [{ step: FUND_STEP, state: "maybeSent" as const, repair: null, blocked: { reason: "coinsUncounted" as const, retryLater: true } }] : []),
        ...(world.pending.platform?.fundUnknown === "abandonable" ? [{ step: FUND_STEP, state: "maybeSent" as const, repair: null, blocked: { reason: "spendAbandonable" as const, retryLater: true } }] : []),
      ];
    },
    resolve_stuck_funding: ({ walletId, step, grant: grantId }, { world }) => {
      wallet(world, walletId);
      if (step === FUND_STEP && world.pending.platform?.fundUnknown === "recorded") {
        world.pending.platform.fundUnknown = "stopped";
        throw fail("stuck_funding", "asset lock was abandoned", { kind: "stuckFunding", refusal: { kind: "lockAbandoned", txid: txidOf(step) }, retryLater: true });
      }
      // A top-up's step (DP1-10 D16) leaves the stuck list; a registration's row stops waiting.
      const topUp = world.dashpay.credits?.stuck.find((x) => x.step === step);
      const draft = /^registration\/(.+)\/funding$/.exec(step)?.[1];
      const r = world.dashpay.registrations.find((x) => x.draft === draft);
      // A move into Shielded's (fixture/shielded.ts): its CoinJoin coins go back, its fee within the grant.
      const drain = step === DRAIN_STEP && world.coinjoin.drainUnknown === "stuck";
      const drainWillBeSent = step === DRAIN_STEP && world.pending.shielded?.shieldWillBeSent === "drainStep";
      const plain = step === SHIELD_STEP && world.pending.shielded?.shieldUnknown === true;
      const plainWillBeSent = step === SHIELD_STEP && world.pending.shielded?.shieldWillBeSent === "step";
      const fund = step === FUND_STEP && world.pending.platform?.fundUnknown === true;
      const shield = drain || drainWillBeSent || plain || plainWillBeSent || fund;
      if (!shield && !topUp && (!r || r.waiting !== "fundingUnknown")) throw fail("stuck_funding", "funding state is known", { kind: "stuckFunding", refusal: { kind: "notStuck", status: null }, retryLater: false });
      const g = grant(world, grantId, walletId, ["spend"]);
      if (!g) throw fail("vault.grant_invalid", "grant invalid");
      const w = wallet(world, walletId);
      const fee = selfSpendFee((drain || drainWillBeSent ? coinJoinAccount(w) : lockCoin(w)).length);
      if (shield && g.grant.purpose.kind === "spend" && g.grant.purpose.maxDuffs < fee) throw fail("send.grant_exceeded", "grant exceeded", { kind: "spendCap", maxDuffs: g.grant.purpose.maxDuffs, outflow: fee });
      useGrant(world, grantId);
      if (fund) world.pending.platform!.fundUnknown = undefined;
      else if (drain) world.coinjoin.drainUnknown = undefined;
      else if (plain) world.pending.shielded!.shieldUnknown = undefined;
      else if (drainWillBeSent || plainWillBeSent) world.pending.shielded!.shieldWillBeSent = undefined;
      else if (topUp) world.dashpay.credits!.stuck = world.dashpay.credits!.stuck.filter((x) => x !== topUp);
      else r!.waiting = null;
      return { txid: txidOf(step) };
    },

    // Address book (QT-095…098)
    address_book: ({ walletId, purpose }, { world }) => {
      wallet(world, walletId);
      return book(world, walletId).filter((e) => purpose === null || e.purpose === purpose);
    },
    save_address_book_entry: ({ walletId, address, label, purpose, replace }, { world }) => {
      const w = wallet(world, walletId);
      const entries = book(world, walletId);
      const known = entries.find((e) => e.address === address);
      if (replace) {
        if (!known) throw fail("labels.entry_not_found", "entry not found");
        const edited = { ...known, label };
        world.tools.addressBook[walletId] = entries.map((e) => (e === known ? edited : e));
        return edited;
      }
      if (classifyAddress(world.launch.network.dirName, address).kind !== "core") throw fail("labels.invalid_address", "invalid address");
      if (known) throw fail("labels.duplicate_address", "duplicate entry");
      if (purpose === "send" && owns(w, address)) throw fail("labels.own_address", "the address is one of the wallet's own");
      const entry: AddressBookEntry = { address, label, purpose, createdAt: secs(FIXTURE_NOW) };
      entries.push(entry);
      return entry;
    },
    delete_address_book_entry: ({ walletId, address }, { world }) => {
      wallet(world, walletId);
      const entries = book(world, walletId);
      const known = entries.find((e) => e.address === address);
      if (!known) throw fail("labels.entry_not_found", "entry not found");
      if (known.purpose === "receive") throw fail("labels.receive_entry_not_deletable", "receiving entries cannot be deleted");
      world.tools.addressBook[walletId] = entries.filter((e) => e !== known);
      return null;
    },

    // Sign/Verify (QT-099, QT-100)
    trezor_verify_address: ({ walletId, address }, { world }) => {
      const account = wallet(world, walletId);
      if (!account.summary.watchOnly || !owns(account, address)) throw fail("hardware", "wrong account", { kind: "hardware", reason: "mismatch" });
      return null;
    },
    trezor_message_supported: ({ message }) => /^[\x20-\x7e\n]{1,1024}$/.test(message),
    trezor_sign_message: ({ walletId, address, message, grantId }, { world }) => {
      const account = wallet(world, walletId);
      if (!account.summary.watchOnly) throw fail("hardware", "wrong account", { kind: "hardware", reason: "mismatch" });
      if (!grant(world, grantId, walletId, ["signMessage"])) throw fail("vault.grant_invalid", "grant invalid");
      useGrant(world, grantId);
      return signMessage(world, account, address, message);
    },
    sign_message: ({ walletId, address, message, grantId }, { world }) => {
      const w = wallet(world, walletId);
      if (!grant(world, grantId, walletId, ["signMessage"])) throw fail("vault.grant_invalid", "grant invalid");
      useGrant(world, grantId);
      return signMessage(world, w, address, message);
    },
    verify_message: ({ address, signature: sig, message }, { world }) => verify(world, address, sig, message),

    // PSBT (QT-076…079)
    analyze_psbt: ({ walletId, psbt }, { world }) => analyze(world, deps, walletId, psbtOf(world, psbt), psbt),
    // Signs every input the wallet holds the key of, under a `payment` grant covering the total.
    sign_psbt: ({ walletId, psbt, grantId }, { world }) => signPayment(world, walletId, psbt, grantId, false),
    trezor_sign_psbt: ({ walletId, psbt, grantId }, { world }) => signPayment(world, walletId, psbt, grantId, true),
    tx_message: ({ walletId, txid }, { world }) => world.tools.messages[`${walletId}:${txid}`] ?? null,
    broadcast_psbt: ({ psbt, draft }, { world }) => {
      const p = psbtOf(world, psbt);
      if (draft !== null && world.send.rescanHold) throw refused("rescanFirst");
      if (p.signedInputs < p.inputs) throw fail("psbt.not_complete", "inputs left unsigned");
      if (p.refused) throw fail(p.refused, "a coin of it is not free");
      if (!world.sync.running) throw fail("psbt.no_peers", "no peers");
      const txid = txidOf(psbt);
      if (draft !== null) {
        const d = world.send.drafts[draft];
        if (!d) throw fail("app.unknown_handle", "draft closed");
        if (d.walletId !== p.signer || d.payment?.tx !== p.tx) throw fail("send.cancelled", "different payment");
        const { recipients } = d.payment;
        delete d.payment;
        const entries = book(world, d.walletId);
        const w = wallet(world, d.walletId);
        for (const { address, label } of recipients) {
          const entry = entries.find((e) => e.address === address);
          if (!entry) entries.push({ address, label: label ?? "", purpose: owns(w, address) ? "receive" : "send", createdAt: secs(FIXTURE_NOW) });
          else if (!entry.label && label) entry.label = label;
        }
        const note = recipients.map((r) => r.message).filter(Boolean).join("\n");
        if (note) world.tools.messages[`${d.walletId}:${txid}`] = note;
      }
      world.tools.broadcasts.push(psbt);
      return txid;
    },

    // Coin Selection (QT-070): user locks; a locked coin cannot be spent until unlocked.
    lock_outpoints: ({ walletId, outpoints }, { world }) => {
      setLocks(wallet(world, walletId), outpoints, true);
      return null;
    },
    unlock_outpoints: ({ walletId, outpoints }, { world }) => {
      setLocks(wallet(world, walletId), outpoints, false);
      return null;
    },

    // Files from the OS dialogs (D2)
    open_file: ({ purpose }, { world }) => {
      const { files } = world.tools;
      files.dialogs.push({ purpose, save: false, suggestedName: null });
      return files.open;
    },
    save_file_as: ({ purpose, suggestedName, data }, { world }) => {
      const { files } = world.tools;
      files.dialogs.push({ purpose, save: true, suggestedName });
      const path = savePath(files, suggestedName);
      if (path !== null) files.saved.push({ purpose, path, data });
      return path;
    },
    choose_file_path: ({ purpose, save, suggestedName }, { world }) => {
      const { files } = world.tools;
      files.dialogs.push({ purpose, save, suggestedName });
      if (files.dialogFails) {
        files.dialogFails = false;
        throw fail("app.file_dialog", "fixture: the dialog failed");
      }
      if (save) return savePath(files, suggestedName);
      if (!files.open) return null;
      const chosen = /^(?:\/|[A-Za-z]:[\\/])/.test(files.open.name)
        ? files.open.name
        : `${files.saveDir ?? "/home/user"}/${files.open.name}`;
      if (purpose === "walletFile" || purpose === "walletBackup") {
        files.chosen = [...files.chosen.filter((c) => !(c.path === chosen && c.purpose === purpose)), { path: chosen, purpose }];
      }
      return chosen;
    },
    forget_picked_file: () => null,
  };
}

const sameOutpoint = (a: OutPoint, b: OutPoint) => a.txid === b.txid && a.vout === b.vout;

function setLocks(w: FixtureWallet, outpoints: OutPoint[], locked: boolean) {
  for (const u of w.coins)
    if (outpoints.some((o) => sameOutpoint(o, u.outpoint)) && !u.reserved)
      Object.assign(u, { userLocked: locked, lockedByHand: locked, spendable: !locked && u.confirmations > 0 });
}
