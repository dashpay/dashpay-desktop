// The screens shown instead of the wallet when its data can't be opened: a store refusal, the screen the
// engine gives as it gives it (it changed nothing); a restore the user asked for that stopped the open,
// by its state; an upgrade that stopped on the machine (it runs again at the next start); a data folder
// other accounts can change (the engine read nothing below it); and StorageInUse (the session before
// still holds the data). Each replaces the shell, so none ever shows onboarding, an empty wallet list or
// a zero balance. A restore only ever runs at the next start: "Restore earlier data" asks for it and
// restarts. A damaged store's "Set up from recovery phrase" moves the network to a new folder and
// restarts: onboarding then shows there, restore only. The Restore screen offers it too once a restore
// was refused for a shielded hold.

import { errorMessage } from "../api/errorText";
import { useId, useState, type ReactNode } from "react";
import { hasCode, type Backend } from "../api/backend";
import type { ChosenNetwork } from "../api/generated/types";
import { RESTORE_HOLD_CAUSES, storeRestore, type NotPrivateData, type RestoreState, type StoreButton, type StoreLine, type StoreRefusedData, type StoreRestoreData, type StoreScreen } from "../api/storeOpen";
import { useBackend, useRestoreAvailable } from "../api/queries";
import { device } from "../app/device";
import { ui } from "../app/ui";
import { DashButton, DashLogo } from "../components/basics";
import { Sheet } from "../components/sheet";
import { Model, useModel } from "../onboarding/model";
import { currentLanguage, t, useT, type Translate } from "../i18n";
import { acrossParagraphs, flatten } from "../i18n/core";
import { en } from "../i18n/en";
import { FailedLink, failedLinkUrl, SupportSheet } from "./settings/About";
import { Problem } from "./settings/parts";

const ENGLISH = flatten(en);
const ISSUES_HINT = "settings.about.links.issuesHint";

type LooseTranslate = (key: string, values?: Record<string, string>) => string;

/** The catalog's text for a `storeUpgrade.*` key in the language in use; for any other key, or one the
 * catalog lacks, the engine's English: never other copy. */
export function textFor(tr: Translate, key: string, english: string, folder: string): string {
  return inCatalog(key) ? (tr as unknown as LooseTranslate)(key, { folder }) : english;
}

const inCatalog = (key: string) => key.startsWith("storeUpgrade.") && ENGLISH.has(key);

/** Left-to-right isolate (U+2066 … U+2069), around English standing in for a right-to-left language. */
const LRI = "\u2066";
const PDI = "\u2069";

const START_AGAIN = "storeUpgrade.refused.startAgain";

/** Lines joined as the engine joins a refusal's (`RefusedScreen::text`), a second way out as a paragraph of its
 * own; `null` for none. */
const joined = (lines: readonly StoreLine[]): string | null =>
  lines.length === 0 ? null : lines.slice(1).reduce((text, l) => `${text}${l.key === START_AGAIN ? "\n\n" : " "}${l.text}`, `${lines[0].text}:`);

/** A refusal's text in the language: its lines by their keys, joined as the engine joins them. A line the
 * catalog lacks keeps the engine's English, isolated left to right in a right-to-left language. The
 * engine's text, unchanged, when it sends no lines or lines that don't join to it. */
export function screenText(tr: Translate, screen: StoreScreen, folder: string, rtl: boolean): string {
  const lines = screen.lines ?? [];
  if (joined(lines) !== screen.text) return screen.text;
  const english = (text: string) => (rtl ? `${LRI}${acrossParagraphs(text, LRI, PDI)}${PDI}` : text);
  return joined(lines.map((l) => ({ ...l, text: inCatalog(l.key) ? textFor(tr, l.key, l.text, folder) : english(l.text) }))) ?? screen.text;
}

const RECOVER_KEY = "storeUpgrade.refused.recover";
const REPORT_KEY = "storeUpgrade.refused.report";
const PREVIOUS_WAY_OUT = "storeUpgrade.refused.wayOut.previous";
const RESTORE_WAY_OUT = "storeUpgrade.refused.wayOut.restore";
const RESTORE_HELD_KEY = "storeUpgrade.recover.restoreHeld";

export type ButtonAction = "quit" | "restart" | "reopen" | "keep" | "cancelRestore" | "report" | "restore" | "recover" | "back";

const ACTIONS: Record<string, ButtonAction> = {
  "storeUpgrade.restore.foreign.keep": "keep",
  "storeUpgrade.refused.restore": "restore",
  "storeUpgrade.refused.recover": "recover",
  "storeUpgrade.restore.refused.ok": "reopen",
  "storeUpgrade.restore.noSpace.ok": "reopen",
  "storeUpgrade.restore.notStarted.cancel": "cancelRestore",
  "storeUpgrade.restore.notStarted.restart": "restart",
  "storeUpgrade.restore.incomplete.restart": "restart",
  "storeUpgrade.restore.notStarted.report": "report",
  "storeUpgrade.restore.incomplete.report": "report",
  "storeUpgrade.refused.report": "report",
  "storeUpgrade.notPrivate.retry": "reopen",
  "storeUpgrade.notPrivate.report": "report",
  "settings.about.links.issues": "report",
};

/** What each button key does. A key not here renders disabled: its action comes with the screen that
 * adds it. */
export function buttonAction(key: string): ButtonAction | null {
  return Object.hasOwn(ACTIONS, key) ? ACTIONS[key] : key.endsWith(".quit") ? "quit" : null;
}

/** The buttons of a restore state's screen, by their last key segment, in order; the first has the focus,
 * except on the foreign screen, where none has it (Keep is never the default). */
export const RESTORE_BUTTONS: Record<RestoreState, readonly string[]> = {
  refused: ["ok"],
  noSpace: ["ok"],
  notStarted: ["restart", "cancel", "report", "quit"],
  incomplete: ["restart", "report", "quit"],
  foreign: ["keep", "report", "quit"],
};

/** The not-private screen's buttons, by their last key segment, in order; the first has the focus. */
export const NOT_PRIVATE_BUTTONS = ["retry", "report", "quit"] as const;

/** A restore screen's button key: `storeUpgrade.restore.<state>.<k>`; the foreign screen's Report a
 * problem is `settings.about.links.issues`, as `copy::restore_foreign::screen()` names it. */
export function restoreButtonKey(state: RestoreState, k: string): string {
  return state === "foreign" && k === "report" ? "settings.about.links.issues" : `storeUpgrade.restore.${state}.${k}`;
}

type ActionsApi = Pick<Backend, "quitApp" | "restartApp" | "keepCurrentFiles" | "cancelRestore" | "requestRestore" | "recoverInFreshFolder" | "openProjectLink">;

/** Why a restore was refused while a shielded spend holds, in MG's words: the in-flight line only for a
 * spend that may still go through, then the way forward; `folder` is the refused folder. */
export function restoreHeldText(tr: Translate, reason: string | null, folder: string): string {
  const clears = reason === "inFlight" ? [tr("storeUpgrade.restore.held.inFlight")] : [];
  return [tr("storeUpgrade.restore.held.text"), ...clears, tr("storeUpgrade.restore.held.next", { folder })].join(" ");
}

/** What a failed action shows: a refused restore request in MG's words, the error's own, else the
 * generic line. */
function problemOf(e: unknown, folder: string): string {
  if (storeRestore(e)?.state === "refused") return t("storeUpgrade.restore.refused.text");
  if (hasCode(e, "shielded_spend_unresolved")) return restoreHeldText(t, e.data?.kind === "shieldedHold" ? e.data.reason : null, folder);
  return errorMessage(e, t("onboarding.error.generic"));
}

/** The actions of the screens instead of the wallet, through dw-app, with the latest failure. A call
 * that opens the wallet data again (Keep the current files, Cancel restore) runs `reopen` once it is
 * done; a restore asked for restarts the app. */
export class OpenFailureActions extends Model {
  problem: string | null = null;
  /** The issues page a failed Report a problem names, to copy. */
  failedLink: string | null = null;
  running = false;
  /** RESTORE-REQUESTED is written and the restart that runs it has not happened yet. */
  requested = false;
  /** The network moved to its new folder and the restart that opens it has not happened yet. */
  recovered = false;
  /** The restore was refused for a shielded hold: Set up from recovery phrase is the way out. */
  restoreHeld = false;

  /** `folder` is the data folder the screens are about. */
  constructor(
    private readonly api: ActionsApi,
    private readonly folder = "",
  ) {
    super();
  }

  quit = () => this.#leave(() => this.api.quitApp());
  restart = () => this.#leave(() => this.api.restartApp());
  keep = (reopen: () => void) => this.#then(() => this.api.keepCurrentFiles(), reopen);
  cancelRestore = (reopen: () => void) => this.#then(() => this.api.cancelRestore(), reopen);
  /** The confirm's Restart and restore: the request, then the restart that runs it; after a failed
   * restart, only the restart again. The confirm is only reachable from the refused-open screen
   * with a Restore earlier data action. */
  restore = async () => {
    const held = (e: unknown) => {
      this.restoreHeld ||= hasCode(e, "shielded_spend_unresolved");
      return false;
    };
    if (!this.requested) this.requested = await this.#run(() => this.api.requestRestore(), held);
    if (this.requested) await this.restart();
  };
  /** The recover confirm's Restart and set up: the new folder, then the restart that opens it; after a
   * failed restart, only the restart again. */
  recover = async (network: ChosenNetwork | null = null) => {
    if (!this.recovered) this.recovered = await this.#run(() => this.api.recoverInFreshFolder(network));
    if (this.recovered) await this.restart();
  };
  /** The confirm closed: a request whose restart failed is dropped, so closing it leaves nothing asked. */
  dismissRestore = async () => {
    if (this.requested && (await this.#run(() => this.api.cancelRestore()))) this.requested = false;
  };
  /** Clears the last failure, as a new step starts. */
  clear = () => {
    this.problem = null;
    this.failedLink = null;
    this.changed();
  };
  report = async () => {
    this.failedLink = null;
    await this.#run(
      () => this.api.openProjectLink("issues"),
      (e) => (this.failedLink = failedLinkUrl(e)) !== null,
    );
  };

  /** The app is on its way out once `call` is taken: a phone says so until it is gone, as the wallet locks
   * and its data closes first. */
  async #leave(call: () => Promise<unknown>) {
    if ((await this.#run(call)) && device.info.mobile) ui.set({ leaving: true });
  }

  async #then(call: () => Promise<unknown>, after: () => void) {
    if (await this.#run(call)) after();
  }

  /** Runs `call`; `quiet` takes a failure it shows itself. */
  async #run(call: () => Promise<unknown>, quiet?: (e: unknown) => boolean): Promise<boolean> {
    this.problem = null;
    this.running = true;
    this.changed();
    try {
      await call();
      return true;
    } catch (e) {
      if (!quiet?.(e)) this.problem = problemOf(e, this.folder);
      return false;
    } finally {
      this.running = false;
      this.changed();
    }
  }
}

function useActions(folder?: string) {
  const backend = useBackend();
  const [actions] = useState(() => new OpenFailureActions(backend, folder));
  return useModel(actions);
}

/** What a screen's Report a problem opens: on a phone Settings' report, which goes to the share sheet with
 * the app's log and needs no open wallet; on a computer the issues page, its log being a file there. */
export function useReport(actions: OpenFailureActions, refused: ChosenNetwork | null = null): [run: (action: ButtonAction, reopen: () => void) => void, sheet: ReactNode] {
  const [open, setOpen] = useState(false);
  const run = (action: ButtonAction, reopen: () => void) => {
    if (action !== "report" || !device.info.mobile) return perform(actions, action, reopen);
    actions.clear();
    setOpen(true);
  };
  return [run, open && <SupportSheet refused={refused} onClose={() => setOpen(false)} />];
}

/** Runs a screen button's action; `reopen` tries the open again. */
export function perform(actions: OpenFailureActions, action: ButtonAction, reopen: () => void) {
  if (action === "quit") void actions.quit();
  else if (action === "restart") void actions.restart();
  else if (action === "reopen") reopen();
  else if (action === "keep") void actions.keep(reopen);
  else if (action === "cancelRestore") void actions.cancelRestore(reopen);
  else if (action === "report") void actions.report();
}

function Panel({
  id,
  testId,
  title,
  text,
  problem,
  failedLink = null,
  describedBy = [],
  children,
}: {
  id: string;
  testId: string;
  title: string;
  text: string;
  problem: string | null;
  failedLink?: string | null;
  /** Ids of further lines that describe the dialog, after its text. */
  describedBy?: string[];
  children: ReactNode;
}) {
  return (
    <div className="onboarding" role="alertdialog" aria-modal="true" aria-labelledby={`${id}-title`} aria-describedby={[`${id}-body`, ...describedBy].join(" ")} data-testid={testId}>
      <div className="onboarding-panel">
        <header className="onboarding-header">
          <span className="onboarding-header-side" />
          <span className="onboarding-brand">
            <DashLogo className="onboarding-logo" />
          </span>
          <span className="onboarding-header-side" />
        </header>
        <main className="onboarding-body">
          <h1 className="onboarding-title" id={`${id}-title`}>
            {title}
          </h1>
          <p className="onboarding-text store-open-text" id={`${id}-body`} data-testid={`${testId}-text`}>
            {text}
          </p>
          {children}
          <Problem text={problem} testId={`${testId}-problem`} />
          {failedLink && (
            <p className="form-problem" role="alert" data-testid={`${testId}-link-failed`}>
              <FailedLink url={failedLink} />
            </p>
          )}
        </main>
      </div>
    </div>
  );
}

/** A button as a screen shows it: the engine's button and what it does (`null`: disabled). */
type ShownButton = StoreButton & { action: ButtonAction | null };

function Buttons({ id, testId, buttons, hint, busy, onAction }: { id: string; testId: string; buttons: ShownButton[]; hint: string | null; busy: boolean; onAction: (action: ButtonAction) => void }) {
  return (
    <>
      <div className="onboarding-actions">
        {buttons.map((b) => (
          <DashButton
            key={b.key}
            variant={b.destructive ? "plainRed" : b.defaultFocus ? "filledBlue" : b.action === "report" ? "plainBlue" : b.action === "quit" || b.action === "back" ? "tintedGray" : "tintedBlue"}
            size="large"
            fill
            autoFocus={b.defaultFocus}
            disabled={b.action === null || (busy && b.action !== "quit")}
            aria-describedby={hint ? `${id}-hint` : undefined}
            data-testid={`${testId}-button-${b.key}`}
            onClick={b.action === null ? undefined : () => onAction(b.action!)}
          >
            {b.label}
          </DashButton>
        ))}
      </div>
      {hint && (
        <p id={`${id}-hint`} className="field-hint" data-testid={`${testId}-hint`}>
          {hint}
        </p>
      )}
    </>
  );
}

export interface StoreRefusalViewProps {
  refusal: StoreRefusedData;
  problem: string | null;
  failedLink?: string | null;
  /** A verified snapshot is there: "Restore earlier data" shows (only then). */
  restoreAvailable?: boolean;
  /** Restore earlier data was refused for a shielded hold in this window: the Restore screen offers Set
   * up from recovery phrase after it. */
  restoreHeld?: boolean;
  busy?: boolean;
  canGoBack?: boolean;
  onAction: (action: ButtonAction) => void;
}

/** The Restore screen's buttons once a restore was refused for a shielded hold: Set up from recovery
 * phrase after Restore earlier data, unless the engine's screen has it already. */
function withRecover(buttons: StoreButton[], english: string): StoreButton[] {
  if (buttons.some((b) => b.key === RECOVER_KEY)) return buttons;
  const at = buttons.findIndex((b) => buttonAction(b.key) === "restore") + 1;
  return [...buttons.slice(0, at), { key: RECOVER_KEY, label: english, destructive: false, defaultFocus: false }, ...buttons.slice(at)];
}

/** The buttons of a file only the earlier version opens: a phone has no earlier version to go back to, so
 * Report a problem comes before Quit. */
function withReport(buttons: StoreButton[], english: string): StoreButton[] {
  const at = buttons.findIndex((b) => buttonAction(b.key) === "quit");
  return [...buttons.slice(0, at), { key: REPORT_KEY, label: english, destructive: false, defaultFocus: false }, ...buttons.slice(at)];
}

/** The engine's screen as it gives it: title, text, a button per its buttons, and its hint under them.
 * "Restore earlier data" shows only while a verified snapshot is there. On the Restore screen, once a
 * restore was refused for a shielded hold (here, or the engine's screen offering Set up from recovery
 * phrase), that way out shows and its line replaces the Restore way out's. */
export function StoreRefusalView({ refusal, problem, failedLink = null, restoreAvailable = false, restoreHeld = false, busy = false, canGoBack = false, onAction }: StoreRefusalViewProps) {
  const tr = useT();
  const id = useId();
  const { screen, folder } = refusal;
  const restoreScreen = screen.textKey === RESTORE_WAY_OUT;
  const noWayBack = device.info.mobile && screen.textKey === PREVIOUS_WAY_OUT;
  const shown = restoreScreen && restoreHeld ? withRecover(screen.buttons, tr(RECOVER_KEY)) : noWayBack ? withReport(screen.buttons, tr(REPORT_KEY)) : screen.buttons;
  const held = restoreScreen && shown.some((b) => b.key === RECOVER_KEY);
  const textScreen = held ? { ...screen, lines: screen.lines.map((l) => (l.key === RESTORE_WAY_OUT ? { ...l, key: RESTORE_HELD_KEY } : l)) } : screen;
  const buttons = shown
    .map<ShownButton>((b) => {
      const action = buttonAction(b.key);
      if (canGoBack && action === "quit") return { ...b, key: "back", label: tr("onboarding.back"), action: "back" };
      return { ...b, label: textFor(tr, b.key, b.label, folder), action };
    })
    .filter((b) => b.action !== "restore" || restoreAvailable);
  const issuesHint = screen.hint?.key === ISSUES_HINT && screen.hint.text === ENGLISH.get(ISSUES_HINT);
  const hint = issuesHint ? tr(ISSUES_HINT) : screen.hint ? textFor(tr, screen.hint.key, screen.hint.text, folder) : null;
  // Report a problem always has the issues warning under it (MG); a screen whose one hint is another line gets it too.
  const warn = buttons.some((b) => b.action === "report") && screen.hint?.key !== ISSUES_HINT;
  const [text, secondWayOut] = screenText(tr, textScreen, folder, currentLanguage().dir === "rtl").split("\n\n");
  return (
    <Panel
      id={id}
      testId="store-refused"
      title={textFor(tr, screen.titleKey, screen.title, folder)}
      text={text}
      problem={problem}
      failedLink={failedLink}
      describedBy={secondWayOut ? [`${id}-second`] : []}
    >
      {secondWayOut && (
        <p className="onboarding-text store-open-text" id={`${id}-second`} data-testid="store-refused-second">
          {secondWayOut}
        </p>
      )}
      <Buttons id={id} testId="store-refused" buttons={buttons} hint={hint} busy={busy} onAction={onAction} />
      {warn && (
        <p className="field-hint" data-testid="store-refused-issues-hint">
          {tr(ISSUES_HINT)}
        </p>
      )}
    </Panel>
  );
}

export interface StoreRestoreViewProps {
  restore: StoreRestoreData;
  problem: string | null;
  failedLink?: string | null;
  busy?: boolean;
  onAction: (action: ButtonAction) => void;
}

/** A restore that stopped the open, by its state: the same screen for every cause but a shielded hold,
 * whose text says why. Report a problem has the issues warning
 * under the buttons; the foreign screen has what Keep means above it. */
export function StoreRestoreView({ restore, problem, failedLink = null, busy = false, onAction }: StoreRestoreViewProps) {
  const tr = useT();
  const say = tr as unknown as LooseTranslate;
  const id = useId();
  const { state, folder } = restore;
  // A phone app can't start itself again: Restart closes it there, as Quit does, and one of them is enough.
  const keys = RESTORE_BUTTONS[state].filter((k, _, all) => !(k === "quit" && device.info.mobile && all.includes("restart")));
  const foreign = state === "foreign";
  const buttons = keys.map((k, i): ShownButton => {
    const key = restoreButtonKey(state, k);
    return { key, label: say(key), destructive: false, defaultFocus: !foreign && i === 0, action: buttonAction(key) };
  });
  const reports = keys.includes("report");
  const hint = foreign ? say("storeUpgrade.restore.foreign.keepMeaning", { folder }) : reports ? tr(ISSUES_HINT) : null;
  const held = state === "notStarted" && Object.hasOwn(RESTORE_HOLD_CAUSES, restore.cause) ? RESTORE_HOLD_CAUSES[restore.cause as keyof typeof RESTORE_HOLD_CAUSES] : null;
  const copy = state === "incomplete" && restore.cause === "holdsUnchecked" ? "storeUpgrade.restore.holdsUnchecked" : `storeUpgrade.restore.${state}`;
  const text = held ? say(`storeUpgrade.restore.notStarted.held.${held}`, { folder }) : say(`${copy}.text`, { folder });
  return (
    <Panel id={id} testId="store-restore" title={say(`${copy}.title`)} text={text} problem={problem} failedLink={failedLink}>
      <Buttons id={id} testId="store-restore" buttons={buttons} hint={hint} busy={busy} onAction={onAction} />
      {foreign && reports && (
        <p className="field-hint" data-testid="store-restore-issues-hint">
          {tr(ISSUES_HINT)}
        </p>
      )}
    </Panel>
  );
}

/** The retry screen's buttons, as `copy::retry_copy_for` gives them: Report a problem, then Quit. */
export const RETRY_BUTTONS = ["storeUpgrade.refused.report", "storeUpgrade.refused.quit"] as const;

export interface StoreRetryViewProps {
  problem: string | null;
  failedLink?: string | null;
  busy?: boolean;
  onAction: (action: ButtonAction) => void;
}

/** The open's store upgrade stopped on the machine (`storage_retry`): free up space, then quit and open
 * again; never the earlier version, as the file may be part-upgraded. The issues warning is under the
 * buttons. */
export function StoreRetryView({ problem, failedLink = null, busy = false, onAction }: StoreRetryViewProps) {
  const tr = useT();
  const say = tr as unknown as LooseTranslate;
  const id = useId();
  const buttons = RETRY_BUTTONS.map((key, i): ShownButton => ({ key, label: say(key), destructive: false, defaultFocus: i === 0, action: buttonAction(key) }));
  return (
    <Panel id={id} testId="store-retry" title={tr("storeUpgrade.retry.noSpace.title")} text={tr("storeUpgrade.retry.noSpace.text")} problem={problem} failedLink={failedLink}>
      <Buttons id={id} testId="store-retry" buttons={buttons} hint={tr(ISSUES_HINT)} busy={busy} onAction={onAction} />
    </Panel>
  );
}

export interface StoreNotPrivateViewProps {
  notPrivate: NotPrivateData;
  problem: string | null;
  failedLink?: string | null;
  busy?: boolean;
  onAction: (action: ButtonAction) => void;
}

/** A data folder others can change: which folder and why, how to fix it, then Try again (focused), Report
 * a problem with the issues warning under the buttons, and Quit. */
export function StoreNotPrivateView({ notPrivate, problem, failedLink = null, busy = false, onAction }: StoreNotPrivateViewProps) {
  const tr = useT();
  const say = tr as unknown as LooseTranslate;
  const id = useId();
  const { folder, reason } = notPrivate;
  const [what, ...fix] = tr("storeUpgrade.notPrivate.text", { folder }).split("\n\n");
  const buttons = NOT_PRIVATE_BUTTONS.map((k, i): ShownButton => {
    const key = `storeUpgrade.notPrivate.${k}`;
    return { key, label: say(key), destructive: false, defaultFocus: i === 0, action: buttonAction(key) };
  });
  return (
    <Panel
      id={id}
      testId="store-not-private"
      title={tr("storeUpgrade.notPrivate.title")}
      text={what}
      problem={problem}
      failedLink={failedLink}
      describedBy={[`${id}-reason`, ...fix.map((_, i) => `${id}-fix-${i}`)]}
    >
      <p className="onboarding-text store-open-text" id={`${id}-reason`} data-testid="store-not-private-reason">
        {say(`storeUpgrade.notPrivate.reason.${reason}`)}
      </p>
      {fix.map((paragraph, i) => (
        <p key={i} className="onboarding-text store-open-text" id={`${id}-fix-${i}`} data-testid="store-not-private-fix">
          {paragraph}
        </p>
      ))}
      <Buttons id={id} testId="store-not-private" buttons={buttons} hint={tr(ISSUES_HINT)} busy={busy} onAction={onAction} />
    </Panel>
  );
}

export interface RestoreConfirmViewProps {
  folder: string;
  busy: boolean;
  problem: string | null;
  onConfirm: () => void;
  onClose: () => void;
  /** The restore was refused for a shielded hold: Set up from recovery phrase opens its confirm. */
  onRecover?: () => void;
}

/** R3's confirm, the only way to a restore: Cancel has the focus and writes nothing; Restart and restore
 * asks for the restore and restarts. Once a shielded hold refused it, Set up from recovery phrase shows
 * too. */
export function RestoreConfirmView({ folder, busy, problem, onConfirm, onClose, onRecover }: RestoreConfirmViewProps) {
  const tr = useT();
  return (
    <Sheet title={tr("storeUpgrade.restore.confirm.title")} width="medium" testId="restore-confirm" closable={!busy} onClose={onClose}>
      {tr("storeUpgrade.restore.confirm.text", { folder })
        .split("\n\n")
        .map((paragraph, i) => (
          <p key={i} className="sheet-text" data-testid="restore-confirm-text">
            {paragraph}
          </p>
        ))}
      <Problem text={problem} testId="restore-confirm-problem" />
      <div className="sheet-actions">
        <DashButton variant="tintedGray" data-autofocus disabled={busy} data-testid="restore-confirm-cancel" onClick={onClose}>
          {tr("storeUpgrade.restore.confirm.cancel")}
        </DashButton>
        {onRecover && (
          <DashButton variant="filledBlue" disabled={busy} data-testid="restore-confirm-recover" onClick={onRecover}>
            {tr(RECOVER_KEY)}
          </DashButton>
        )}
        <DashButton variant="plainRed" disabled={busy} aria-busy={busy} data-testid="restore-confirm-confirm" onClick={onConfirm}>
          {tr("storeUpgrade.restore.confirm.confirm")}
        </DashButton>
      </div>
    </Sheet>
  );
}

export interface RecoverConfirmViewProps {
  folder: string;
  busy: boolean;
  problem: string | null;
  onConfirm: () => void;
  onClose: () => void;
}

/** Set up from recovery phrase's confirm: Cancel has the focus and writes nothing; Restart and set up
 * moves the network to a new folder and restarts. `folder` is the refused folder. */
export function RecoverConfirmView({ folder, busy, problem, onConfirm, onClose }: RecoverConfirmViewProps) {
  const tr = useT();
  return (
    <Sheet title={tr("storeUpgrade.recover.confirm.title")} width="medium" testId="recover-confirm" closable={!busy} onClose={onClose}>
      <p className="sheet-text" data-testid="recover-confirm-text">
        {tr("storeUpgrade.recover.confirm.text", { folder })}
      </p>
      <Problem text={problem} testId="recover-confirm-problem" />
      <div className="sheet-actions">
        <DashButton variant="tintedGray" data-autofocus disabled={busy} data-testid="recover-confirm-cancel" onClick={onClose}>
          {tr("storeUpgrade.recover.confirm.cancel")}
        </DashButton>
        <DashButton variant="filledBlue" disabled={busy} aria-busy={busy} data-testid="recover-confirm-confirm" onClick={onConfirm}>
          {tr("storeUpgrade.recover.confirm.confirm")}
        </DashButton>
      </div>
    </Sheet>
  );
}

export interface OpenFailureScreenProps {
  /** Tries the open again: after Keep the current files, Cancel restore or OK. */
  onReopen: () => void;
  /** That open is running: the buttons wait for it. */
  retrying: boolean;
}

export function StoreRefusalScreen({ refusal, onReopen, retrying, recoveryNetwork = null, onBack }: OpenFailureScreenProps & { refusal: StoreRefusedData; recoveryNetwork?: ChosenNetwork | null; onBack?: () => void }) {
  const exit = useActions(refusal.folder);
  const [run, report] = useReport(exit, recoveryNetwork);
  const offersRestore = refusal.screen.buttons.some((b) => buttonAction(b.key) === "restore");
  const restoreAvailable = useRestoreAvailable(offersRestore).data === true;
  const [confirming, setConfirming] = useState<"restore" | "recover" | null>(null);
  const busy = exit.running || retrying;
  const confirm = (which: "restore" | "recover") => {
    exit.clear();
    setConfirming(which);
  };
  const close = () => {
    const which = confirming;
    setConfirming(null);
    if (which === "restore") void exit.dismissRestore();
    else exit.clear();
  };
  return (
    <>
      <StoreRefusalView
        refusal={refusal}
        problem={confirming ? null : exit.problem}
        failedLink={exit.failedLink}
        restoreAvailable={restoreAvailable}
        restoreHeld={exit.restoreHeld}
        busy={busy}
        canGoBack={onBack !== undefined}
        onAction={(action) => {
          if (action === "back") onBack?.();
          else if (action === "restore" || action === "recover") confirm(action);
          else run(action, onReopen);
        }}
      />
      {report}
      {confirming === "restore" && <RestoreConfirmView folder={refusal.folder} busy={busy} problem={exit.problem} onConfirm={() => void exit.restore()} onClose={close} onRecover={exit.restoreHeld ? () => confirm("recover") : undefined} />}
      {confirming === "recover" && <RecoverConfirmView folder={refusal.folder} busy={busy} problem={exit.problem} onConfirm={() => void exit.recover(recoveryNetwork)} onClose={close} />}
    </>
  );
}

export function StoreRestoreScreen({ restore, onReopen, retrying }: OpenFailureScreenProps & { restore: StoreRestoreData }) {
  const exit = useActions();
  const [run, report] = useReport(exit);
  return (
    <>
      <StoreRestoreView restore={restore} problem={exit.problem} failedLink={exit.failedLink} busy={exit.running || retrying} onAction={(action) => run(action, onReopen)} />
      {report}
    </>
  );
}

export function StoreNotPrivateScreen({ notPrivate, onReopen, retrying }: OpenFailureScreenProps & { notPrivate: NotPrivateData }) {
  const exit = useActions();
  const [run, report] = useReport(exit);
  return (
    <>
      <StoreNotPrivateView notPrivate={notPrivate} problem={exit.problem} failedLink={exit.failedLink} busy={exit.running || retrying} onAction={(action) => run(action, onReopen)} />
      {report}
    </>
  );
}

export function StoreRetryScreen({ retrying }: { retrying: boolean }) {
  const exit = useActions();
  const [run, report] = useReport(exit);
  return (
    <>
      <StoreRetryView problem={exit.problem} failedLink={exit.failedLink} busy={exit.running || retrying} onAction={(action) => run(action, () => {})} />
      {report}
    </>
  );
}

/** A phone's app on its way out, over every page and the lock screen: it ends by itself. */
export function ClosingView() {
  const tr = useT();
  return (
    <Panel id={useId()} testId="app-closing" title={tr("app.storageInUse.title")} text={tr("app.storageInUse.closing")} problem={null}>
      {null}
    </Panel>
  );
}

export interface StorageInUseViewProps {
  retryable: boolean;
  /** Try again's open is running: the button waits for it. */
  retrying: boolean;
  problem: string | null;
  onRetry: () => void;
  onRestart: () => void;
}

/** `retryable: false` (a build where only a restart frees the data): no Try again, in the text or as a button. */
export function StorageInUseView({ retryable, retrying, problem, onRetry, onRestart }: StorageInUseViewProps) {
  const tr = useT();
  const id = useId();
  return (
    <Panel id={id} testId="storage-in-use" title={tr("app.storageInUse.title")} text={retryable ? tr("app.storageInUse.text") : tr("app.storageInUse.textRestartOnly")} problem={problem}>
      <div className="onboarding-actions">
        {retryable && (
          <DashButton variant="filledBlue" size="large" fill autoFocus disabled={retrying} aria-busy={retrying} data-testid="storage-in-use-retry" onClick={onRetry}>
            {tr("app.storageInUse.tryAgain")}
          </DashButton>
        )}
        <DashButton variant={retryable ? "tintedBlue" : "filledBlue"} size="large" fill autoFocus={!retryable} data-testid="storage-in-use-restart" onClick={onRestart}>
          {tr("app.storageInUse.restart")}
        </DashButton>
      </div>
    </Panel>
  );
}

export function StorageInUseScreen({ retryable, retrying, onRetry }: { retryable: boolean; retrying: boolean; onRetry: () => void }) {
  const exit = useActions();
  return <StorageInUseView retryable={retryable} retrying={retrying} problem={exit.problem} onRetry={onRetry} onRestart={() => void exit.restart()} />;
}
