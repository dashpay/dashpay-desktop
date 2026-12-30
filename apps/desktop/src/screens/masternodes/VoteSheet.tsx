// The vote sheet (§4.25.4, D4, D11–D13): one outcome for the checked masternodes whose voting key
// is in this wallet, a governance grant from the passphrase (MG-05), then `governance_vote`; the
// result lists each masternode's cast, a refusal in the engine's words as a sentence.

import { summaryMark } from "../../components/stepSummary";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { NetworkInfo, ProposalRow, VoteCast, VoteOutcomeName, VotingMasternode, WalletSummary } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { useCompact } from "../../app/layout";
import { AmountText, DashButton, drawsGlyph } from "../../components/basics";
import { LoadingState } from "../../components/history";
import { Sheet } from "../../components/sheet";
import { chainOf, useDisplay } from "../../format/display";
import {
  GovText,
  governanceErrorText,
  outcomeText,
  paymentsSuffix,
  presetOutcome,
  selectionNote,
  shortHash,
  statusChip,
  voteResult,
  voteRows,
  votesView,
  type NodeNames,
} from "../../governance/model";
import { useGovernanceInfo, useGovernanceRefresh, useVotingMasternodes } from "../../governance/queries";
import { useT } from "../../i18n";
import { useNodeNames } from "../../masternodes/queries";
import { failureText } from "../pay/model";
import { StatusChip, useNowSecs } from "./common";
import { CredentialField, CredentialFoot, useCredential } from "./credential";

const OUTCOMES: VoteOutcomeName[] = ["yes", "no", "abstain"];

/** What the result view shows once the votes went out. */
interface VoteDone {
  casts: VoteCast[];
  nodes: VotingMasternode[];
  outcome: VoteOutcomeName;
}

export function VoteSheet({ row, wallet, network, onClose }: { row: ProposalRow; wallet: WalletSummary; network: NetworkInfo; onClose: () => void }) {
  const t = useT();
  // A phone names the proposal alone: the sheet's buttons say it is a vote (audit C-28).
  const compact = useCompact();
  const nodes = useVotingMasternodes(wallet.walletId, row.hash);
  const names = useNodeNames(wallet.walletId);
  const [result, setResult] = useState<VoteDone | null>(null);
  const [busy, setBusy] = useState(false);
  return (
    <Sheet title={compact ? <span className="verbatim">{row.name}</span> : t("masternodes.governance.vote.title", { name: row.name })} width="medium" testId="vote-sheet" closable={!busy} onClose={onClose} focusKey={result ? "result" : nodes.data ? "form" : "loading"}>
      {result ? (
        <VoteResult {...result} names={names} onDone={onClose} />
      ) : nodes.data ? (
        // A failed re-read (after a vote elsewhere) keeps the form on the last rows.
        <VoteForm row={row} wallet={wallet} network={network} nodes={nodes.data} busy={busy} setBusy={setBusy} onCancel={onClose} onResult={setResult} />
      ) : nodes.isError ? (
        <p className="form-problem" role="alert" data-testid="vote-sheet-load-error">
          {governanceErrorText(nodes.error) ?? failureText(nodes.error, chainOf(network))}
        </p>
      ) : (
        <LoadingState testId="vote-sheet-loading" text={t("masternodes.governance.pane.reading")} />
      )}
    </Sheet>
  );
}

function VoteForm({
  row,
  wallet,
  network,
  nodes,
  busy,
  setBusy,
  onCancel,
  onResult,
}: {
  row: ProposalRow;
  wallet: WalletSummary;
  network: NetworkInfo;
  nodes: VotingMasternode[];
  busy: boolean;
  setBusy: (b: boolean) => void;
  onCancel: () => void;
  onResult: (r: VoteDone) => void;
}) {
  const t = useT();
  const compact = useCompact();
  const b = useBackend();
  const shown = useDisplay(network);
  const now = useNowSecs();
  const info = useGovernanceInfo();
  const refresh = useGovernanceRefresh();
  const names = useNodeNames(wallet.walletId);
  const rows = useMemo(() => voteRows(nodes, now, undefined, names), [nodes, now, names, t.language]);
  const [outcome, setOutcome] = useState<VoteOutcomeName | null>(() => presetOutcome(nodes));
  const [checked, setChecked] = useState<ReadonlySet<string>>(() => new Set(rows.filter((r) => r.eligible).map((r) => r.proTxHash)));
  const credential = useCredential(wallet.walletId, t("masternodes.governance.vote.ask"), null);
  const picked = rows.filter((r) => r.eligible && checked.has(r.proTxHash));
  const toggle = (hash: string) =>
    setChecked((s) => {
      const next = new Set(s);
      if (!next.delete(hash)) next.add(hash);
      return next;
    });
  const threshold = info.data?.passingThreshold;
  // A phone's title is the proposal's name on one line: where it is cut, the name is read in full
  // above the ask (names run to 40 characters, and two can differ only at their end).
  const form = useRef<HTMLFormElement>(null);
  const [titleCut, setTitleCut] = useState(false);
  useLayoutEffect(() => {
    const title = form.current?.closest(".sheet")?.querySelector<HTMLElement>(".sheet-title");
    if (!compact || !title || typeof ResizeObserver === "undefined") return;
    const check = () => setTitleCut(title.scrollWidth > title.clientWidth + 0.5);
    check();
    const watch = new ResizeObserver(check);
    watch.observe(title);
    return () => watch.disconnect();
  }, [compact]);

  // `busy` is state, so it changes only at the next render: two clicks in one task would both pass
  // it. The ref changes at once (MG-11 review m3).
  const sending = useRef(false);
  const vote = async () => {
    if (sending.current || busy || outcome === null || picked.length === 0 || !credential.ready) return;
    sending.current = true;
    setBusy(true);
    try {
      const grant = await credential.authorize({ kind: "governance" });
      if (!grant) return;
      const casts = await b.governanceVote(
        wallet.walletId,
        row.hash,
        outcome,
        picked.map((r) => r.proTxHash),
        grant.id,
      );
      void refresh();
      onResult({ casts, nodes, outcome });
    } catch (e) {
      credential.setError(governanceErrorText(e) ?? { read: () => failureText(e, shown.chain, shown.amountUnit) });
    } finally {
      sending.current = false;
      setBusy(false);
    }
  };

  return (
    <form
      ref={form}
      className="mg-sheet-body form-stack"
      {...summaryMark(outcome ? t(`components.pinStep.vote.${outcome}`) : "", t("components.pinStep.tail.vote", { what: row.name }))}
      onSubmit={(e) => {
        e.preventDefault();
        void vote();
      }}
    >
      {compact ? (
        <div className="mg-vote-head">
          {titleCut && (
            <p className="mg-vote-name verbatim" data-testid="vote-name">
              {row.name}
            </p>
          )}
          {/* What the proposal asks, exactly (a review states its figures every duff), then its standing, on one line where both fit. */}
          <p className="mg-muted mg-small mg-flush mg-vote-amount">
            {t.rich("masternodes.governance.vote.amountLine", {
              amount: <AmountText text={shown.exact(row.paymentAmount)} unitName={shown.name} glyph={drawsGlyph(shown.name)} />,
              payments: paymentsSuffix(row.paymentsRequested),
            })}
          </p>
          <p className="mg-muted mg-small mg-flush mg-vote-summary">
            {t.rich("masternodes.governance.vote.standing", {
              chip: <StatusChip chip={statusChip(row.status, row.closeCall)} />,
              votes: threshold !== undefined ? votesView(row.tally, threshold).head : "",
            })}
          </p>
        </div>
      ) : (
        <p className="mg-muted mg-small mg-flush">
          {t.rich("masternodes.governance.vote.summary", {
            amount: <AmountText text={shown.exact(row.paymentAmount)} unitName={shown.name} glyph={drawsGlyph(shown.name)} />,
            payments: paymentsSuffix(row.paymentsRequested),
            chip: <StatusChip chip={statusChip(row.status, row.closeCall)} />,
            votes: threshold !== undefined ? votesView(row.tally, threshold).head : "",
          })}
        </p>
      )}
      <OutcomePicker outcome={outcome} disabled={busy} onChange={setOutcome} />
      <ul className="mg-nodes card-l1" aria-label={t("masternodes.governance.vote.with")} data-testid="vote-nodes">
        <li className="mg-node mg-node-head" aria-hidden="true">
          <span />
          <span>{t("masternodes.governance.vote.with")}</span>
          <span className="mg-node-weight">{t("masternodes.governance.vote.weight")}</span>
          <span className="mg-node-result">{t("masternodes.governance.vote.lastSeen")}</span>
        </li>
        {rows.map((r) => (
          <li key={r.proTxHash} className="mg-node" aria-disabled={r.eligible ? undefined : true} data-testid={`vote-node-${shortHash(r.proTxHash)}`}>
            <input
              type="checkbox"
              id={`vote-${r.proTxHash}`}
              checked={r.eligible && checked.has(r.proTxHash)}
              disabled={!r.eligible || busy}
              aria-describedby={`vote-${r.proTxHash}-sub`}
              onChange={() => toggle(r.proTxHash)}
            />
            <label htmlFor={`vote-${r.proTxHash}`}>
              <span className="mg-node-name">{r.name}</span>
              <span className="mg-node-sub" id={`vote-${r.proTxHash}-sub`}>
                {r.sub}
              </span>
            </label>
            <span className={`mg-node-weight ${r.eligible ? "" : "mg-muted"}`}>{r.weight}</span>
            <span className="mg-node-result mg-muted">{r.lastSeen}</span>
          </li>
        ))}
      </ul>
      {picked.length > 1 && (
        <p className="mg-notice mg-notice-warning" data-testid="vote-privacy">
          {GovText.privacy}
        </p>
      )}
      <CredentialFoot c={credential}>
        <div className="mg-spread mg-vote-bottom">
          <p className="mg-muted mg-small mg-flush mg-vote-note">{GovText.voteNote}</p>
          <CredentialField c={credential} busy={busy} testId="vote" className="mg-vote-credential" />
        </div>
        <footer className="mg-sheet-footer">
          <span className="mg-sheet-footer-note" data-testid="vote-selection">
            {selectionNote(picked)}
          </span>
          <span className="mg-actions ph-footer">
            <DashButton variant="tintedGray" size="medium" data-testid="vote-cancel" disabled={busy} onClick={onCancel}>
              {t("common.cancel")}
            </DashButton>
            <DashButton
              type="submit"
              variant="filledBlue"
              size="medium"
              data-testid="vote-send"
              disabled={busy || outcome === null || picked.length === 0 || !credential.ready}
            >
              {busy
                ? t("masternodes.governance.vote.voting")
                : outcome
                  ? t("masternodes.governance.vote.voteFor", { outcome: outcomeText(outcome) })
                  : t("masternodes.governance.pane.vote")}
            </DashButton>
          </span>
        </footer>
      </CredentialFoot>
    </form>
  );
}

const ARROW_STEP: Record<string, number> = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 };

/** §4.25.4's segmented Yes · No · Abstain as a radiogroup (MG-00): one tab stop on the chosen
 *  outcome (the first when none is), the arrow keys move and choose. */
function OutcomePicker({ outcome, disabled, onChange }: { outcome: VoteOutcomeName | null; disabled: boolean; onChange: (o: VoteOutcomeName) => void }) {
  const t = useT();
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const tabStop = outcome === null ? 0 : OUTCOMES.indexOf(outcome);
  return (
    <div className="segmented mg-outcomes" role="radiogroup" aria-label={t("masternodes.governance.vote.yourVote")} data-testid="vote-outcome">
      {OUTCOMES.map((o, i) => (
        <button
          key={o}
          ref={(el) => {
            refs.current[i] = el;
          }}
          type="button"
          className="segment"
          role="radio"
          aria-checked={outcome === o}
          tabIndex={i === tabStop ? 0 : -1}
          data-testid={`vote-outcome-${o}`}
          disabled={disabled}
          onClick={() => onChange(o)}
          onKeyDown={(e) => {
            const by = ARROW_STEP[e.key];
            if (!by) return;
            e.preventDefault();
            const to = (i + by + OUTCOMES.length) % OUTCOMES.length;
            onChange(OUTCOMES[to]);
            refs.current[to]?.focus();
          }}
        >
          {outcomeText(o)}
        </button>
      ))}
    </div>
  );
}

function VoteResult({ casts, nodes, outcome, names, onDone }: VoteDone & { names: NodeNames; onDone: () => void }) {
  const t = useT();
  const view = voteResult(casts, nodes, outcome, names);
  return (
    <div className="mg-sheet-body form-stack" data-testid="vote-result">
      <div className="tx-detail-summary">
        <h3 className="tx-detail-title mg-flush" data-testid="vote-result-title">
          {view.title}
        </h3>
        <span className="tx-detail-date">{view.line}</span>
      </div>
      <ul className="mg-nodes card-l1">
        {view.rows.map((r) => (
          <li key={r.proTxHash} className="mg-node mg-node-result-row" data-testid={`vote-result-${shortHash(r.proTxHash)}`}>
            <span>
              <span className="mg-node-name">{r.name}</span>
              <span className="mg-node-sub">{r.sub}</span>
            </span>
            <StatusChip
              chip={
                r.state === "sent"
                  ? { text: t("masternodes.governance.result.chipSent"), tone: "success", tooltip: "" }
                  : r.state === "waiting"
                    ? { text: t("masternodes.governance.result.chipWaiting"), tone: "warning", tooltip: "" }
                    : { text: t("masternodes.governance.result.chipNotSent"), tone: "neutral", tooltip: "" }
              }
            />
          </li>
        ))}
      </ul>
      <footer className="mg-sheet-footer">
        <span />
        <span className="mg-actions ph-footer">
          <DashButton variant="filledBlue" size="medium" data-testid="vote-done" data-autofocus onClick={onDone}>
            {t("masternodes.governance.vote.done")}
          </DashButton>
        </span>
      </footer>
    </div>
  );
}
