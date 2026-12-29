// Masternodes ▸ My masternodes ▸ Withdraw all rewards: every evonode whose Platform rewards this wallet
// holds a key for, withdrawn from one sheet. Each evonode keeps its own withdrawal, exactly as its
// Withdraw rewards makes it (its quote, its request, its grant bound to it, its record): the sheet reads
// the quotes, takes one confirmation for all the grants (`authorizeSet`), and sends them in turn. An
// evonode whose details changed since the review is left out, and one failure never stops the rest.

import { useEffect, useId, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { GrantPurposeSpec, MnWithdrawalRequest, NetworkInfo, WalletSummary } from "../../api/generated/types";
import { hasCode } from "../../api/backend";
import { lockGeneration, walletGateClosed } from "../../api/lockGate";
import { platformHoldText } from "../../api/platformHold";
import { creditsToDuffsUp } from "../../api/pending";
import { useBackend, useLockStatus, useReceiveAddress } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { summaryMark } from "../../components/stepSummary";
import { useDisplay } from "../../format/display";
import { shortAddress } from "../../governance/model";
import { useT } from "../../i18n";
import { canAttach, formatCredits, MnText, mnErrorText, rowName } from "../../masternodes/model";
import { mnKeys, PLATFORM_REFRESH_MS, useMasternodes } from "../../masternodes/queries";
import { candidates, type Destination, type Entry, entryOf, unfinished, paysTo, pooled, type Ready, requestOf, type RunItem, type RunStatus, runWithdrawals, type SkipReason, snapshotOf, totals, wasSent } from "../../masternodes/withdrawAll";
import { CredentialField, CredentialFoot, useCredential } from "./credential";
import { SheetFooter } from "./tracking";

const P = "masternodes.withdrawAll";
/** Platform reads at once: each quote reads an identity and its balance. */
const READS_AT_ONCE = 4;
/** Withdrawals sent at once: each evonode's is its own (its identity's lock, its grant), and the grants of
 * one confirmation live two minutes, so a long list is not sent one by one. */
const SENDS_AT_ONCE = 3;
/** The reasons an evonode is left out that a later read may lift. */
const WAITING: readonly SkipReason[] = ["checking", "unverified", "update", "failed"];

type Choice = "payout" | "wallet" | "other";
interface Reviewed {
  items: (Omit<RunItem, "grantId"> & { purpose: GrantPurposeSpec; entry: Ready; to: string })[];
  expectedDuffs: number;
}

interface Props {
  wallet: WalletSummary;
  network: NetworkInfo;
  onClose: () => void;
  /** Close the sheet and open the app's unlock sheet, which isn't shown over another sheet. */
  onUnlock: () => void;
  /** Close the sheet and open Import keys. */
  onImport: () => void;
}

export function WithdrawAllSheet({ wallet, network, onClose, onUnlock, onImport }: Props) {
  const t = useT();
  const backend = useBackend();
  const client = useQueryClient();
  const shown = useDisplay(network);
  const id = useId();
  const { walletId } = wallet;
  const lock = useLockStatus();
  const locked = !lock.isSuccess || !canAttach(lock.data.state);
  const list = useMasternodes(walletId);
  const rows = useMemo(() => candidates(list.data?.masternodes ?? []), [list.data]);
  const hashes = rows.map((row) => row.proTxHash).join(",");
  const receive = useReceiveAddress(walletId);
  const [phase, setPhase] = useState<"choose" | "review" | "running" | "finished">("choose");
  const [read, setRead] = useState(0);
  const quotes = useQuery({
    queryKey: mnKeys.withdrawAll(walletId, hashes),
    queryFn: async (): Promise<Entry[]> => {
      setRead(0);
      const entries = await pooled(rows, READS_AT_ONCE, async (row) => {
        const entry = await backend.mnWithdrawalQuote(walletId, row.proTxHash).then(
          (quote) => entryOf(row, { quote }),
          (error: unknown) => entryOf(row, { error }),
        );
        setRead((n) => n + 1);
        return entry;
      });
      return entries.flatMap((entry) => entry ?? []);
    },
    enabled: list.isSuccess && !locked && !wallet.watchOnly && phase === "choose",
    // Read again while an evonode still waits on Platform or the sync; a quote that changes under a review is caught at the send.
    refetchInterval: (query) => (query.state.data?.some((entry) => entry.kind === "skipped" && WAITING.includes(entry.reason)) ? PLATFORM_REFRESH_MS : false),
    refetchOnMount: "always", staleTime: 0, gcTime: 0, retry: false, refetchOnReconnect: false,
  });
  const entries = quotes.data ?? [];
  const ready = entries.filter((entry): entry is Ready => entry.kind === "ready");
  const [left, setLeft] = useState<ReadonlySet<string>>(new Set());
  const chosen = ready.filter((entry) => !left.has(entry.row.proTxHash));
  const [choice, setChoice] = useState<Choice>("payout");
  const [other, setOther] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [review, setReview] = useState<Reviewed | null>(null);
  const [statuses, setStatuses] = useState<ReadonlyMap<string, RunStatus>>(new Map());
  const [stopping, setStopping] = useState(false);
  const stop = useRef(false);
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      stop.current = true;
    };
  }, []);
  const sum = totals(chosen);
  const charge = review ? review.items.reduce((duffs, item) => duffs + (item.purpose.kind === "masternodeWithdraw" ? creditsToDuffsUp(item.purpose.maxCredits) : 0), 0) : null;
  const credential = useCredential(walletId, t("masternodes.withdraw.passphrase"), charge, phase === "review");
  const payoutKeys = chosen.filter((entry) => entry.key === "payout").length;
  const ownerKeys = chosen.length - payoutKeys;
  const p2shBlocked = entries.filter((entry): entry is Extract<Entry, { kind: "skipped" }> => entry.kind === "skipped" && entry.reason === "p2sh");
  const to: Destination | null = choice === "payout" ? { kind: "payout" } : choice === "wallet" ? (receive.data ? { kind: "address", address: receive.data.address } : null) : { kind: "address", address: other };
  const amount = (credits: bigint | string) => formatCredits(String(credits), shown.withUnit);
  const toggle = (hash: string) => {
    setError(null);
    setLeft((now) => {
      const next = new Set(now);
      if (!next.delete(hash)) next.add(hash);
      return next;
    });
  };

  const check = async () => {
    if (busy || !to || chosen.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      const before = new Map(chosen.map((entry) => [entry.row.proTxHash, snapshotOf(entry.quote)]));
      const fresh = await quotes.refetch({ throwOnError: true });
      const now = new Map((fresh.data ?? []).flatMap((entry) => (entry.kind === "ready" ? [[entry.row.proTxHash, snapshotOf(entry.quote)] as const] : [])));
      if ([...before].some(([hash, snapshot]) => now.get(hash) !== snapshot)) return setError(t(`${P}.changed`));
      const requests = chosen.map((entry) => ({ entry, request: requestOf(entry, to) }));
      if (requests.some(({ request }) => request === null)) return setError(t(`${P}.changed`));
      const details = await pooled(requests, READS_AT_ONCE, ({ request }) => backend.mnReviewWithdrawal(request as MnWithdrawalRequest));
      if (!mounted.current) return;
      setReview({
        items: requests.map(({ entry, request }, i) => ({
          proTxHash: entry.row.proTxHash, request: request as MnWithdrawalRequest, snapshot: snapshotOf(entry.quote),
          purpose: details[i].purpose, entry, to: paysTo(entry, to),
        })),
        expectedDuffs: details.reduce((duffs, detail) => duffs + detail.expectedDuffs, 0),
      });
      setPhase("review");
    } catch (failure) {
      setError(hasCode(failure, "invalid_argument") ? t("masternodes.withdraw.invalid") : (platformHoldText(failure, false) ?? mnErrorText(failure)));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const send = async () => {
    if (busy || !review || !credential.ready) return;
    setBusy(true);
    setError(null);
    const since = lockGeneration();
    const live = () => mounted.current && since === lockGeneration() && !walletGateClosed();
    try {
      const grants = await credential.authorizeSet(review.items.map((item) => item.purpose));
      if (!grants) return;
      const items: RunItem[] = review.items.map((item, i) => ({ proTxHash: item.proTxHash, request: item.request, snapshot: item.snapshot, grantId: grants[i].id }));
      stop.current = false;
      setStopping(false);
      setStatuses(new Map(items.map((item) => [item.proTxHash, { kind: "waiting" }])));
      setPhase("running");
      await runWithdrawals(
        { quote: (hash) => backend.mnWithdrawalQuote(walletId, hash), withdraw: (request, grant) => backend.mnWithdrawCredits(walletId, request, null, grant), revoke: (grant) => backend.revokeGrant(grant) },
        items,
        (hash, status) => {
          if (mounted.current) setStatuses((now) => new Map(now).set(hash, status));
        },
        () => stop.current || !live(),
        SENDS_AT_ONCE,
      );
      for (const item of items) {
        void client.invalidateQueries({ queryKey: mnKeys.withdrawals(item.proTxHash) });
        void client.invalidateQueries({ queryKey: mnKeys.credits(item.proTxHash) });
      }
      if (!mounted.current) return;
      setPhase("finished");
    } catch (failure) {
      if (mounted.current) setError(platformHoldText(failure) ?? mnErrorText(failure));
    } finally {
      if (mounted.current) setBusy(false);
    }
  };

  const again = () => {
    const rest = new Set(review?.items.filter((item) => unfinished(statuses.get(item.proTxHash) ?? { kind: "stopped" })).map((item) => item.proTxHash));
    setLeft(new Set(rows.map((row) => row.proTxHash).filter((hash) => !rest.has(hash))));
    setReview(null);
    setError(null);
    setPhase("choose");
  };

  const title = t(`${P}.title`);
  if (phase === "running" || phase === "finished") {
    const items = review?.items ?? [];
    const ended = items.filter((item) => !["waiting", "sending"].includes(statuses.get(item.proTxHash)?.kind ?? "waiting")).length;
    const sent = items.filter((item) => wasSent(statuses.get(item.proTxHash))).length;
    const rest = items.filter((item) => unfinished(statuses.get(item.proTxHash) ?? { kind: "waiting" })).length;
    const running = phase === "running";
    return (
      <Sheet title={title} width="medium" testId="mn-withdraw-all" onClose={onClose} closable={!running} focusKey={phase}>
        <div className="mg-sheet-body form-stack">
          <p role="status" data-testid="mn-withdraw-all-progress">
            {running ? t(`${P}.sending`, { done: ended, total: items.length }) : t(`${P}.summary`, { sent, count: items.length })}
          </p>
          <ul className="mg-nodes mg-reward-nodes mg-reward-plain card-l1" data-testid="mn-withdraw-all-results">
            {items.map((item) => {
              const status = statuses.get(item.proTxHash) ?? { kind: "waiting" };
              return (
                <li key={item.proTxHash} className="mg-node" data-testid={`mn-withdraw-all-result-${item.proTxHash}`} data-status={status.kind === "record" ? status.record.state : status.kind}>
                  <span className="mg-node-text">
                    <span className="mg-node-name">{rowName(item.entry.row)}</span>
                    <span className="mg-node-sub">{statusText(t, status)}</span>
                  </span>
                  <span className="mg-node-amount">{amount(item.request.credits)}</span>
                </li>
              );
            })}
          </ul>
          {error && <p role="alert" className="mg-field-error">{error}</p>}
          {!running && sent > 0 && <p className="mg-small mg-muted mg-flush">{t(`${P}.timing`)}</p>}
          <footer className="mg-sheet-footer">
            <span />
            <span className="mg-actions ph-footer">
              {running ? (
                <DashButton variant="tintedGray" size="medium" data-testid="mn-withdraw-all-stop" disabled={stopping} onClick={() => {
                  stop.current = true;
                  setStopping(true);
                }}>
                  {stopping ? t(`${P}.stopping`) : t(`${P}.stop`)}
                </DashButton>
              ) : (
                <>
                  {rest > 0 && (
                    <DashButton variant="tintedBlue" size="medium" data-testid="mn-withdraw-all-again" onClick={again}>
                      {t(`${P}.again`)}
                    </DashButton>
                  )}
                  <DashButton variant="filledBlue" size="medium" data-testid="mn-withdraw-all-done" data-autofocus onClick={onClose}>
                    {t(`${P}.done`)}
                  </DashButton>
                </>
              )}
            </span>
          </footer>
        </div>
      </Sheet>
    );
  }

  if (phase === "review" && review) {
    const credits = review.items.reduce((total, item) => total + BigInt(item.request.credits), 0n);
    const fees = review.items.reduce((total, item) => total + BigInt(item.request.feeCredits), 0n);
    const count = review.items.length;
    return (
      <Sheet title={title} width="medium" testId="mn-withdraw-all" onClose={onClose} closable={!busy} focusKey="review">
        <div className="mg-sheet-body form-stack">
          <section className="card-l1 mg-change-review" data-testid="mn-withdraw-all-review" {...summaryMark(t(`${P}.action`, { amount: amount(credits) }), t(`${P}.tail`, { count }))}>
            <h3 className="mg-section-title">{t(`${P}.reviewTitle`)}</h3>
            <dl className="mg-facts">
              <dt>{t(`${P}.total`)}</dt><dd>{amount(credits)}</dd>
              <dt>{t(`${P}.fee`)}</dt><dd>{shown.withUnit(creditsToDuffsUp(fees))}</dd>
              <dt>{t(`${P}.expected`)}</dt><dd>{shown.withUnit(review.expectedDuffs)}</dd>
            </dl>
          </section>
          <ul className="mg-nodes mg-reward-nodes mg-reward-plain card-l1" data-testid="mn-withdraw-all-reviewed">
            {review.items.map((item) => (
              <li key={item.proTxHash} className="mg-node">
                <span className="mg-node-text">
                  <span className="mg-node-name">{rowName(item.entry.row)}</span>
                  <span className="mg-node-sub"><bdi className="mono" dir="ltr">{item.to}</bdi></span>
                </span>
                <span className="mg-node-amount">{amount(item.request.credits)}</span>
              </li>
            ))}
          </ul>
          {review.items.some((item) => item.entry.key === "owner") && <p className="mg-small mg-flush">{t(`${P}.ownerWarning`)}</p>}
          {error && <p role="alert" className="mg-field-error">{error}</p>}
          <CredentialFoot c={credential}>
            <CredentialField c={credential} busy={busy} testId="mn-withdraw-all" />
            <footer className="mg-sheet-footer">
              <span />
              <span className="mg-actions ph-footer">
                <DashButton variant="tintedGray" size="medium" disabled={busy} data-testid="mn-withdraw-all-edit" onClick={() => {
                  setReview(null);
                  setError(null);
                  setPhase("choose");
                }}>
                  {t(`${P}.edit`)}
                </DashButton>
                <DashButton variant="filledBlue" size="medium" data-testid="mn-withdraw-all-send" disabled={busy || !credential.ready} onClick={() => void send()}>
                  {t(`${P}.confirm`)}
                </DashButton>
              </span>
            </footer>
          </CredentialFoot>
        </div>
      </Sheet>
    );
  }

  const loading = list.isPending || (quotes.isPending && quotes.fetchStatus !== "idle") || (quotes.isFetching && !quotes.data);
  const failure = list.error ?? quotes.error;
  return (
    <Sheet title={title} width="medium" testId="mn-withdraw-all" onClose={onClose} closable={!busy}>
      <div className="mg-sheet-body form-stack">
        {wallet.watchOnly ? (
          <p data-testid="mn-withdraw-all-watch-only">{t("masternodes.withdraw.watchOnly")}</p>
        ) : lock.isSuccess && locked ? (
          <p className="mg-notice-row" data-testid="mn-withdraw-all-locked">
            <span>{t("masternodes.withdraw.unlock")}</span>
            <DashButton variant="tintedBlue" size="small" data-testid="mn-withdraw-all-unlock" data-autofocus onClick={onUnlock}>
              {MnText.unlock}
            </DashButton>
          </p>
        ) : failure ? (
          <div className="mg-notice-row">
            <span role="alert">{platformHoldText(failure, false) ?? mnErrorText(failure)}</span>
            <DashButton variant="tintedBlue" size="small" onClick={() => void (list.isError ? list.refetch() : quotes.refetch())}>
              {MnText.tryAgain}
            </DashButton>
          </div>
        ) : loading ? (
          <p role="status" data-testid="mn-withdraw-all-loading">{t(`${P}.loading`, { done: Math.min(read, rows.length), total: rows.length })}</p>
        ) : entries.length === 0 ? (
          <div className="form-stack" data-testid="mn-withdraw-all-none">
            <p className="mg-flush">{t(`${P}.none`)}</p>
            <p className="mg-small mg-muted mg-flush">{t(`${P}.noneHelp`)}</p>
            <span className="mg-actions">
              <DashButton variant="tintedBlue" size="small" data-testid="mn-withdraw-all-import" onClick={onImport}>
                {t(`${P}.importKeys`)}
              </DashButton>
            </span>
          </div>
        ) : (
          <>
            <ul className="mg-nodes mg-reward-nodes card-l1" data-testid="mn-withdraw-all-nodes">
              {entries.map((entry) => {
                const hash = entry.row.proTxHash;
                const name = rowName(entry.row);
                return (
                  <li key={hash} className="mg-node" aria-disabled={entry.kind === "ready" ? undefined : true} data-testid={`mn-withdraw-all-node-${hash}`}>
                    <input type="checkbox" id={`${id}-${hash}`} aria-label={t(`${P}.select`, { name })} aria-describedby={`${id}-${hash}-sub`}
                      checked={entry.kind === "ready" && !left.has(hash)} disabled={entry.kind !== "ready" || busy} onChange={() => toggle(hash)} />
                    <label htmlFor={`${id}-${hash}`}>
                      <span className="mg-node-name">{name}</span>
                      <span className="mg-node-sub" id={`${id}-${hash}-sub`}>
                        {entry.kind !== "ready" ? t(`${P}.skip.${entry.reason}`) : (
                          <>
                            {to && <bdi className="mono" dir="ltr">{shortAddress(paysTo(entry, to))}</bdi>}
                            {entry.key === "owner" && ` · ${t(`${P}.ownerKey`)}`}
                          </>
                        )}
                      </span>
                    </label>
                    <span className="mg-node-amount">
                      {entry.kind === "ready" ? amount(entry.quote.claimableCredits) : entry.reason === "p2sh" ? <span className="chip chip-warning">{t(`${P}.p2shBadge`)}</span> : null}
                    </span>
                  </li>
                );
              })}
            </ul>
            {payoutKeys > 0 && (
              <div className="form-stack">
                <span className="mg-section-title" id={`${id}-to`}>{t(`${P}.to`)}</span>
                <div className="segmented" role="group" aria-labelledby={`${id}-to`}>
                  {(["payout", "wallet", "other"] as const).map((option) => (
                    <button key={option} type="button" className="segment" data-testid={`mn-withdraw-all-to-${option}`} aria-pressed={choice === option} disabled={busy}
                      onClick={() => {
                        setChoice(option);
                        setError(null);
                      }}>
                      {t(`${P}.${option === "payout" ? "toPayout" : option === "wallet" ? "toWallet" : "toOther"}`)}
                    </button>
                  ))}
                </div>
                {choice === "other" && (
                  <label className="mg-field">
                    {t(`${P}.address`)}
                    <input className="mono" dir="ltr" data-testid="mn-withdraw-all-address" value={other} autoComplete="off" spellCheck={false} disabled={busy}
                      onChange={(event) => {
                        setOther(event.target.value);
                        setError(null);
                      }} />
                  </label>
                )}
                {choice !== "payout" && ownerKeys > 0 && <p className="mg-small mg-muted mg-flush" data-testid="mn-withdraw-all-owner-fixed">{t(`${P}.ownerFixed`, { count: ownerKeys })}</p>}
              </div>
            )}
            {p2shBlocked.length > 0 && (
              <div className="mg-notice mg-notice-warning mg-notice-stack mg-small" role="status" data-testid="mn-withdraw-all-p2sh">
                <strong>{t(`${P}.p2shTitle`, { count: p2shBlocked.length, names: blockedNames(t, p2shBlocked) })}</strong>
                <p className="mg-flush">{t(`${P}.p2shBlocked`, { count: p2shBlocked.length })}</p>
              </div>
            )}
            <dl className="mg-facts" data-testid="mn-withdraw-all-total">
              <dt>{t(`${P}.total`)}</dt>
              <dd>
                {amount(sum.credits)} · {t(`${P}.count`, { count: sum.count })}
              </dd>
            </dl>
          </>
        )}
        <p className="mg-field-error" role="alert" data-testid="mn-withdraw-all-error">
          {error}
        </p>
        <SheetFooter onCancel={onClose}>
          {entries.length > 0 && !loading && !failure && (
            <DashButton variant="filledBlue" size="medium" data-testid="mn-withdraw-all-next"
              disabled={busy || chosen.length === 0 || !to || (choice === "other" && payoutKeys > 0 && other.trim() === "")} onClick={() => void check()}>
              {t(`${P}.review`)}
            </DashButton>
          )}
        </SheetFooter>
      </div>
    </Sheet>
  );
}

function blockedNames(t: ReturnType<typeof useT>, entries: readonly Extract<Entry, { kind: "skipped" }>[]): string {
  const names = entries.map((entry) => rowName(entry.row));
  if (names.length <= 3) return names.join(", ");
  return t(`${P}.p2shMore`, { names: names.slice(0, 3).join(", "), count: names.length - 3 });
}

function statusText(t: ReturnType<typeof useT>, status: RunStatus): string {
  switch (status.kind) {
    case "record":
      if (status.record.state === "refused" && status.record.stateReason) return t("common.labelled", { label: t(`${P}.row.refused`), value: status.record.stateReason });
      return status.record.state === "refused" ? t(`${P}.row.refused`) : t(`${P}.row.${status.record.state === "done" ? "done" : "sent"}`);
    case "failed":
      return platformHoldText(status.error) ?? mnErrorText(status.error);
    default:
      return t(`${P}.row.${status.kind}`);
  }
}
