// The recovery phrase on screen (IOS-003) and typed (IOS-007, U-02 D7, D18), with the BIP39
// passphrase and the wallet choice of the flows that take one.

import { useId, useLayoutEffect, useRef, useState } from "react";
import { retryProtection, type Protection } from "../app/ui";
import { device } from "../app/device";
import type { WalletChoice } from "../onboarding/model";
import type { VerifyChip } from "../onboarding/phraseCheck";
import type { PhraseEntry } from "../onboarding/phraseEntry";
import { PhraseText } from "../onboarding/phraseEntry";
import { completeWord, deadEndWord, partialWord, RESTORE_COUNTS } from "../onboarding/words";
import { useCompact } from "../app/layout";
import { t as tNow, useT } from "../i18n";
import { DashButton, EyeIcon } from "./basics";
import { WalletName } from "./walletName";
import { PasteButton } from "./PasteButton";
import { useEmptied } from "../app/emptiedField";

export const ProtectionText = {
  get preparing() {
    return tNow("components.phrase.preparing");
  },
  get failed() {
    return tNow("components.phrase.failed");
  },
  get failedKeys() {
    return tNow("components.phrase.failedKeys");
  },
};

/** What a view that shows or takes a recovery phrase shows until the window is kept out of
 * screen captures (U-02 D27): "Preparing…", or why it is not, with Try again; Cancel where the
 * view has one. Never the secret. */
export function ProtectionPending({
  protection,
  onCancel,
  failedText,
}: {
  protection: Protection;
  onCancel?: (() => void) | null;
  failedText?: string;
}) {
  const t = useT();
  // Cancel either way: a protection that never answers must not trap Add Wallet.
  const cancel = onCancel && (
    <DashButton variant="tintedGray" data-testid="protection-cancel" onClick={onCancel}>
      {t("common.cancel")}
    </DashButton>
  );
  if (protection !== "failed") {
    return (
      <>
        <p className="sheet-text" role="status" data-testid="protection-pending">
          {t("components.phrase.preparing")}
        </p>
        {cancel && <div className="sheet-actions">{cancel}</div>}
      </>
    );
  }
  return (
    <div role="alert" data-testid="protection-failed">
      <p className="form-problem">{failedText ?? t("components.phrase.failed")}</p>
      <div className="sheet-actions">
        {cancel}
        <DashButton variant="filledBlue" data-autofocus data-testid="protection-retry" onClick={retryProtection}>
          {t("components.phrase.tryAgain")}
        </DashButton>
      </div>
    </div>
  );
}

/** Copying a phrase puts it where clipboard managers keep it: the phrase's elements refuse it
 * (D18), and their text cannot be selected (`.phrase-grid`, `.verify-*` in app.css). */
export const noCopy = (e: React.ClipboardEvent) => e.preventDefault();

/** The words, numbered, in columns. */
export function PhraseGrid({ words, testId }: { words: string[]; testId: string }) {
  const t = useT();
  return (
    <ol className="phrase-grid" data-testid={testId} translate="no" onCopy={noCopy} onCut={noCopy}>
      {words.map((word, i) => (
        <li key={i} className="phrase-cell">
          <span className="phrase-index" aria-hidden="true">
            {t("components.phrase.index", { count: i + 1 })}
          </span>
          <span className="phrase-word">{word}</span>
        </li>
      ))}
    </ol>
  );
}

/** The positions (0-based) of the words the engine found in no word list, as the field shows them:
 * not the word still being typed, and none while a newer edit is being checked. */
function unknownShown(entry: PhraseEntry, typing: boolean): number[] {
  const check = entry.check;
  if (!check || entry.pending) return [];
  return check.unknownWordIndices.filter((i) => !typing || i < check.wordCount - 1);
}

/** `text` as the field lays it out, the unknown words (by position) wrapped for their underline. */
function markedWords(text: string, unknown: ReadonlySet<number>) {
  let word = -1;
  return text.split(/(\s+)/u).map((part, i) => {
    if (part === "" || /^\s+$/u.test(part)) return part;
    word += 1;
    return unknown.has(word) ? (
      <mark key={i} className="phrase-mark">
        {part}
      </mark>
    ) : (
      part
    );
  });
}

/** Copies the phrase after a warning that clipboard managers keep what is copied; Windows and macOS
 * keep it out of their clipboard history and other devices, and it leaves the clipboard at the lock
 * (`device.copySecret`). Not on a phone:
 * its clipboard is shared further (keyboards' history and sync, other devices, apps reading on
 * paste), and nothing marks the words local-only or sensitive there. */
export function PhraseCopy({ words }: { words: string[] }) {
  if (device.info.mobile) return null;
  return <PhraseCopyAction words={words} />;
}

function PhraseCopyAction({ words }: { words: string[] }) {
  const t = useT();
  const warning = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const [state, setState] = useState<"idle" | "confirm" | "writing" | "copied" | "failed">("idle");
  const cancel = () => {
    setState("idle");
    trigger.current?.focus();
  };
  const copy = async () => {
    setState("writing");
    trigger.current?.focus();
    try {
      // Through the shell: kept out of clipboard history and other devices, cleared at the lock.
      await device.copySecret(words.join(" "));
      setState("copied");
    } catch {
      setState("failed");
    }
  };
  return (
    <div
      className="onboarding-actions"
      onKeyDown={(event) => {
        if (state !== "confirm" || event.key !== "Escape") return;
        event.stopPropagation();
        cancel();
      }}
    >
      <DashButton
        ref={trigger}
        variant="tintedGray"
        data-testid="phrase-copy"
        aria-expanded={state === "confirm"}
        aria-disabled={state === "writing"}
        onClick={() => state !== "writing" && setState(state === "confirm" ? "idle" : "confirm")}
      >
        {t("components.phrase.copy")}
      </DashButton>
      {state === "confirm" && (
        <>
          <p className="sheet-warning" id={warning}>{t("components.phrase.copyWarning")}</p>
          <div className="sheet-actions">
            <DashButton variant="tintedGray" autoFocus aria-describedby={warning} onClick={cancel}>
              {t("common.cancel")}
            </DashButton>
            <DashButton variant="filledBlue" data-testid="phrase-copy-confirm" aria-describedby={warning} onClick={copy}>
              {t("components.phrase.copyAnyway")}
            </DashButton>
          </div>
        </>
      )}
      {state === "copied" && <p className="form-ok" role="status">{t("components.phrase.copied")}</p>}
      {state === "failed" && <p className="form-problem" role="alert">{t("components.copy.failed")}</p>}
    </div>
  );
}

/** A tapped suggestion leaves the focus, and a phone's keyboard, on the phrase field. */
const keepFieldFocus = (e: { preventDefault(): void }) => e.preventDefault();

/** A textarea for a recovery phrase with the engine's verdict, the word suggestions (click, or
 * Tab for the first) and the Dash Core-only note. The text lives in the caller (`text`). */
export function PhraseInput({
  testId,
  entry,
  text,
  onChange,
  coreConfirm,
}: {
  testId: string;
  entry: PhraseEntry;
  text: string;
  onChange: (text: string) => void;
  /** Asks the user to say a phrase that passes only Dash Core's weak checksum came from Dash Core. */
  coreConfirm?: { checked: boolean; onChange: (on: boolean) => void };
}) {
  const t = useT();
  const id = useId();
  const [blurred, setBlurred] = useState(false);
  // A phone also marks the words not in the word list in place, and counts the words.
  const compact = useCompact();
  // On a phone a last word that can no longer become a word is wrong already: once its check is in,
  // it is marked and named as an earlier one is.
  const typing = partialWord(text) !== "" && !blurred && (!compact || entry.pending || !deadEndWord(text));
  const problem = entry.shownProblem(typing);
  const complete = (word: string) => onChange(completeWord(text, word));
  // A complete valid phrase needs no suggestions in any window width: nothing floats over what
  // follows it, and pressing Tab moves focus instead of altering a valid last word (#2449).
  const offered = entry.suggestions.length > 0 && !entry.valid;
  const [pasteNote, setPasteNote] = useState(false);
  const count = text.split(/\s+/u).filter(Boolean).length;
  const target = [...RESTORE_COUNTS].find((n) => n >= count) ?? Math.max(...RESTORE_COUNTS);
  const unknown = compact ? unknownShown(entry, typing) : [];
  const marks = useRef<HTMLDivElement>(null);
  // The marks lay the text out exactly as the field does: its type and box, and its scroll.
  const marked = unknown.join(",");
  useLayoutEffect(() => {
    const over = marks.current;
    const under = field.current;
    if (!over || !under) return;
    const cs = getComputedStyle(under);
    for (const p of ["font", "letterSpacing", "wordSpacing", "lineHeight", "padding", "borderWidth", "textIndent"] as const) over.style[p] = cs[p];
    over.style.borderStyle = "solid";
    over.style.borderColor = "transparent";
    over.scrollTop = under.scrollTop;
  }, [text, marked]);
  // The whole phrase at once, from the clipboard: one word per space, as the engine reads it.
  const field = useRef<HTMLTextAreaElement>(null);
  const emptied = useEmptied(text, field);
  // A phrase pasted in leaves the clipboard: writing over it asks for no permission anywhere.
  const clearClipboard = () => void navigator.clipboard?.writeText("").catch(() => undefined);
  const paste = (clip: string | null) => {
    // A web view that refuses the read: the field takes focus, so the OS's own Paste works.
    if (clip === null) return field.current?.focus();
    const words = clip.trim().split(/\s+/).filter(Boolean);
    setPasteNote(words.length === 0);
    if (words.length === 0) return device.haptic("warning");
    setBlurred(true);
    onChange(words.join(" ").toLowerCase());
    clearClipboard();
  };
  return (
    <div className="phrase-input" data-valid={entry.valid || undefined}>
      <div className="form-field">
        <span className="phrase-input-head">
          <label htmlFor={id}>{t("components.phrase.label")}</label>
          {compact && count > 0 && (
            <span className="phrase-count" data-testid={`${testId}-count`}>
              {t("components.phrase.count", { count: String(count), total: String(target) })}
            </span>
          )}
          <PasteButton className="compact-only phrase-paste" data-testid={`${testId}-paste`} label={t("components.phrase.paste")} onText={paste} clearAfter />
        </span>
        <div className="phrase-field">
        <textarea
          ref={emptied}
          id={id}
          className="phrase-textarea"
          data-testid={`${testId}-input`}
          // Its visible label, said outright too: Android's WebView can hand TalkBack the id instead.
          aria-label={t("components.phrase.label")}
          data-autofocus
          rows={4}
          value={text}
          autoComplete="off"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
          translate="no"
          aria-invalid={problem ? true : undefined}
          aria-describedby={`${id}-state`}
          onChange={(e) => {
            setBlurred(false);
            onChange(e.target.value);
          }}
          onBlur={() => setBlurred(true)}
          onPaste={() => window.setTimeout(clearClipboard)}
          onScroll={(e) => {
            if (marks.current) marks.current.scrollTop = e.currentTarget.scrollTop;
          }}
          onKeyDown={(e) => {
            if (e.key === "Tab" && !e.shiftKey && offered) {
              e.preventDefault();
              complete(entry.suggestions[0]);
            }
          }}
        />
        {unknown.length > 0 && (
          <div ref={marks} className="phrase-marks" aria-hidden="true" data-testid={`${testId}-marks`}>
            {markedWords(text, new Set(unknown))}
          </div>
        )}
        </div>
      </div>
      {offered && (
        <div className="phrase-suggestions" role="group" aria-label={t("components.phrase.suggestions")}>
          {entry.suggestions.map((word) => (
            <button
              key={word}
              type="button"
              className="phrase-suggestion"
              data-testid={`${testId}-suggestion`}
              onPointerDown={keepFieldFocus}
              onMouseDown={keepFieldFocus}
              onClick={() => complete(word)}
            >
              {word}
            </button>
          ))}
        </div>
      )}
      <div id={`${id}-state`} aria-live="polite">
        {pasteNote && !text ? (
          <p className="form-hint" data-testid={`${testId}-paste-empty`}>
            {t("components.phrase.pasteEmpty")}
          </p>
        ) : problem ? (
          <p className="form-problem" data-testid={`${testId}-problem`}>
            {problem}
          </p>
        ) : entry.valid && entry.coreOnly ? (
          <p id={`${id}-core-only`} className="sheet-warning" data-testid={`${testId}-core-only`}>
            {PhraseText.coreOnly}
          </p>
        ) : entry.valid ? (
          <p className={compact ? "sr-only" : "form-ok"} data-testid={`${testId}-valid`}>
            {t("components.phrase.valid")}
          </p>
        ) : null}
      </div>
      {coreConfirm && entry.valid && entry.coreOnly && (
        <label className="check-row">
          <input
            type="checkbox"
            data-testid={`${testId}-core-confirm`}
            aria-describedby={coreConfirm.checked ? `${id}-core-only ${id}-also-in-core` : `${id}-core-only`}
            checked={coreConfirm.checked}
            onChange={(e) => coreConfirm.onChange(e.target.checked)}
          />
          {PhraseText.coreConfirm}
        </label>
      )}
      {coreConfirm?.checked && entry.valid && entry.coreOnly && (
        <p id={`${id}-also-in-core`} className="form-hint" role="note" data-testid={`${testId}-also-in-core`}>
          {t("settings.backups.files.alsoInCore")}
        </p>
      )}
    </div>
  );
}

/** The BIP39 passphrase ("25th word") of a restored phrase; optional. `revealable` adds a show/hide
 * toggle, hidden again whenever the field mounts. */
export function Bip39Field({
  testId,
  value,
  onChange,
  autoFocus = false,
  hint,
  revealable = false,
}: {
  testId: string;
  value: string;
  onChange: (text: string) => void;
  autoFocus?: boolean;
  hint?: string;
  revealable?: boolean;
}) {
  const t = useT();
  const id = useId();
  const [shown, setShown] = useState(false);
  const visible = revealable && shown;
  const emptied = useEmptied<HTMLInputElement>(value);
  const input = (
    <input
      ref={emptied}
      id={id}
      type={visible ? "text" : "password"}
      autoComplete="off"
      autoCapitalize="off"
      autoCorrect="off"
      spellCheck={false}
      data-testid={testId}
      data-autofocus={autoFocus || undefined}
      value={value}
      aria-label={t("components.phrase.bip39")}
      aria-describedby={hint ? `${id}-hint` : undefined}
      onChange={(e) => onChange(e.target.value)}
    />
  );
  return (
    <div className="form-field">
      <label htmlFor={id}>{t("components.phrase.bip39")}</label>
      {revealable ? (
        <div className="field-reveal">
          {input}
          <button
            type="button"
            className="toolbar-button field-reveal-button"
            data-testid={`${testId}-reveal`}
            aria-controls={id}
            aria-pressed={shown}
            aria-label={t("components.phrase.showBip39")}
            title={t(shown ? "components.phrase.hideBip39" : "components.phrase.showBip39")}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => setShown(!shown)}
          >
            <EyeIcon hidden={!shown} />
          </button>
        </div>
      ) : (
        input
      )}
      {hint && (
        <span id={`${id}-hint`} className="form-hint">
          {hint}
        </span>
      )}
    </div>
  );
}

/** Which wallet a flow is for, when several qualify. */
export function WalletChoiceList({ wallets, testId, onChoose }: { wallets: WalletChoice[]; testId: string; onChoose: (walletId: string) => void }) {
  const t = useT();
  return (
    <div className="choice-list" role="group" aria-label={t("components.phrase.wallets")}>
      {wallets.map((w) => (
        <button key={w.walletId} type="button" className="choice-row" data-testid={testId} onClick={() => onChoose(w.walletId)}>
          <WalletName name={w.name} />
        </button>
      ))}
    </div>
  );
}

/** What the written-down check shows: onboarding's and the backup sheet's models. */
export interface PhraseCheckView {
  verifyChallenge: number[];
  verifiedWords: string[];
  verifiedCount: number;
  verifyChips: VerifyChip[];
  verifyMistake: boolean;
  verifyMistakes: number;
  busy: boolean;
  select(chipId: number): unknown;
}

/** The asked positions as slots, filled as the right chips are picked (IOS-004). */
export function VerifyWords({ check }: { check: PhraseCheckView }) {
  const t = useT();
  return (
    <>
      <ol className="verify-slots" onCopy={noCopy}>
        {check.verifyChallenge.map((position, i) => (
          <li key={position} className="verify-slot" data-testid="verify-slot" data-filled={i < check.verifiedCount}>
            <span className="verify-slot-label">{t("onboarding.verify.word", { number: String(position + 1) })}</span>
            <span className="verify-slot-word">{check.verifiedWords[i] ?? ""}</span>
          </li>
        ))}
      </ol>
      <div className={check.verifyMistake ? "verify-chips verify-chips-mistake" : "verify-chips"} role="group" aria-label={t("onboarding.verify.words")} onCopy={noCopy}>
        {check.verifyChips.map((chip) => (
          <button key={chip.id} type="button" className="verify-chip" data-testid="verify-chip" disabled={chip.used || check.busy} onClick={() => void check.select(chip.id)}>
            {chip.word}
          </button>
        ))}
      </div>
      {/* A new element per wrong chip, so each one is announced. */}
      <p key={check.verifyMistakes} className="form-problem" role="alert" data-testid="verify-mistake">
        {check.verifyMistake ? t("onboarding.verify.mistake") : ""}
      </p>
    </>
  );
}
