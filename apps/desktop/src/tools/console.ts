// Tools ▸ Console (QT-145): the Swift `ConsoleViewModel`, ported. dash-qt's local RPC console over
// dw-console's grammar on the engine; nothing reaches a shell (U-05 D5). The echo and the history
// hold only the redacted line (D6); a command that needs a grant asks for it and runs again (D7).
// The font size lasts the session (D8).

import { hasCode, type Backend } from "../api/backend";
import type { ConsoleCommand, WalletSummary } from "../api/generated/types";
import { walletDisplayName } from "../format/walletName";
import { t } from "../i18n";
import { failureText, Model } from "../onboarding/model";
import { nothingReviewed, type GrantModel } from "./grant";

export const HISTORY_LIMIT = 50;
export const FONT_SIZES = { min: 4, max: 40, default: 12 };

export const ConsoleText = {
  welcome: (mac: boolean) => {
    const [clear, bigger, smaller] = mac ? ["⌘L", "⌘+", "⌘-"] : ["Ctrl+L", "Ctrl++", "Ctrl+-"];
    return t("tools.console.welcome", { clear, bigger, smaller, help: "help", helpConsole: "help-console" });
  },
  get scamWarning() {
    return t("tools.console.scamWarning");
  },
  executingWith: (name: string) => t("tools.console.executingWith", { wallet: name }),
  get executingWithout() {
    return t("tools.console.executingWithout");
  },
  get invalidCommandLine() {
    return t("tools.console.invalidCommandLine");
  },
  get notAvailable() {
    return t("tools.console.notAvailable");
  },
  get walletRequired() {
    return t("tools.console.walletRequired", { path: "/wallet/<filename>" });
  },
  get authorizationCancelled() {
    return t("tools.console.authorizationCancelled");
  },
  get grantInvalid() {
    return t("tools.console.grantInvalid");
  },
};

export type EntryKind = "welcome" | "warning" | "command" | "reply" | "error" | "info";

export interface ConsoleEntry {
  id: number;
  kind: EntryKind;
  text: string;
  isJson: boolean;
}

/** A failed line as the console prints it: Core's "message (code N)" for RPC errors. */
export function consoleErrorText(e: unknown): string {
  if (hasCode(e, "console.rpc_error") && e.data?.kind === "rpc") return `${e.data.rpcMessage} (code ${e.data.rpcCode})`;
  if (hasCode(e, "console.parse_error")) return ConsoleText.invalidCommandLine;
  if (hasCode(e, "console.not_available")) return ConsoleText.notAvailable;
  if (hasCode(e, "console.wallet_required")) return ConsoleText.walletRequired;
  if (hasCode(e, "vault.grant_invalid")) return ConsoleText.grantInvalid;
  return failureText(e);
}

type Api = Pick<Backend, "consoleCommands" | "consoleRedact" | "consoleExecute">;

/** Ctrl+L's name in the welcome text. */
export const IS_MAC = typeof navigator !== "undefined" && /Mac/i.test(navigator.userAgent);

/** The commands dash-qt keeps out of its history, whose arguments are a passphrase or a key: every name in
 * dw-console's `SENSITIVE` (app/captureGuard.test.ts reads that list). By their shape, not spelled out:
 * the bundle check takes the fixture's own copy of the names for test data. */
const SENSITIVE_CALL = /(^|[^a-z])(import(privkey|multi)|sethdseed|sign[a-z]+with(priv)?key|upgradetohd|walletpassphrase(change)?|encryptwallet)[^a-z]/i;

/** Whether `line` has reached a sensitive command's arguments, nested calls too. */
export const holdsSecret = (line: string) => SENSITIVE_CALL.test(line);

export class ConsoleModel extends Model {
  entries: ConsoleEntry[] = [];
  /** Redacted lines, oldest first (memory only, as dash-qt). */
  history: string[] = [];
  commands: ConsoleCommand[] = [];
  wallets: WalletSummary[] = [];
  /** `null`: run without any wallet. */
  walletId: string | null = null;
  fontSize = FONT_SIZES.default;
  /** A line that did not parse (dash-qt's error box); the line stays in the field. */
  error: string | null = null;
  running = false;
  #nextId = 0;
  #cursor: number | null = null;

  constructor(
    private readonly api: Api,
    readonly grants: GrantModel,
    private readonly mac = false,
  ) {
    super();
    this.clear();
  }

  /** dash-qt shows the selector with two wallets or more. */
  get showsWalletSelector(): boolean {
    return this.wallets.length >= 2;
  }

  /** Command names for completion; the wallets for the selector (the first is selected). Runs
   * each time the tab shows. */
  async load(wallets: WalletSummary[]) {
    // The tab shows again: ↑ starts from the newest line.
    this.#cursor = null;
    this.setWallets(wallets);
    try {
      this.commands = await this.api.consoleCommands();
    } catch (e) {
      this.error = failureText(e);
    }
    this.changed();
  }

  setWallets(wallets: WalletSummary[]) {
    this.wallets = wallets;
    if (this.walletId === null || !wallets.some((w) => w.walletId === this.walletId)) this.walletId = wallets[0]?.walletId ?? null;
    this.changed();
  }

  /** Ctrl+L: the welcome text and the anti-scam warning only. */
  clear() {
    this.entries = [];
    this.#append("welcome", ConsoleText.welcome(this.mac));
    this.#append("warning", ConsoleText.scamWarning);
    this.changed();
  }

  /** Echoes and keeps the redacted line, then runs it; `false` when nothing ran (empty, busy, or
   * a line that does not parse, which is not kept), so the field keeps it. */
  async run(text: string): Promise<boolean> {
    const line = text.trim();
    if (this.running || line === "") return false;
    // Busy before the first await: a second Enter meanwhile must not run the line twice.
    this.running = true;
    const since = this.grants.epoch;
    this.changed();
    try {
      let redacted: string;
      try {
        redacted = await this.api.consoleRedact(line);
      } catch (e) {
        this.error = hasCode(e, "console.parse_error") ? ConsoleText.invalidCommandLine : failureText(e);
        return false;
      }
      this.error = null;
      this.history = [...this.history, redacted].slice(-HISTORY_LIMIT);
      this.#cursor = null;
      this.#append("command", redacted);
      this.changed();
      await this.#execute(line, since);
    } finally {
      this.running = false;
      this.changed();
    }
    return true;
  }

  /** Runs the line; when it needs a grant, asks for it and runs the line once more with it,
   * unless the grants were cancelled since the line was entered (`since`). */
  async #execute(line: string, since: number) {
    try {
      let out;
      try {
        out = await this.api.consoleExecute(this.walletId, line, null);
      } catch (e) {
        if (!hasCode(e, "console.authorization_required") || e.data?.kind !== "authorize") throw e;
        const again = await this.grants.withGrant(e.data.purpose, e.data.walletId, (grant) => this.api.consoleExecute(this.walletId, line, grant.id), since, undefined, nothingReviewed("console"));
        if (again === null) return this.#append("error", ConsoleText.authorizationCancelled);
        out = again.value;
      }
      this.#append("reply", out.text, out.isJson);
    } catch (e) {
      this.#append("error", consoleErrorText(e));
    }
  }

  /** Up arrow: the previous history line; `null` with no history. */
  historyUp(): string | null {
    if (this.history.length === 0) return null;
    this.#cursor = Math.max((this.#cursor ?? this.history.length) - 1, 0);
    return this.history[this.#cursor];
  }

  /** Down arrow: the next line, or empty past the newest; `null` when not browsing. */
  historyDown(): string | null {
    if (this.#cursor === null) return null;
    const next = this.#cursor + 1;
    if (next >= this.history.length) {
      this.#cursor = null;
      return "";
    }
    this.#cursor = next;
    return this.history[next];
  }

  /** Tab completion over every command name plus `help` and `help-console`. */
  completions(prefix: string): string[] {
    const p = prefix.toLowerCase();
    return [...new Set([...this.commands.map((c) => c.name), "help", "help-console"])].filter((n) => n.startsWith(p)).sort();
  }

  selectWallet(walletId: string | null) {
    if (walletId === this.walletId) return;
    this.walletId = walletId;
    const w = this.wallets.find((x) => x.walletId === walletId);
    this.#append("info", w ? ConsoleText.executingWith(walletDisplayName(w)) : ConsoleText.executingWithout);
    this.changed();
  }

  setFontSize(size: number) {
    const clamped = Math.min(Math.max(size, FONT_SIZES.min), FONT_SIZES.max);
    if (clamped === this.fontSize) return;
    this.fontSize = clamped;
    this.changed();
  }

  #append(kind: EntryKind, text: string, isJson = false) {
    this.entries = [...this.entries, { id: this.#nextId++, kind, text, isJson }];
  }
}
