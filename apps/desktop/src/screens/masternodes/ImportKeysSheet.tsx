// Masternodes ▸ My masternodes ▸ Import keys: the owner, voting and payout keys of many masternodes at
// once, pasted one a line or read from a file by the app itself (`mn_import_keys_file`, whose text never
// reaches this window). Each key goes to the masternode its line names or the wallet finds, which is
// tracked first. What was pasted is cleared from state when the call ends, and no result repeats a key.

import { useEffect, useId, useRef, useState } from "react";
import type { KeyImportLine } from "../../api/generated/types";
import { hasCode } from "../../api/backend";
import { useBackend, useLockStatus } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { useT } from "../../i18n";
import { importSummary, keyLines, MAX_KEYS } from "../../masternodes/keyImport";
import { keepLines } from "../../masternodes/keyLines";
import { canAttach, isVaultLocked, MnText, mnErrorText } from "../../masternodes/model";
import { useKeysChanged } from "../../masternodes/queries";
import { SheetFooter } from "./tracking";
import { CaptureGuard } from "../../app/ui";
import { useEmptied } from "../../app/emptiedField";

const P = "masternodes.myMasternodes.importKeys";

interface Props {
  onClose: () => void;
  /** Close the sheet and open the app's unlock sheet, which isn't shown over another sheet. */
  onUnlock: () => void;
  /** Show a masternode the import added a key for. */
  onShow: (proTxHash: string) => void;
  /** Open Withdraw all rewards. */
  onWithdraw: () => void;
}

export function ImportKeysSheet({ onClose, onUnlock, onShow, onWithdraw }: Props) {
  const t = useT();
  const backend = useBackend();
  const refresh = useKeysChanged();
  const id = useId();
  const lock = useLockStatus();
  const writable = lock.isSuccess && canAttach(lock.data.state);
  const [text, setText] = useState("");
  const box = useRef<HTMLTextAreaElement>(null);
  const field = useEmptied<HTMLTextAreaElement>(text, box);
  const [unlisted, setUnlisted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ text: string; unlock: boolean } | null>(null);
  const [rows, setRows] = useState<KeyImportLine[] | null>(null);
  useEffect(() => {
    if (!writable) setText("");
  }, [writable]);
  useEffect(() => (box.current ? keepLines(box.current) : undefined), [writable]);
  const count = keyLines(text);
  const run = async (read: () => Promise<KeyImportLine[] | null>, refused: string) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const imported = await read();
      if (imported === null) return;
      await refresh();
      setRows(imported);
    } catch (e) {
      setError({ text: hasCode(e, "invalid_argument") ? refused : mnErrorText(e), unlock: isVaultLocked(e) });
    } finally {
      setBusy(false);
    }
  };
  const paste = () => {
    if (count === 0) return setError({ text: t(`${P}.empty`), unlock: false });
    if (count > MAX_KEYS) return setError({ text: t(`${P}.tooMany`), unlock: false });
    const given = text;
    setText("");
    void run(() => backend.mnImportKeys(given, unlisted), t(`${P}.pasteRefused`));
  };
  if (rows) {
    const summary = importSummary(rows);
    const { first } = summary;
    return (
      <Sheet title={t(`${P}.title`)} width="medium" testId="mn-import-keys-sheet" onClose={onClose} focusKey="result">
        <div className="mg-sheet-body form-stack">
          <p className="mg-notice mg-notice-info" role="status" data-testid="mn-import-result">
            {summary.added > 0 ? t(`${P}.added`, { count: summary.added }) : t(`${P}.nothing`)}
            {summary.already > 0 && ` ${t(`${P}.already`, { count: summary.already })}`}
          </p>
          {summary.problems.length > 0 && (
            <div data-testid="mn-import-problems">
              <h3 className="mg-section-title">{t(`${P}.problems`)}</h3>
              <ul className="mg-import-problems">
                {summary.problems.map((line) => (
                  <li key={line}>{line}</li>
                ))}
              </ul>
            </div>
          )}
          <footer className="mg-sheet-footer">
            <span />
            <span className="mg-actions ph-footer">
              <DashButton variant={summary.canWithdraw ? "tintedGray" : "filledBlue"} size="medium" data-testid="mn-import-done" data-autofocus={!summary.canWithdraw || undefined}
                onClick={() => {
                  if (first) onShow(first);
                  onClose();
                }}>
                {t(`${P}.done`)}
              </DashButton>
              {summary.canWithdraw && (
                <DashButton variant="filledBlue" size="medium" data-testid="mn-import-withdraw" data-autofocus onClick={onWithdraw}>
                  {t(`${P}.withdraw`)}
                </DashButton>
              )}
            </span>
          </footer>
        </div>
      </Sheet>
    );
  }
  return (
    <Sheet title={t(`${P}.title`)} width="medium" testId="mn-import-keys-sheet" onClose={onClose} closable={!busy}>
      {writable ? (
        <form
          className="mg-sheet-body form-stack"
          onSubmit={(e) => {
            e.preventDefault();
            paste();
          }}
        >
          <p className="mg-muted mg-small mg-flush">{t(`${P}.intro`)}</p>
          <div className={`form-field ${error ? "has-error" : ""}`}>
            <CaptureGuard />
            <span className="mg-secret-head">
              <label htmlFor={`${id}-keys`}>{t(`${P}.input`)}</label>
              <span className="mg-secret-count" id={`${id}-count`} role="status" data-testid="mn-import-keys-count">
                {count > 0 && t(`${P}.count`, { count })}
              </span>
            </span>
            <textarea
              ref={field}
              id={`${id}-keys`}
              className="settings-textarea mg-secret-lines"
              rows={6}
              data-testid="mn-import-keys-input"
              value={text}
              autoComplete="off"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              data-autofocus
              aria-invalid={!!error}
              aria-describedby={`${id}-count ${id}-help ${id}-error`}
              disabled={busy}
              onChange={(e) => {
                setText(e.target.value);
                setError(null);
              }}
            />
            <span className="mg-field-help" id={`${id}-help`}>
              {t(`${P}.inputHelp`)}
            </span>
          </div>
          <span className="mg-actions">
            <DashButton type="button" variant="tintedBlue" size="small" data-testid="mn-import-keys-file" disabled={busy} onClick={() => void run(() => backend.mnImportKeysFile(unlisted), t(`${P}.refused`))}>
              {t(`${P}.file`)}
            </DashButton>
          </span>
          <label className="mg-check mg-small">
            <input type="checkbox" data-testid="mn-import-keys-unlisted" checked={unlisted} disabled={busy} aria-describedby={`${id}-unlisted`} onChange={(e) => setUnlisted(e.target.checked)} />
            <span>
              {t(`${P}.unlisted`)}
              <span className="mg-field-help" id={`${id}-unlisted`}>
                {t(`${P}.unlistedHelp`)}
              </span>
            </span>
          </label>
          <p className="mg-small mg-notice-row" id={`${id}-error`}>
            <span className="mg-field-error" role="alert" data-testid="mn-import-keys-error">
              {error?.text}
            </span>
            {busy && <span role="status">{t(`${P}.busy`)}</span>}
            {error?.unlock && (
              <DashButton type="button" variant="tintedBlue" size="small" data-testid="mn-import-keys-unlock" onClick={onUnlock}>
                {MnText.unlock}
              </DashButton>
            )}
          </p>
          <SheetFooter onCancel={onClose}>
            <DashButton type="submit" variant="filledBlue" size="medium" data-testid="mn-import-keys-submit" disabled={busy || count === 0}>
              {t(`${P}.submit`)}
            </DashButton>
          </SheetFooter>
        </form>
      ) : (
        <div className="mg-sheet-body form-stack" data-testid="mn-import-keys-locked">
          {lock.isSuccess && (
            <p className="mg-small mg-notice-row">
              <span>{t(`${P}.locked`)}</span>
              <DashButton variant="tintedBlue" size="small" data-testid="mn-import-keys-unlock" data-autofocus onClick={onUnlock}>
                {MnText.unlock}
              </DashButton>
            </p>
          )}
          <SheetFooter onCancel={onClose} />
        </div>
      )}
    </Sheet>
  );
}
