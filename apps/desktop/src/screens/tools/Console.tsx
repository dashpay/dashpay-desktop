// Tools ▸ Console (QT-145): a line goes to dw-console on the engine, never to a shell (D5). Echo
// and history hold the redacted line (D6); ↑/↓ browse it, Tab completes a command name, Ctrl+L
// clears. A command that needs a grant asks for the passphrase and runs again (D7).

import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import type { WalletSummary } from "../../api/generated/types";
import { useCompact } from "../../app/layout";
import { useClearTextGuard } from "../../app/ui";
import { ActionBar } from "../../components/ActionBar";
import { DashButton } from "../../components/basics";
import { SelectMenu } from "../../components/SelectMenu";
import { walletDisplayName } from "../../format/walletName";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { FONT_SIZES, holdsSecret, type ConsoleModel } from "../../tools/console";
import { useEmptied } from "../../app/emptiedField";

/** The nearest box around `el` that scrolls up and down. */
function scrollingParent(el: HTMLElement): HTMLElement | null {
  for (let a = el.parentElement; a; a = a.parentElement) if (/(auto|scroll)/.test(getComputedStyle(a).overflowY) && a.scrollHeight > a.clientHeight) return a;
  return document.scrollingElement as HTMLElement | null;
}

/** `model` is the page's, one per window wallet: lines, history and font size outlive a tab
 * change (D1, D8). */
export function ConsoleTab({ model, wallets }: { model: ConsoleModel; wallets: WalletSummary[] }) {
  const t = useT();
  useModel(model);
  const [line, setLine] = useState("");
  const lineField = useEmptied<HTMLInputElement>(line);
  const log = useRef<HTMLDivElement>(null);
  const id = useId();
  // The command names once; the wallets whenever the list changes.
  useEffect(() => void model.load(wallets), [model]);
  useEffect(() => model.setWallets(wallets), [model, wallets]);
  const compact = useCompact();
  useEffect(() => {
    const el = log.current;
    if (!el) return;
    if (!compact) return void el.scrollTo({ top: el.scrollHeight });
    // A phone's log is as tall as what it holds and the page scrolls: the newest entry comes into
    // view above the pinned command line, from its start when it is taller than the room.
    const last = el.lastElementChild;
    const bar = el.parentElement?.querySelector(".action-bar");
    const page = scrollingParent(el);
    if (!last || !bar || !page) return;
    const entry = last.getBoundingClientRect();
    const view = page.getBoundingClientRect();
    const by = Math.min(entry.bottom - bar.getBoundingClientRect().top, entry.top - view.top);
    if (by > 0) page.scrollBy({ top: Math.ceil(by) });
  }, [model.entries.length, compact]);

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      // WebKit (the app's WebKitGTK too) takes Enter in an input with a datalist for the
      // suggestions and never submits the form.
      e.preventDefault();
      e.currentTarget.form?.requestSubmit();
    } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      const next = e.key === "ArrowUp" ? model.historyUp() : model.historyDown();
      if (next !== null) {
        e.preventDefault();
        setLine(next);
      }
    } else if (e.key === "Tab" && line.trim() !== "" && !/\s/.test(line.trim())) {
      const found = model.completions(line.trim());
      if (found.length === 1) {
        e.preventDefault();
        setLine(`${found[0]} `);
      }
    } else if (e.ctrlKey || e.metaKey) {
      // dash-qt's shortcuts, as the welcome text says: Ctrl+L clears, Ctrl++ and Ctrl+- resize.
      const key = e.key.toLowerCase();
      if (key === "l") model.clear();
      else if (key === "+" || key === "=") model.setFontSize(model.fontSize + 1);
      else if (key === "-") model.setFontSize(model.fontSize - 1);
      else return;
      e.preventDefault();
    }
  };

  const secret = holdsSecret(line);
  const mask = useClearTextGuard(secret);

  return (
    <div className="tool-stack console" data-testid="tools-console">
      <div className="console-bar">
        {model.showsWalletSelector && (
          <div className="inline-field">
            <span id={`${id}-wallet`}>{t("tools.console.wallet")}</span>
            <SelectMenu
              testId="console-wallet"
              label={t("tools.console.wallet")}
              labelledBy={`${id}-wallet`}
              value={model.walletId ?? ""}
              options={[{ value: "", label: t("tools.console.noWallet"), testId: "console-wallet-none" }, ...model.wallets.map((w) => ({ value: w.walletId, label: walletDisplayName(w) }))]}
              onChange={(v) => model.selectWallet(v || null)}
            />
          </div>
        )}
        <span className="console-font" role="group" aria-label={t("tools.console.fontSize")}>
          <DashButton variant="tintedGray" size="small" data-testid="console-font-smaller" aria-label={t("tools.console.fontSmaller")} disabled={model.fontSize <= FONT_SIZES.min} onClick={() => model.setFontSize(model.fontSize - 1)}>
            <span className="console-font-glyph" aria-hidden="true" data-glyph={t("tools.console.fontSmallerButton")} />
          </DashButton>
          <DashButton variant="tintedGray" size="small" data-testid="console-font-larger" aria-label={t("tools.console.fontLarger")} disabled={model.fontSize >= FONT_SIZES.max} onClick={() => model.setFontSize(model.fontSize + 1)}>
            <span className="console-font-glyph" aria-hidden="true" data-glyph={t("tools.console.fontLargerButton")} />
          </DashButton>
        </span>
        <DashButton variant="tintedGray" size="small" data-testid="console-clear" onClick={() => model.clear()}>
          {t("tools.console.clear")}
        </DashButton>
      </div>
      <div
        ref={log}
        className="console-log card-l1"
        role="log"
        aria-live="polite"
        aria-label={t("tools.console.output")}
        tabIndex={0}
        data-testid="console-log"
        style={{ fontSize: `${model.fontSize}px` }}
      >
        {model.entries.map((entry) => (
          <div key={entry.id} className={`console-entry console-${entry.kind}`} data-testid={`console-entry-${entry.kind}`}>
            {entry.kind === "command" && <span aria-hidden="true">{"> "}</span>}
            {entry.isJson ? <pre className="console-json">{entry.text}</pre> : <span className="console-text">{entry.text}</span>}
          </div>
        ))}
      </div>
      {/* On a phone the command line pins above the keyboard. */}
      <ActionBar className="action-bar-inline">
      <form
        className="console-input"
        onSubmit={(e) => {
          e.preventDefault();
          void model.run(line).then((ran) => ran && setLine(""));
        }}
      >
        <label className="sr-only" htmlFor={id}>
          {t("tools.console.command")}
        </label>
        <input
          ref={lineField}
          id={id}
          data-testid="console-line"
          className={secret ? `mono ${mask}` : "mono"}
          value={line}
          autoComplete="off"
          autoCapitalize="off"
          autoCorrect="off"
          enterKeyHint="send"
          spellCheck={false}
          list={`${id}-commands`}
          aria-invalid={!!model.error}
          aria-describedby={model.error ? `${id}-error` : undefined}
          onChange={(e) => setLine(e.target.value)}
          onKeyDown={onKeyDown}
        />
        <datalist id={`${id}-commands`}>
          {model.completions("").map((n) => (
            <option key={n} value={n} />
          ))}
        </datalist>
        <DashButton type="submit" variant="filledBlue" size="small" data-testid="console-run" disabled={model.running || line.trim() === ""}>
          {model.running ? t("tools.console.running") : t("tools.console.run")}
        </DashButton>
      </form>
      </ActionBar>
      {model.error && (
        <p id={`${id}-error`} className="form-problem" role="alert" data-testid="console-error">
          {model.error}
        </p>
      )}
    </div>
  );
}
