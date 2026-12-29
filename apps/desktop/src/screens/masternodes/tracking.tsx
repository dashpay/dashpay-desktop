// Masternodes ▸ My masternodes: Track (MG-10 §1.3), Add keys and Keys you added (§1.4, MG-00 D13
// amended for 1.0: a tracked masternode's voting key is added here too, and then it votes), and
// Stop tracking. A pasted key goes to `mn_attach_key` and is cleared from state when the call ends
// (D9); it is never echoed in an error.

import { useEffect, useId, useState } from "react";
import type { KeyCheckName, ListedMasternode, MasternodeRow } from "../../api/generated/types";
import { isAppError } from "../../api/backend";
import { useBackend, useLockStatus } from "../../api/queries";
import { useCompact } from "../../app/layout";
import { CaptureGuard, ui } from "../../app/ui";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { Leaving, markRemoved, unmarkRemoved, useLeavingRows, type LeavingProps } from "../../components/leavingRows";
import { shortAddress } from "../../governance/model";
import { useT } from "../../i18n";
import {
  addKeyWaitText,
  type AttachedKeyLine,
  attachedLines,
  canAttach,
  isVaultLocked,
  keyErrorText,
  keyResultText,
  keyRoles,
  kindText,
  type KeyRoleView,
  latestRequest,
  MnText,
  mnErrorText,
  rowName,
  trackErrorText,
  untrackKeysText,
} from "../../masternodes/model";
import { useKeysChanged, useMasternodesRefresh } from "../../masternodes/queries";
import { useEmptied } from "../../app/emptiedField";

/** mn-engine's `MAX_MASTERNODE_LABEL`. */
export const MAX_LABEL = 64;

export function SheetFooter({ onCancel, children }: { onCancel: () => void; children?: React.ReactNode }) {
  const t = useT();
  return (
    <footer className="mg-sheet-footer">
      <span />
      <span className="mg-actions ph-footer">
        <DashButton type="button" variant="tintedGray" size="medium" onClick={onCancel}>
          {t("masternodes.myMasternodes.cancel")}
        </DashButton>
        {children}
      </span>
    </footer>
  );
}

export function TrackSheet({ rows, onClose, onTracked }: { rows: MasternodeRow[]; onClose: () => void; onTracked: (proTxHash: string) => void }) {
  const t = useT();
  const compact = useCompact();
  const backend = useBackend();
  const refresh = useMasternodesRefresh();
  const id = useId();
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<ListedMasternode[] | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [label, setLabel] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nameOf = (hash: string) => {
    const r = rows.find((x) => x.proTxHash === hash);
    return r ? rowName(r) : null;
  };
  const [searches] = useState(latestRequest);
  const find = async () => {
    const ticket = searches.start();
    setBusy(true);
    setError(null);
    try {
      const hits = await backend.mnFind(query.trim());
      if (!searches.isCurrent(ticket)) return;
      setFound(hits);
      setPicked(hits.find((h) => !h.tracked)?.proTxHash ?? null);
      if (hits.length === 0) setError(t("masternodes.myMasternodes.track.none"));
    } catch (e) {
      if (!searches.isCurrent(ticket)) return;
      setFound(null);
      setError(trackErrorText(e, null));
    } finally {
      setBusy(false);
    }
  };
  const track = async () => {
    if (!picked) return;
    setBusy(true);
    setError(null);
    try {
      await backend.mnTrack(picked, label.trim() || null);
      await refresh();
      onTracked(picked);
    } catch (e) {
      setError(trackErrorText(e, nameOf(picked)));
      setBusy(false);
    }
  };
  return (
    <Sheet title={t("masternodes.myMasternodes.track.title")} width="medium" testId="mn-track-sheet" onClose={onClose}>
      <form
        className="mg-sheet-body form-stack"
        onSubmit={(e) => {
          e.preventDefault();
          void (found && picked ? track() : find());
        }}
      >
        <label className={`mg-field ${error && !found?.length ? "has-error" : ""}`}>
          {t("masternodes.myMasternodes.track.query")}
          <span className="mg-field-row">
            <input
              className="mono"
              data-testid="mn-track-query"
              value={query}
              autoComplete="off"
              spellCheck={false}
              data-autofocus
              onChange={(e) => {
                searches.drop();
                setQuery(e.target.value);
                setFound(null);
                setPicked(null);
              }}
            />
            {/* A phone has one button: the footer's Find, which becomes Track once a node is found (audit C-33). */}
            {!compact && (
              <DashButton type="button" variant="tintedBlue" size="small" data-testid="mn-track-find" disabled={busy || query.trim() === ""} onClick={() => void find()}>
                {t("masternodes.myMasternodes.track.find")}
              </DashButton>
            )}
          </span>
        </label>
        {found && found.length > 0 && (
          <div className="mg-choices" role="radiogroup" aria-labelledby={`${id}-results-title`} data-testid="mn-track-results">
            <span className="mg-section-title" id={`${id}-results-title`}>
              {t("masternodes.myMasternodes.track.results")}
            </span>
            {found.map((l) => (
              <label key={l.proTxHash} className="mg-choice" data-testid={`mn-track-result-${l.proTxHash}`}>
                <input type="radio" name="mn-track-pick" checked={picked === l.proTxHash} disabled={busy || l.tracked} onChange={() => setPicked(l.proTxHash)} />
                <span className="mg-choice-text">
                  <span>{t("masternodes.myMasternodes.rowSub", { kind: kindText(l.facts.kind), service: l.facts.service ?? t("masternodes.myMasternodes.notInList") })}</span>
                  <span className="mg-muted mg-small">
                    {l.tracked
                      ? t("masternodes.myMasternodes.track.alreadyTracked")
                      : t.rich("masternodes.myMasternodes.track.votingAddress", {
                          address: <span className="verbatim">{shortAddress(l.facts.votingAddress)}</span>,
                        })}
                  </span>
                </span>
              </label>
            ))}
          </div>
        )}
        {found && picked && (
          <label className="mg-field">
            {t("masternodes.myMasternodes.track.label")}
            <input data-testid="mn-track-label" value={label} maxLength={MAX_LABEL} autoComplete="off" onChange={(e) => setLabel(e.target.value)} />
            <span className="mg-field-help">{t("masternodes.myMasternodes.track.labelHelp")}</span>
          </label>
        )}
        <p className="mg-field-error" role="alert" data-testid="mn-track-error">
          {error}
        </p>
        <SheetFooter onCancel={onClose}>
          {compact && !(found && picked) ? (
            <DashButton type="submit" variant="filledBlue" size="medium" data-testid="mn-track-find" disabled={busy || query.trim() === ""}>
              {t("masternodes.myMasternodes.track.find")}
            </DashButton>
          ) : (
            <DashButton type="submit" variant="filledBlue" size="medium" data-testid="mn-track-submit" disabled={busy || !found || !picked}>
              {t("masternodes.myMasternodes.track.submit")}
            </DashButton>
          )}
        </SheetFooter>
      </form>
    </Sheet>
  );
}

/** `onUnlock`: close the sheet and open the app's unlock sheet, which isn't shown over another sheet. */
export function AddKeySheet({ row, onClose, onUnlock, onWithdraw }: { row: MasternodeRow; onClose: () => void; onUnlock: () => void; onWithdraw?: () => void }) {
  const t = useT();
  const backend = useBackend();
  const refresh = useKeysChanged();
  const id = useId();
  const lock = useLockStatus();
  // The offer is made once the attached keys are read, then kept: a refusal re-reads them, and its reason
  // must stay on screen rather than the form going away under it.
  const availableRoles = () => keyRoles(row).filter((view) => !onWithdraw || view.role !== "voting");
  const [roles, setRoles] = useState(availableRoles);
  const [selected, setSelected] = useState(roles.at(0)?.role);
  const offered = roles.find((view) => view.role === selected);
  useEffect(() => {
    if (!selected && row.roles.attached !== null) {
      const available = availableRoles();
      setRoles(available);
      setSelected(available.at(0)?.role);
    }
  }, [row, selected]);
  const writable = lock.isSuccess && canAttach(lock.data.state);
  const [key, setKey] = useState("");
  const keyField = useEmptied<HTMLInputElement>(key);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<{ text: string; unlock: boolean } | null>(null);
  const [result, setResult] = useState<{ check: KeyCheckName; role: KeyRoleView["role"] } | null>(null);
  useEffect(() => {
    if (!writable || !offered) setKey("");
  }, [writable, offered]);
  const add = async (view: KeyRoleView) => {
    if (busy) return;
    if (key.trim() === "") return setError({ text: t("masternodes.myMasternodes.keys.invalid"), unlock: false });
    setBusy(true);
    setError(null);
    const given = key.trim();
    setKey("");
    try {
      const check = await backend.mnAttachKey(row.proTxHash, view.role, given);
      await refresh();
      setResult({ check, role: view.role });
    } catch (e) {
      setError({ text: keyErrorText(e), unlock: isVaultLocked(e) });
      // A key was added meanwhile (another window): read it, so the pane shows it with its Remove.
      if (isAppError(e) && e.code === "masternodes.key_exists") void refresh();
    } finally {
      setBusy(false);
    }
  };
  return (
    <Sheet title={t("masternodes.myMasternodes.keys.title")} width="small" testId="mn-add-key-sheet" onClose={onClose} focusKey={result?.role}>
      {result !== null ? (
        <div className="mg-sheet-body form-stack">
          <p className="mg-notice mg-notice-info" role="status" data-testid="mn-add-key-result">
            {keyResultText(result.check, result.role, row.kind)}
          </p>
          <footer className="mg-sheet-footer">
            <span />
            <DashButton variant="filledBlue" size="medium" data-testid="mn-add-key-done" data-autofocus onClick={onWithdraw ?? onClose}>
              {onWithdraw ? t("masternodes.withdraw.title") : t("masternodes.myMasternodes.keys.done")}
            </DashButton>
          </footer>
        </div>
      ) : writable && offered ? (
        <form
          className="mg-sheet-body form-stack"
          onSubmit={(e) => {
            e.preventDefault();
            void add(offered);
          }}
        >
          <p className="mg-muted mg-small mg-flush">{rowName(row)}</p>
          <div data-testid="mn-add-key-role">
            <div className="segmented" role="group" aria-label={t("masternodes.myMasternodes.keys.role")}>
              {roles.map((view) => (
                <button key={view.role} type="button" className="segment" data-testid={`mn-add-${view.role}`}
                  disabled={busy} aria-pressed={view.role === offered.role} onClick={() => {
                    if (view.role === selected) return;
                    setKey("");
                    setError(null);
                    setSelected(view.role);
                  }}>{view.title}</button>
              ))}
            </div>
            <p className="mg-muted mg-small mg-flush">{offered.help}</p>
          </div>
          <label className={`mg-field ${error ? "has-error" : ""}`}>
            {t("masternodes.myMasternodes.keys.input")}
            <CaptureGuard />
            <input
              ref={keyField}
              className="mono"
              type="password"
              data-testid="mn-add-key-input"
              value={key}
              autoComplete="off"
              spellCheck={false}
              data-autofocus
              aria-invalid={!!error}
              aria-describedby={`${id}-help ${id}-error`}
              disabled={busy}
              onChange={(e) => setKey(e.target.value)}
            />
            <span className="mg-field-help" id={`${id}-help`}>
              {t("masternodes.myMasternodes.keys.inputHelp")}
            </span>
          </label>
          <p className="mg-small mg-notice-row" id={`${id}-error`}>
            <span className="mg-field-error" role="alert" data-testid="mn-add-key-error">
              {error?.text}
            </span>
            {error?.unlock && (
              <DashButton type="button" variant="tintedBlue" size="small" data-testid="mn-add-key-unlock"
                onClick={onUnlock}
              >
                {MnText.unlock}
              </DashButton>
            )}
          </p>
          <SheetFooter onCancel={onClose}>
            <DashButton type="submit" variant="filledBlue" size="medium" data-testid="mn-add-key-submit" disabled={busy}>
              {t("masternodes.myMasternodes.keys.submit")}
            </DashButton>
          </SheetFooter>
        </form>
      ) : (
        <div className="mg-sheet-body form-stack" data-testid="mn-add-key-unlock-first">
          {writable && (
            <p className="mg-small" role="status" data-testid="mn-add-key-wait">
              {addKeyWaitText(row)}
            </p>
          )}
          {lock.isSuccess && !writable && (
            <p className="mg-small mg-notice-row">
              <span>{t("masternodes.myMasternodes.keys.locked")}</span>
              <DashButton variant="tintedBlue" size="small" data-testid="mn-add-key-unlock" data-autofocus onClick={onUnlock}>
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

/** The lists a key, and a masternode, the user removed are marked in, for its row to collapse
 * (components/leavingRows.tsx). */
export const REMOVED_KEYS = "mn-keys";
export const REMOVED_MASTERNODES = "masternodes";
const keyId = (row: MasternodeRow, role: string) => `${row.proTxHash}/${role}`;

/** The pane's "Keys you added" with Remove; "unlock to see" while the vault is locked. */
export function KeysYouAdded({ row }: { row: MasternodeRow }) {
  const t = useT();
  const [removing, setRemoving] = useState<AttachedKeyLine["role"] | null>(null);
  const lines = attachedLines(row);
  // The block while it lists a key, and while the last key the user removed from it collapses: the block,
  // its title too, collapses with it.
  const block = useLeavingRows("mn-keys-block", lines && lines.length > 0 ? [lines] : [], () => "keys", { marks: (ls) => ls.map((l) => [REMOVED_KEYS, keyId(row, l.role)] as const) });
  const removingLine = lines?.find((l) => l.role === removing);
  // The key went (another window, a lock): drop the confirmation rather than reopen it when the role is back.
  useEffect(() => {
    if (removing && !removingLine) setRemoving(null);
  }, [removing, removingLine]);
  if (lines === null)
    return (
      <p className="mg-small mg-muted mg-notice-row" data-testid="mn-keys-added-locked">
        <span>{t("masternodes.myMasternodes.keys.addedLocked")}</span>
        <DashButton variant="tintedBlue" size="small" data-testid="mn-keys-added-unlock" onClick={() => ui.set({ dialog: "unlock" })}>
          {MnText.unlock}
        </DashButton>
      </p>
    );
  return (
    <>
      {block.shown.map(({ row: shownLines, key, leaving }) => (
        <Leaving key={key} leaving={leaving} onGone={() => block.done(key)}>
          {(leave) => <KeyLines row={row} lines={shownLines} leave={leave} onRemove={setRemoving} />}
        </Leaving>
      ))}
      {removingLine && <RemoveKeySheet row={row} line={removingLine} onClose={() => setRemoving(null)} />}
    </>
  );
}

function KeyLines({ row, lines, leave, onRemove }: { row: MasternodeRow; lines: AttachedKeyLine[]; leave: LeavingProps; onRemove: (role: AttachedKeyLine["role"]) => void }) {
  const t = useT();
  const leaving = useLeavingRows(REMOVED_KEYS, lines, (l) => keyId(row, l.role));
  return (
    <div data-testid="mn-keys-added" {...leave}>
      <h3 className="mg-section-title">{t("masternodes.myMasternodes.keys.added")}</h3>
      <ul className="mg-keys-added">
        {leaving.shown.map(({ row: l, key, leaving: going }) => (
          <Leaving key={key} leaving={going} onGone={() => leaving.done(key)}>
            {(leaveRow) => (
              <li data-testid={`mn-key-added-${l.role}`} {...leaveRow}>
                <span>{l.text}</span>
                <DashButton variant="plainRed" size="small" data-testid={`mn-key-remove-${l.role}`} onClick={() => onRemove(l.role)}>
                  {l.remove}
                </DashButton>
              </li>
            )}
          </Leaving>
        ))}
      </ul>
    </div>
  );
}

/** Remove always asks first: the private key is deleted for every wallet on this computer. */
function RemoveKeySheet({ row, line, onClose }: { row: MasternodeRow; line: AttachedKeyLine; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const refresh = useKeysChanged();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const remove = async () => {
    setBusy(true);
    setError(null);
    markRemoved(REMOVED_KEYS, keyId(row, line.role));
    try {
      // Already gone (removed elsewhere): this removal took nothing away.
      if (!(await backend.mnDetachKey(row.proTxHash, line.role))) unmarkRemoved(REMOVED_KEYS, keyId(row, line.role));
      await refresh();
      onClose();
    } catch (e) {
      unmarkRemoved(REMOVED_KEYS, keyId(row, line.role));
      setError(mnErrorText(e));
      setBusy(false);
    }
  };
  return (
    <Sheet title={line.confirmTitle} width="small" testId="mn-remove-key-sheet" onClose={onClose}>
      <div className="mg-sheet-body form-stack">
        <p className="mg-flush">{t("masternodes.myMasternodes.keys.removeText")}</p>
        {error && (
          <p className="mg-field-error" role="alert" data-testid="mn-remove-key-error">
            {error}
          </p>
        )}
        <SheetFooter onCancel={onClose}>
          <DashButton variant="plainRed" size="medium" data-testid="mn-remove-key-confirm" disabled={busy} onClick={() => void remove()}>
            {t("masternodes.myMasternodes.keys.removeConfirm")}
          </DashButton>
        </SheetFooter>
      </div>
    </Sheet>
  );
}

export function UntrackSheet({ row, onClose }: { row: MasternodeRow; onClose: () => void }) {
  const t = useT();
  const backend = useBackend();
  const refresh = useKeysChanged();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const keysLine = untrackKeysText(row);
  const stop = async () => {
    setBusy(true);
    markRemoved(REMOVED_MASTERNODES, row.proTxHash);
    try {
      await backend.mnUntrack(row.proTxHash);
      await refresh();
      onClose();
    } catch (e) {
      unmarkRemoved(REMOVED_MASTERNODES, row.proTxHash);
      setError(mnErrorText(e));
      setBusy(false);
    }
  };
  return (
    <Sheet title={t("masternodes.myMasternodes.untrack.title")} width="small" testId="mn-untrack-sheet" onClose={onClose}>
      <div className="mg-sheet-body form-stack">
        <p className="mg-flush">{t("masternodes.myMasternodes.untrack.text", { name: rowName(row) })}</p>
        {keysLine && (
          <p className="mg-flush" data-testid="mn-untrack-keys">
            {keysLine}
          </p>
        )}
        {error && (
          <p className="mg-field-error" role="alert" data-testid="mn-untrack-error">
            {error}
          </p>
        )}
        <SheetFooter onCancel={onClose}>
          <DashButton variant="plainRed" size="medium" data-testid="mn-untrack-submit" disabled={busy} onClick={() => void stop()}>
            {t("masternodes.myMasternodes.untrack.submit")}
          </DashButton>
        </SheetFooter>
      </div>
    </Sheet>
  );
}
