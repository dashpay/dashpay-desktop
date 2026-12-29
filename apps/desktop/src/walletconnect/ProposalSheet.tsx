import { DashButton } from "../components/basics";
import { Sheet } from "../components/sheet";
import type { WalletConnectProposal } from "../api/generated/types";
import { useT } from "../i18n";
import { chainDisplayName, methodDisplayName, peerInitial, rejectIsPrimary, verifyStatusText } from "./model";

export interface ProposalSheetProps {
  proposal: WalletConnectProposal;
  busy: "approve" | "reject" | null;
  error: string | null;
  onApprove: () => void;
  onReject: () => void;
  onClose: () => void;
}

/** Modal reviewing a validated WalletConnect v2 testnet session proposal. */
export function ProposalSheet({ proposal, busy, error, onApprove, onReject, onClose }: ProposalSheetProps) {
  const t = useT();
  const safePrimary = rejectIsPrimary(proposal.verifyStatus);
  const rejectButton = (
    <DashButton
      variant={safePrimary ? "filledBlue" : "tintedGray"}
      size="large"
      data-autofocus={safePrimary ? "" : undefined}
      data-testid="wc-proposal-reject"
      disabled={busy !== null}
      onClick={onReject}
    >
      {busy === "reject" ? t("walletconnect.proposal.rejecting") : t("walletconnect.proposal.reject")}
    </DashButton>
  );
  const approveButton = (
    <DashButton
      variant={safePrimary ? "plainRed" : "filledBlue"}
      size="large"
      data-testid="wc-proposal-approve"
      disabled={busy !== null}
      onClick={onApprove}
    >
      {busy === "approve" ? t("walletconnect.proposal.approving") : t("walletconnect.proposal.approve")}
    </DashButton>
  );
  return (
    <Sheet
      title={t("walletconnect.proposal.title")}
      width="medium"
      testId="walletconnect-proposal-sheet"
      closable={busy === null}
      onClose={onClose}
    >
      <div className="wc-proposal-body">
        <div className="wc-peer">
          <span className="wc-avatar" aria-hidden="true">
            {peerInitial(proposal.name)}
          </span>
          <div className="wc-peer-meta">
            <span className="wc-peer-name" data-testid="wc-proposal-name">
              {proposal.name}
            </span>
            {proposal.url && (
              <span className="wc-peer-url" data-testid="wc-proposal-url">
                {proposal.url}
              </span>
            )}
          </div>
          <span
            className="wc-verify"
            data-status={proposal.verifyStatus}
            data-testid="wc-proposal-verify"
          >
            {verifyStatusText(proposal.verifyStatus)}
          </span>
        </div>

        {proposal.verifyStatus === "unverified" && (
          <p className="sheet-warning wc-unverified-note" role="note" data-testid="wc-proposal-unverified-note">
            {t("walletconnect.proposal.unverifiedNote")}
          </p>
        )}

        {(proposal.verifyStatus === "domainMismatch" || proposal.verifyStatus === "scam") && (
          <p
            className="sheet-warning wc-verify-danger"
            role="alert"
            data-status={proposal.verifyStatus}
            data-testid="wc-proposal-verify-warning"
          >
            {t(proposal.verifyStatus === "scam" ? "walletconnect.proposal.scamNote" : "walletconnect.proposal.domainMismatchNote")}
          </p>
        )}

        <div className="wc-proposal-section">
          <h3>{t("walletconnect.proposal.chains")}</h3>
          <ul className="wc-proposal-list" data-testid="wc-proposal-chains">
            {proposal.chains.map((chain) => (
              <li key={chain}>
                <span title={chain}>{chainDisplayName(chain)}</span>
              </li>
            ))}
          </ul>
        </div>

        <div className="wc-proposal-section">
          <h3>{t("walletconnect.proposal.methods")}</h3>
          {proposal.methods.length === 0 ? (
            <p className="field-hint" data-testid="wc-proposal-methods">
              {t("walletconnect.noMethods")}
            </p>
          ) : (
            <ul className="wc-proposal-list" data-testid="wc-proposal-methods">
              {proposal.methods.map((method) => (
                <li key={method}>
                  <span title={method}>{methodDisplayName(method)}</span>
                </li>
              ))}
            </ul>
          )}
        </div>

        {error && (
          <p className="form-problem" role="alert" data-testid="wc-proposal-error">
            {error}
          </p>
        )}

        <div className="sheet-actions">
          {safePrimary ? (
            <>
              {approveButton}
              {rejectButton}
            </>
          ) : (
            <>
              {rejectButton}
              {approveButton}
            </>
          )}
        </div>
      </div>
    </Sheet>
  );
}
