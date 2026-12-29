// Settings ▸ About ▸ Report a problem: the diagnostics a support request starts with. Only facts
// about the app and the network are listed (versions, platform, language, network, sync), never
// anything of a wallet: no addresses, transaction ids, names, usernames, keys, phrases or balances,
// and no paths (a data directory names the user). A computer keeps log files (dw-app `logfile.rs`):
// the report says where they are and never quotes them. A phone's log goes with the report as one
// file (dw-app `logfile::report`); what may be written there, `log_line.rs` says.
//
// Every value still passes `redact` before it is shown or shared, so text a field may carry from
// elsewhere (a peer's user agent, an engine message) cannot leak one of those either.

import type { SyncStatus } from "../api/generated/types";

export interface SupportFacts {
  kind: "issue" | "feature";
  appVersion: string;
  engineVersion: string;
  network: string;
  os: string;
  mobile: boolean;
  /** The app's log goes with the report. */
  logAttached: boolean;
  layout: "compact" | "regular";
  language: string;
  userAgent: string | null;
  sync: Pick<SyncStatus, "running" | "checking" | "activePhase" | "tipHeight" | "connectedPeers" | "caughtUp" | "secondsSinceProgress" | "phases" | "scan"> | null;
}

const REDACTED = "[redacted]";

/** What `redact` takes out, in order: the longer patterns first so a part of one is not left. */
const PATTERNS: RegExp[] = [
  // Extended keys (xpub, tprv, …) and WIF private keys.
  /\b[xtyzuv](?:pub|prv)[1-9A-HJ-NP-Za-km-z]{50,}\b/g,
  /\b[5KLc9][1-9A-HJ-NP-Za-km-z]{50,51}\b/g,
  // Hex of 32 characters and more: txids, hashes, keys, identity ids in hex.
  /\b[0-9a-fA-F]{32,}\b/g,
  // Bech32(m) Dash addresses (Platform, Shielded) and any long bech32 string.
  /\b(?:t?dash|[a-z]{1,10})1[02-9ac-hj-np-z]{20,}\b/gi,
  // Base58 of address length and longer: Core addresses, identity ids, keys.
  /\b[1-9A-HJ-NP-Za-km-z]{25,}\b/g,
  // Links that may carry an address or an amount.
  /\b(?:dash|pay|dashpay|https?):[^\s]*/gi,
  // E-mail addresses and DashPay usernames.
  /[\w.+-]+@[\w-]+(?:\.[\w-]+)+/g,
  /(?<![\w.])@[\w.-]{3,}/g,
  // IPv4 and IPv6 addresses (a peer, a proxy).
  /\b(?:\d{1,3}\.){3}\d{1,3}(?::\d+)?\b/g,
  /\b(?:[0-9a-fA-F]{1,4}:){2,7}[0-9a-fA-F]{1,4}\b/g,
  // Paths: home directories name the user.
  /(?:~|\/(?:home|Users|var|data|storage|private))\/[^\s"']*/g,
  /\b[A-Za-z]:\\[^\s"']*/g,
  // Amounts with a unit.
  /\b\d[\d,.]*\s*(?:DASH|mDASH|µDASH|uDASH|duffs|tDASH)\b/gi,
];

/** `text` with every address, transaction id, key, link, username, e-mail, IP address, path and
 * amount replaced by `[redacted]`. */
export function redact(text: string): string {
  return PATTERNS.reduce((out, p) => out.replace(p, REDACTED), text);
}

/** `height` without its last four digits: a scan can start at the height a contact request names. */
const roughly = (height: number) => `${Math.floor(height / 10_000) || ""}…`;

function syncLine(sync: NonNullable<SupportFacts["sync"]>): string {
  const phase = sync.phases.find((p) => p.phase === sync.activePhase);
  const progress = phase && phase.targetHeight ? ` ${Math.floor(((phase.currentHeight ?? 0) / phase.targetHeight) * 100)}%` : "";
  const state = sync.caughtUp ? "caught up" : sync.running ? `syncing (${sync.activePhase ?? "starting"}${progress})` : sync.checking ? "checking stored data" : "stopped";
  const stalled = sync.secondsSinceProgress !== null && sync.secondsSinceProgress > 60 ? `, no progress for ${sync.secondsSinceProgress} s` : "";
  const scan = sync.scan ? `, scan ${roughly(sync.scan.fromHeight)} to ${roughly(sync.scan.height)} for ${sync.scan.runningSecs} s, ${sync.scan.blocksRead} blocks read` : "";
  return `${state}${scan}, ${sync.connectedPeers} peers, tip ${sync.tipHeight ?? "unknown"}${stalled}`;
}

/** The report, in English (it is read by the people who answer it), every line redacted. */
export function supportReport(f: SupportFacts): string {
  const lines = [
    `Type: ${f.kind === "issue" ? "Problem" : "Feature request"}`,
    `App: DashPay ${f.appVersion}`,
    `Engine: ${f.engineVersion}`,
    `Network: ${f.network}`,
    `Platform: ${f.os}${f.mobile ? " (phone or tablet)" : ""}, ${f.layout} layout`,
    `Language: ${f.language}`,
    `Node user agent: ${f.userAgent ?? "unavailable"}`,
    `Sync: ${f.sync ? syncLine(f.sync) : "unavailable"}`,
    f.mobile ? `Logs: ${f.logAttached ? "" : "not "}attached.` : "Logs: app.log in the logs folder (Settings ▸ About ▸ Open logs folder).",
  ];
  return lines.map(redact).join("\n");
}
