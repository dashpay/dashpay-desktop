import { useQuery, useQueryClient } from "@tanstack/react-query";
import { errorMessage } from "../api/errorText";
import { useEffect, useState, type FormEvent } from "react";
import type { NetworkInfo, WalletConnectProposal, WalletSummary } from "../api/generated/types";
import { useBackend } from "../api/queries";
import { device } from "../app/device";
import { useKeysFirst } from "../app/useKeysFirst";
import { DashButton } from "../components/basics";
import { CameraScanSheet } from "../components/CameraScanSheet";
import { ScanScreen } from "../components/ScanScreen";
import { LoadingState } from "../components/history";
import { useT } from "../i18n";
import { Page } from "../screens/Routes";
import { FormField } from "../screens/pay/form";
import { ProposalSheet } from "./ProposalSheet";
import {
  chainDisplayName,
  formatSessionExpiry,
  isPlausiblePairingUri,
  methodDisplayName,
  peerInitial,
  verifyStatusText,
  walletConnectNetworkSupported,
} from "./model";
import "./walletconnect.css";
import { useEmptied } from "../app/emptiedField";

/** Experimental WalletConnect v2 page (mainnet and testnet). */
export function WalletConnectPage({ wallet, network }: { wallet: WalletSummary; network: NetworkInfo }) {
  const t = useT();
  const keysFirst = useKeysFirst(wallet.walletId);
  const backend = useBackend();
  const queryClient = useQueryClient();

  const statusQuery = useQuery({
    queryKey: ["walletconnect", network.dirName, "status"],
    queryFn: () => backend.walletconnectStatus(),
    gcTime: 0,
    retry: false,
  });

  const active = statusQuery.data?.active === true;

  const proposalsQuery = useQuery({
    queryKey: ["walletconnect", network.dirName, "proposals"],
    queryFn: () => backend.walletconnectProposals(),
    enabled: active,
    gcTime: 0,
    retry: false,
  });

  const sessionsQuery = useQuery({
    queryKey: ["walletconnect", network.dirName, "sessions"],
    queryFn: () => backend.walletconnectSessions(),
    enabled: active,
    gcTime: 0,
    retry: false,
  });

  useEffect(() => {
    let cancel: (() => void) | null = null;
    let disposed = false;
    void backend
      .onShellEvent((event) => {
        if (event.kind === "walletConnectChanged") {
          void queryClient.invalidateQueries({ queryKey: ["walletconnect", network.dirName] });
        }
      })
      .then((unlisten) => {
        if (disposed) unlisten();
        else cancel = unlisten;
      });
    return () => {
      disposed = true;
      cancel?.();
    };
  }, [backend, network.dirName, queryClient]);

  const [uri, setUri] = useState("");
  const uriField = useEmptied<HTMLInputElement>(uri);
  const [pairing, setPairing] = useState(false);
  const [scanning, setScanning] = useState(false);
  const [pairError, setPairError] = useState<string | null>(null);
  const [disconnecting, setDisconnecting] = useState<string | null>(null);
  const [sessionError, setSessionError] = useState<string | null>(null);
  const [openProposalHandle, setOpenProposalHandle] = useState<string | null>(null);
  const [dismissedProposalHandles, setDismissedProposalHandles] = useState<ReadonlySet<string>>(() => new Set());
  const [proposalGone, setProposalGone] = useState(false);
  const [proposalBusy, setProposalBusy] = useState<"approve" | "reject" | null>(null);
  const [proposalError, setProposalError] = useState<string | null>(null);
  const [confirmingReset, setConfirmingReset] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [resetError, setResetError] = useState<string | null>(null);
  const [savingAgain, setSavingAgain] = useState(false);
  const [saveAgainError, setSaveAgainError] = useState<string | null>(null);

  const proposals = proposalsQuery.data ?? [];
  const sessions = sessionsQuery.data ?? [];
  const activeProposal: WalletConnectProposal | null =
    openProposalHandle === null ? null : (proposals.find((p) => p.handle === openProposalHandle) ?? null);
  const nextProposal = proposals.find((p) => !dismissedProposalHandles.has(p.handle)) ?? null;

  useEffect(() => {
    if (!proposalsQuery.isSuccess || proposalBusy !== null) return;
    if (openProposalHandle !== null && activeProposal === null) {
      setDismissedProposalHandles((handles) => new Set(handles).add(openProposalHandle));
      setOpenProposalHandle(null);
      setProposalError(null);
      setProposalGone(true);
      return;
    }
    if (openProposalHandle === null && nextProposal !== null && !proposalGone) {
      setOpenProposalHandle(nextProposal.handle);
    }
  }, [proposalsQuery.isSuccess, proposalBusy, openProposalHandle, activeProposal, nextProposal, proposalGone]);

  async function handlePair(event: FormEvent) {
    event.preventDefault();
    await pair(uri.trim());
  }

  /** A scanned code pairs at once when it is a WalletConnect link. */
  function pairScanned(codes: string[]): string | null {
    const link = codes.map((c) => c.trim()).find(isPlausiblePairingUri);
    if (!link) {
      const why = t("walletconnect.scanNoLink");
      setPairError(why);
      return why;
    }
    setUri(link);
    void pair(link);
    return null;
  }

  function scan() {
    setScanning(true);
  }

  async function pair(trimmed: string) {
    if (!isPlausiblePairingUri(trimmed)) {
      setPairError(t("walletconnect.uriInvalid"));
      return;
    }
    setPairing(true);
    setPairError(null);
    setProposalGone(false);
    try {
      await backend.walletconnectPair(trimmed);
      setUri("");
      await queryClient.invalidateQueries({ queryKey: ["walletconnect", network.dirName] });
    } catch (cause) {
      setPairError(errorMessage(cause, t("walletconnect.pairFailed")));
    } finally {
      setPairing(false);
    }
  }

  async function handleApprove(proposal: WalletConnectProposal) {
    setProposalBusy("approve");
    setProposalError(null);
    try {
      await backend.walletconnectApproveProposal(proposal.handle, wallet.walletId);
      setDismissedProposalHandles((handles) => new Set(handles).add(proposal.handle));
      setOpenProposalHandle(null);
      await queryClient.invalidateQueries({ queryKey: ["walletconnect", network.dirName] });
    } catch (cause) {
      setProposalError(errorMessage(cause, t("walletconnect.proposal.actionFailed")));
    } finally {
      setProposalBusy(null);
    }
  }

  async function handleReject(proposal: WalletConnectProposal) {
    setProposalBusy("reject");
    setProposalError(null);
    try {
      await backend.walletconnectRejectProposal(proposal.handle);
      setDismissedProposalHandles((handles) => new Set(handles).add(proposal.handle));
      setOpenProposalHandle(null);
      await queryClient.invalidateQueries({ queryKey: ["walletconnect", network.dirName] });
    } catch (cause) {
      setProposalError(errorMessage(cause, t("walletconnect.proposal.actionFailed")));
    } finally {
      setProposalBusy(null);
    }
  }

  async function handleDisconnect(topic: string) {
    setDisconnecting(topic);
    setSessionError(null);
    try {
      await backend.walletconnectDisconnect(topic);
      await queryClient.invalidateQueries({ queryKey: ["walletconnect", network.dirName] });
    } catch (cause) {
      setSessionError(errorMessage(cause, t("walletconnect.disconnectFailed")));
    } finally {
      setDisconnecting(null);
    }
  }

  async function handleRetrySave() {
    setSavingAgain(true);
    setSaveAgainError(null);
    try {
      await backend.walletconnectRetrySave();
      await queryClient.invalidateQueries({ queryKey: ["walletconnect", network.dirName] });
    } catch (cause) {
      setSaveAgainError(errorMessage(cause, t("walletconnect.retrySaveFailed")));
    } finally {
      setSavingAgain(false);
    }
  }

  async function handleResetSavedSessions() {
    setResetting(true);
    setResetError(null);
    try {
      await backend.walletconnectResetSavedSessions();
      setConfirmingReset(false);
      await queryClient.invalidateQueries({ queryKey: ["walletconnect", network.dirName] });
    } catch (cause) {
      setResetError(errorMessage(cause, t("walletconnect.resetFailed")));
    } finally {
      setResetting(false);
    }
  }

  if (!walletConnectNetworkSupported(network.kind)) {
    return (
      <Page route="walletConnect">
        <p className="placeholder card-l1" data-testid="walletconnect-unavailable">
          {t("walletconnect.mainnetUnavailable")}
        </p>
      </Page>
    );
  }

  if (statusQuery.isPending) {
    return (
      <Page route="walletConnect">
        <LoadingState testId="walletconnect-loading" text={t("walletconnect.loading")} />
      </Page>
    );
  }

  const status = statusQuery.data;

  if (!status) {
    return (
      <Page route="walletConnect">
        <section className="card-l1 wc-panel" data-testid="walletconnect-load-error">
          <p className="form-problem" role="alert">
            {t("walletconnect.loadFailed")}
          </p>
          <DashButton variant="tintedBlue" size="small" data-testid="walletconnect-retry" onClick={() => void statusQuery.refetch()}>
            {t("walletconnect.retry")}
          </DashButton>
        </section>
      </Page>
    );
  }

  if (!status.configured) {
    return (
      <Page route="walletConnect">
        <section className="card-l1 wc-panel" data-testid="walletconnect-not-configured">
          <h2>{t("walletconnect.notConfigured")}</h2>
          <p className="field-hint">{t("walletconnect.notConfiguredHint")}</p>
        </section>
      </Page>
    );
  }

  return (
    <Page route="walletConnect">
      {statusQuery.isError && (
        <section className="card-l1 wc-panel" data-testid="walletconnect-status-refresh-error">
          <div className="wc-notice-row">
            <p className="form-problem" role="alert">
              {t("walletconnect.loadFailed")}
            </p>
            <DashButton variant="tintedBlue" size="small" data-testid="walletconnect-status-retry" onClick={() => void statusQuery.refetch()}>
              {t("walletconnect.retry")}
            </DashButton>
          </div>
        </section>
      )}
      {status.saveFailed && (
        <section className="card-l1 wc-panel" data-testid="walletconnect-save-failed">
          <div className="wc-notice-row">
            <p className="form-problem" role="alert">
              {t("walletconnect.saveFailed")}
            </p>
            <DashButton variant="tintedBlue" size="small" data-testid="wc-retry-save" disabled={savingAgain} onClick={() => void handleRetrySave()}>
              {savingAgain ? t("walletconnect.retryingSave") : t("walletconnect.retrySave")}
            </DashButton>
          </div>
          {saveAgainError && (
            <p className="form-problem" role="alert" data-testid="wc-retry-save-error">
              {saveAgainError}
            </p>
          )}
        </section>
      )}
      {status.persistenceBlocked && (
        <section className="card-l1 wc-panel" data-testid="walletconnect-persistence-blocked">
          <div className="wc-notice-row">
            <p className="form-problem" role="alert">
              {t("walletconnect.persistenceBlocked")}
            </p>
            {!confirmingReset && (
              <DashButton
                variant="plainRed"
                size="small"
                data-testid="wc-reset-saved-sessions"
                onClick={() => {
                  setResetError(null);
                  setConfirmingReset(true);
                }}
              >
                {t("walletconnect.resetSavedSessions")}
              </DashButton>
            )}
          </div>
          {confirmingReset && (
            <div className="wc-notice-row" data-testid="wc-reset-confirm-box">
              <p className="field-hint">{t("walletconnect.resetConfirmPrompt")}</p>
              <div className="wc-notice-actions">
                <DashButton
                  variant="tintedGray"
                  size="small"
                  data-testid="wc-reset-cancel"
                  disabled={resetting}
                  onClick={() => {
                    setConfirmingReset(false);
                    setResetError(null);
                  }}
                >
                  {t("walletconnect.resetCancel")}
                </DashButton>
                <DashButton
                  variant="plainRed"
                  size="small"
                  data-testid="wc-reset-confirm"
                  disabled={resetting}
                  onClick={() => void handleResetSavedSessions()}
                >
                  {resetting ? t("walletconnect.resettingSavedSessions") : t("walletconnect.resetConfirmAction")}
                </DashButton>
              </div>
            </div>
          )}
          {resetError && (
            <p className="form-problem" role="alert" data-testid="wc-reset-error">
              {resetError}
            </p>
          )}
        </section>
      )}

      <section className="card-l1 wc-panel" data-testid="walletconnect-pair-card">
        {/* A phone pairs by its camera first; pasting the link stays below. */}
        {device.info.mobile && (
          <>
            <DashButton variant="filledBlue" size="large" fill data-testid="walletconnect-scan" disabled={pairing} onClick={scan}>
              {t("walletconnect.scan")}
            </DashButton>
            {scanning &&
              (device.info.capabilities.nativeScan ? (
                <ScanScreen testId="walletconnect-scan-screen" onClose={() => setScanning(false)} onCodes={pairScanned} />
              ) : (
                <CameraScanSheet
                  testId="walletconnect-scan-sheet"
                  onClose={() => setScanning(false)}
                  onCodes={(codes) => {
                    if (pairScanned(codes) !== null) device.haptic("error");
                  }}
                />
              ))}
          </>
        )}
        <form className="wc-pair-form" onSubmit={(e) => void handlePair(e)}>
          <div className="wc-pair-row">
            <FormField label={t("walletconnect.uriLabel")}>
              {(props) => (
                <input
                  {...props}
                  ref={uriField}
                  data-testid="walletconnect-uri"
                  value={uri}
                  placeholder={t("walletconnect.uriPlaceholder")}
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(e) => {
                    setUri(e.target.value);
                    if (pairError) setPairError(null);
                  }}
                />
              )}
            </FormField>
            <DashButton
              type="submit"
              variant="filledBlue"
              data-testid="walletconnect-pair"
              disabled={pairing || uri.trim().length === 0}
            >
              {pairing ? t("walletconnect.pairing") : t("walletconnect.pair")}
            </DashButton>
          </div>
          {pairError && (
            <p className="form-problem" role="alert" data-testid="walletconnect-pair-error">
              {pairError}
            </p>
          )}
        </form>
      </section>

      {proposalGone && (
        <p className="sheet-warning" role="status" data-testid="walletconnect-proposal-gone">
          {t("walletconnect.proposal.gone")}
        </p>
      )}

      {proposalsQuery.isError && (
        <section className="card-l1 wc-panel" data-testid="walletconnect-proposals-error">
          <div className="wc-notice-row">
            <p className="form-problem" role="alert">
              {t("walletconnect.proposalsLoadFailed")}
            </p>
            <DashButton variant="tintedBlue" size="small" onClick={() => void proposalsQuery.refetch()}>
              {t("walletconnect.retry")}
            </DashButton>
          </div>
        </section>
      )}

      {proposals.length > 0 && (
        <section className="card-l1 wc-panel" data-testid="walletconnect-proposals">
          <h2>{t("walletconnect.pendingTitle")}</h2>
          <ul className="wc-list">
            {proposals.map((proposal) => (
              <li key={proposal.handle} className="wc-card" data-testid="walletconnect-proposal-item">
                <div className="wc-card-head">
                  <div className="wc-peer">
                    <span className="wc-avatar" aria-hidden="true">
                      {peerInitial(proposal.name)}
                    </span>
                    <div className="wc-peer-meta">
                      <span className="wc-peer-name">{proposal.name}</span>
                      {proposal.url && <span className="wc-peer-url">{proposal.url}</span>}
                    </div>
                    <span className="wc-verify" data-status={proposal.verifyStatus}>
                      {verifyStatusText(proposal.verifyStatus)}
                    </span>
                  </div>
                  <DashButton
                    variant="tintedBlue"
                    size="small"
                    data-testid="wc-proposal-review"
                    onClick={() => {
                      setProposalError(null);
                      setProposalGone(false);
                      setOpenProposalHandle(proposal.handle);
                    }}
                  >
                    {t("walletconnect.reviewProposal")}
                  </DashButton>
                </div>
              </li>
            ))}
          </ul>
        </section>
      )}

      <section className="card-l1 wc-panel" data-testid="walletconnect-sessions">
        <h2>{t("walletconnect.sessionsTitle")}</h2>
        {sessionError && (
          <p className="form-problem" role="alert" data-testid="walletconnect-session-error">
            {sessionError}
          </p>
        )}
        {sessionsQuery.isError ? (
          <div className="wc-notice-row" data-testid="walletconnect-sessions-error">
            <p className="form-problem" role="alert">
              {t("walletconnect.sessionsLoadFailed")}
            </p>
            <DashButton variant="tintedBlue" size="small" onClick={() => void sessionsQuery.refetch()}>
              {t("walletconnect.retry")}
            </DashButton>
          </div>
        ) : active && sessionsQuery.isPending ? (
          <LoadingState testId="walletconnect-sessions-loading" text={t("walletconnect.loading")} />
        ) : sessions.length === 0 ? (
          <p className="field-hint" data-testid="walletconnect-no-sessions">
            {keysFirst ?? t("walletconnect.noSessions")}
          </p>
        ) : (
          <ul className="wc-list">
            {sessions.map((session) => (
              <li key={session.topic} className="wc-card" data-testid="walletconnect-session">
                <div className="wc-card-head">
                  <div className="wc-peer">
                    <span className="wc-avatar" aria-hidden="true">
                      {peerInitial(session.name)}
                    </span>
                    <div className="wc-peer-meta">
                      <span className="wc-peer-name">{session.name}</span>
                      {session.url && <span className="wc-peer-url">{session.url}</span>}
                    </div>
                  </div>
                  <DashButton
                    variant="plainRed"
                    size="small"
                    data-testid="wc-session-disconnect"
                    disabled={disconnecting !== null}
                    onClick={() => void handleDisconnect(session.topic)}
                  >
                    {disconnecting === session.topic
                      ? t("walletconnect.disconnecting")
                      : t("walletconnect.disconnect")}
                  </DashButton>
                </div>
                <div className="wc-tags">
                  {session.chains.map((chain) => (
                    <span key={chain} className="wc-tag">
                      {chainDisplayName(chain)}
                    </span>
                  ))}
                  {session.methods.map((method) => (
                    <span key={method} className="wc-tag">
                      {methodDisplayName(method)}
                    </span>
                  ))}
                </div>
                {session.expiry > 0 && (
                  <p className="field-hint">
                    {formatSessionExpiry(session.expiry, backend.locale)}
                  </p>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>

      {activeProposal && (
        <ProposalSheet
          key={activeProposal.handle}
          proposal={activeProposal}
          busy={proposalBusy}
          error={proposalError}
          onApprove={() => void handleApprove(activeProposal)}
          onReject={() => void handleReject(activeProposal)}
          onClose={() => {
            const handle = activeProposal.handle;
            setOpenProposalHandle(null);
            setDismissedProposalHandles((handles) => new Set(handles).add(handle));
          }}
        />
      )}
    </Page>
  );
}
