// The username vote sheet (§4.25.4 for names, MG-11 D10–D15): one choice (a contender, Abstain or
// Lock) for the checked masternodes, a governance grant from the passphrase (MG-05), then
// `governance_vote_name`; the result lists each masternode's vote, an `unconfirmed` one as not
// confirmed until Check again re-reads Platform and finds its choice there (MG-07 D7).

import { summaryMark } from "../../components/stepSummary";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { errorMessage } from "../../api/errorText";
import type { ContestedName, ContestedNames, NameChoice, NameVoteCast, NetworkInfo, WalletSummary } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { useDisplay } from "../../format/display";
import { selectionNote, shortHash } from "../../governance/model";
import {
  choiceKey,
  choiceOptions,
  compactVoteButtonText,
  defaultVoters,
  endsText,
  isClosed,
  lastVoteNotice,
  nameErrorText,
  NameText,
  nameVoterRows,
  nameVoteResult,
  pickedVoters,
  sameChoice,
} from "../../governance/names";
import { timeOfDay } from "../../format/tx";
import { failureText } from "../pay/model";
import { t as tr, useT } from "../../i18n";
import { useNodeNames } from "../../masternodes/queries";
import { StatusChip, useNowSecs } from "./common";
import { CredentialField, CredentialFoot, useCredential } from "./credential";

/** What each choice does, under its title. */
const stillText = (at: Date) => tr("masternodes.names.result.still", { time: timeOfDay(at) });

/** What the result shows once the votes went out. */
interface NameVoteDone {
  casts: NameVoteCast[];
  choice: NameChoice;
}

export function NameVoteSheet({
  contest,
  names,
  wallet,
  network,
  onClose,
  reread,
}: {
  contest: ContestedName;
  names: ContestedNames;
  wallet: WalletSummary;
  network: NetworkInfo;
  onClose: () => void;
  /** Re-reads the contests (the tab's query): after a vote, and for Check again. */
  reread: () => Promise<ContestedNames | undefined>;
}) {
  const t = useT();
  const [result, setResult] = useState<NameVoteDone | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <Sheet title={<span className="verbatim">{t("masternodes.names.sheet.title", { label: contest.label })}</span>} width="medium" testId="name-vote-sheet" closable={!busy} onClose={onClose} focusKey={result ? "result" : "form"}>
      {result ? (
        <NameVoteResult {...result} contest={contest} names={names} walletId={wallet.walletId} reread={reread} onDone={onClose} />
      ) : (
        <NameVoteForm
          contest={contest}
          names={names}
          wallet={wallet}
          network={network}
          busy={busy}
          setBusy={setBusy}
          onCancel={onClose}
          // A failed read here shows on the tab (D25); the result waits for Check again.
          onResult={(r) => {
            void reread().catch(() => undefined);
            setResult(r);
          }}
          onRefused={() => void reread().catch(() => undefined)}
        />
      )}
    </Sheet>
  );
}

function NameVoteForm({
  contest,
  names,
  wallet,
  network,
  busy,
  setBusy,
  onCancel,
  onResult,
  onRefused,
}: {
  contest: ContestedName;
  names: ContestedNames;
  wallet: WalletSummary;
  network: NetworkInfo;
  busy: boolean;
  setBusy: (b: boolean) => void;
  onCancel: () => void;
  onResult: (r: NameVoteDone) => void;
  onRefused: () => void;
}) {
  const t = useT();
  const b = useBackend();
  const shown = useDisplay(network);
  const choicesTitle = useId();
  const nodeNames = useNodeNames(wallet.walletId);
  const now = useNowSecs();
  const { label } = contest;
  const allowed = names.votesAllowed;
  // No choice is preset: the present one would only be refused as `already_voted` (D10).
  const [choice, setChoice] = useState<NameChoice | null>(null);
  const [checked, setChecked] = useState<ReadonlySet<string>>(() => defaultVoters(names.voters, label, allowed));
  const rows = useMemo(() => nameVoterRows(names.voters, contest, choice, allowed, nodeNames), [names.voters, contest, choice, allowed, nodeNames, t.language]);
  const picked = pickedVoters(rows, checked);
  const last = lastVoteNotice(picked);
  // The sheet keeps its read, but not past the end: Vote goes off when the contest ends under it,
  // at the end itself rather than at the next 30 s tick (MG-11 review n1).
  const [woke, wake] = useState(0);
  useEffect(() => {
    const ms = contest.endsAt * 1000 - Date.now();
    if (ms <= 0) return;
    const t = setTimeout(() => wake((n) => n + 1), Math.min(ms, 2 ** 31 - 1));
    return () => clearTimeout(t);
  }, [contest.endsAt, woke]);
  const closed = isClosed(contest, Math.max(now, Math.floor(Date.now() / 1000)));
  const credential = useCredential(wallet.walletId, t("masternodes.names.sheet.passphrase"), null);
  const toggle = (hash: string) =>
    setChecked((s) => {
      const next = new Set(s);
      if (!next.delete(hash)) next.add(hash);
      return next;
    });

  // `busy` is state, so it changes only at the next render: two clicks in one task would both pass
  // it. The ref changes at once (MG-11 review m3).
  const sending = useRef(false);
  const vote = async () => {
    if (sending.current || busy || choice === null || picked.length === 0 || !credential.ready) return;
    if (isClosed(contest, Math.floor(Date.now() / 1000))) {
      wake((n) => n + 1);
      return;
    }
    sending.current = true;
    setBusy(true);
    try {
      const grant = await credential.authorize({ kind: "governance" });
      if (!grant) return;
      const casts = await b.governanceVoteName(
        wallet.walletId,
        label,
        choice,
        picked.map((r) => r.proTxHash),
        grant.id,
      );
      onResult({ casts, choice });
    } catch (e) {
      credential.setError(nameErrorText(e) ?? { read: () => failureText(e, shown.chain, shown.amountUnit) });
      // A closed contest or a contender gone: the list re-reads under the sheet.
      onRefused();
    } finally {
      sending.current = false;
      setBusy(false);
    }
  };

  return (
    <form
      className="mg-sheet-body form-stack"
      {...summaryMark(choice === null ? "" : compactVoteButtonText(choice, contest), t("components.pinStep.tail.vote", { what: contest.label }))}
      onSubmit={(e) => {
        e.preventDefault();
        void vote();
      }}
    >
      <p className="mg-muted mg-small mg-flush">{endsText(contest, now)}</p>
      <div className="mg-choices" role="group" aria-labelledby={choicesTitle} data-testid="name-vote-choices">
        <span id={choicesTitle} className="mg-section-title">
          {t("masternodes.names.sheet.yourVote")}
        </span>
        {choiceOptions(contest).map((o) => {
          const key = choiceKey(o.choice);
          return (
            <label key={key} className="mg-choice" data-testid={`name-choice-${key}`}>
              <input type="radio" name="name-choice" value={key} checked={sameChoice(choice, o.choice)} disabled={busy} onChange={() => setChoice(o.choice)} />
              <span className="mg-choice-text">
                <span className={o.identity && !o.named ? "mg-identity mono" : "mg-identity verbatim"} title={o.identity ?? undefined}>
                  {o.title}
                </span>
                <span className="mg-muted mg-small">{t("masternodes.names.sheet.choiceLine", { note: t(`masternodes.names.sheet.choiceNote.${o.choice.kind}`), count: o.votes })}</span>
              </span>
            </label>
          );
        })}
      </div>
      {!contest.contendersComplete && <p className="mg-muted mg-small mg-flush">{NameText.partial}</p>}
      <ul className="mg-nodes mg-nodes-names card-l1" aria-label={t("masternodes.names.sheet.voteWith")} data-testid="name-vote-nodes">
        <li className="mg-node mg-node-head" aria-hidden="true">
          <span />
          <span>{t("masternodes.names.sheet.voteWith")}</span>
          <span className="mg-node-weight">{t("masternodes.names.sheet.weight")}</span>
          <span className="mg-node-result">{t("masternodes.names.sheet.itsVoteNow")}</span>
        </li>
        {rows.map((r) => (
          <li key={r.proTxHash} className="mg-node" aria-disabled={r.eligible ? undefined : true} data-testid={`name-vote-node-${shortHash(r.proTxHash)}`}>
            <input
              type="checkbox"
              id={`name-vote-${r.proTxHash}`}
              checked={r.eligible && checked.has(r.proTxHash)}
              disabled={!r.eligible || busy}
              aria-describedby={`name-vote-${r.proTxHash}-sub`}
              onChange={() => toggle(r.proTxHash)}
            />
            <label htmlFor={`name-vote-${r.proTxHash}`}>
              <span className="mg-node-name">{r.name}</span>
              <span className="mg-node-sub" id={`name-vote-${r.proTxHash}-sub`}>
                {r.sub}
              </span>
            </label>
            <span className={`mg-node-weight ${r.eligible ? "" : "mg-muted"}`}>{r.weight}</span>
            <span className="mg-node-result mg-muted">{r.present}</span>
          </li>
        ))}
      </ul>
      {picked.length > 1 && (
        <p className="mg-notice mg-notice-warning" data-testid="name-vote-privacy">
          {NameText.privacy}
        </p>
      )}
      {closed && (
        <p className="mg-notice mg-notice-warning" data-testid="name-vote-closed">
          {NameText.endedSentence}
        </p>
      )}
      {/* Live regions stay mounted, so a screen reader hears the text that arrives in them. */}
      <span className="sr-only" role="status">
        {closed ? NameText.endedSentence : ""}
      </span>
      {last && (
        <p className="mg-notice mg-notice-warning" data-testid="name-vote-last">
          {last}
        </p>
      )}
      <CredentialFoot c={credential}>
        <div className="mg-spread mg-vote-bottom">
          <p className="mg-muted mg-small mg-flush mg-vote-note">{NameText.limitNote(allowed)}</p>
          <CredentialField c={credential} busy={busy} testId="name-vote" className="mg-vote-credential" />
        </div>
        <footer className="mg-sheet-footer">
          <span className="mg-sheet-footer-note" data-testid="name-vote-selection">
            {selectionNote(picked)}
          </span>
          <span className="mg-actions ph-footer">
            <DashButton variant="tintedGray" size="medium" data-testid="name-vote-cancel" disabled={busy} onClick={onCancel}>
              {t("masternodes.names.sheet.cancel")}
            </DashButton>
            <DashButton type="submit" variant="filledBlue" size="medium" data-testid="name-vote-send" disabled={busy || closed || choice === null || picked.length === 0 || !credential.ready}>
              <span className="mg-vote-send-label">{busy ? t("masternodes.names.sheet.voting") : compactVoteButtonText(choice, contest)}</span>
            </DashButton>
          </span>
        </footer>
      </CredentialFoot>
    </form>
  );
}

function NameVoteResult({
  casts,
  choice,
  contest,
  names,
  walletId,
  reread,
  onDone,
}: NameVoteDone & {
  contest: ContestedName;
  names: ContestedNames;
  walletId: string;
  reread: () => Promise<ContestedNames | undefined>;
  onDone: () => void;
}) {
  const t = useT();
  // Only an explicit re-read can turn an `unconfirmed` vote into a counted one (D14).
  const [after, setAfter] = useState<ContestedNames | undefined>(undefined);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  /** When a Check again read fine but still didn't find the vote (MG-11 review n2). */
  const [stillAt, setStillAt] = useState<Date | null>(null);
  const done = useRef<HTMLButtonElement>(null);
  const nodeNames = useNodeNames(walletId);
  const view = nameVoteResult(casts, names.voters, contest, choice, after, nodeNames);
  const check = async () => {
    if (checking) return;
    setChecking(true);
    setCheckError(null);
    setStillAt(null);
    try {
      const read = (await reread()) ?? after;
      setAfter(read);
      // Check again leaves once nothing is unconfirmed: focus goes to Done, not the page.
      if (!nameVoteResult(casts, names.voters, contest, choice, read).unconfirmed) done.current?.focus();
      else setStillAt(new Date());
    } catch (e) {
      setCheckError(nameErrorText(e) ?? errorMessage(e));
    } finally {
      setChecking(false);
    }
  };
  return (
    <div className="mg-sheet-body form-stack" data-testid="name-vote-result">
      <div className="tx-detail-summary">
        <h3 className="tx-detail-title mg-flush" aria-live="polite" data-testid="name-vote-result-title">
          {view.title}
        </h3>
        <span className="tx-detail-date">{view.line}</span>
      </div>
      <ul className="mg-nodes card-l1">
        {view.rows.map((r) => (
          <li key={r.proTxHash} className="mg-node mg-node-result-row" data-testid={`name-vote-result-${shortHash(r.proTxHash)}`}>
            <span>
              <span className="mg-node-name">{r.name}</span>
              <span className="mg-node-sub">{r.sub}</span>
            </span>
            <StatusChip chip={r.chip} />
          </li>
        ))}
      </ul>
      {checkError && (
        <p className="mg-notice mg-notice-warning" data-testid="name-vote-check-error">
          {t("masternodes.names.result.checkFailed", { reason: checkError })}
        </p>
      )}
      {stillAt && (
        <p className="mg-muted mg-small mg-flush" data-testid="name-vote-check-note">
          {stillText(stillAt)}
        </p>
      )}
      <span className="sr-only" role="status">
        {checkError ? t("masternodes.names.result.checkFailed", { reason: checkError }) : stillAt ? stillText(stillAt) : ""}
      </span>
      <footer className="mg-sheet-footer">
        <span />
        <span className="mg-actions ph-footer">
          {view.unconfirmed && (
            <DashButton variant="tintedGray" size="medium" data-testid="name-vote-check" aria-disabled={checking || undefined} onClick={() => void check()}>
              {checking ? t("masternodes.names.result.checking") : t("masternodes.names.result.checkAgain")}
            </DashButton>
          )}
          <DashButton ref={done} variant="filledBlue" size="medium" data-testid="name-vote-done" data-autofocus onClick={onDone}>
            {t("masternodes.names.result.done")}
          </DashButton>
        </span>
      </footer>
    </div>
  );
}
