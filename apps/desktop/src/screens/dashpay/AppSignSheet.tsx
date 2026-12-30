// "Review signing request" (`dashpay://sign`, DIP pasta-app-connect): shows the decoded
// transition, its warnings, the exact signing identity and key, and all decoded fields before
// the user approves under an `appSign` grant or declines.

import { onlyAmount, signField, signText } from "../../dashpay/signText";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { NetworkInfo, SignField, SignItem } from "../../api/generated/types";
import { useBackend, useSyncStatus } from "../../api/queries";
import { useVaultLockGuard } from "../../app/vaultLockGuard";
import { dashpayKeys } from "../../dashpay/queries";
import { awaitsMasternodes } from "../../format/syncItems";
import { useKeysFirst } from "../../app/useKeysFirst";
import { DashButton } from "../../components/basics";
import { CopyIconButton } from "../../components/copy";
import { CopyValue } from "../../components/detail";
import { SheetErrorBoundary } from "../../components/ErrorBoundary";
import { Sheet } from "../../components/sheet";
import { summaryMark } from "../../components/stepSummary";
import { shortId } from "../../contacts/model";
import { formatSignExpiry, hasReturnAnswer, signErrorText, SignFlow, signFlowFor, signWarningText } from "../../dashpay/sign";
import { identityShortfall } from "../../dashpay/topup";
import { useDisplay } from "../../format/display";
import { useUi } from "../../app/ui";
import { useT } from "../../i18n";
import { bootAgain } from "../../network/switch";
import { useModel } from "../../onboarding/model";
import { GrantSheet } from "../tools/common";
import { IdentityTopUp } from "./TopUpSheet";

function SignHeader({ flow }: { flow: SignFlow }) {
  const t = useT();
  const backend = useBackend();
  const { sheet, returnsTo } = flow;
  const owner = useQuery({
    queryKey: ["app-sign-owner", flow.walletId, sheet?.appOwner] as const,
    queryFn: () => backend.identityFind(flow.walletId, sheet!.appOwner!),
    enabled: Boolean(sheet?.appOwner),
    retry: false,
    staleTime: 300_000,
  });
  if (!sheet?.appId && returnsTo === null) return null;
  return (
    <div className="connect-app" data-testid="sign-header">
      {sheet?.appId && (
        <>
          <div className="connect-app-id">
            <span className="detail-label">{t("dashpay.sign.appId")}</span>
            <span className="connect-app-id-value">
              <bdi dir="ltr" className="mono" data-testid="sign-app-id">
                {sheet.appId}
              </bdi>
              <CopyIconButton text={sheet.appId} label={t("dashpay.sign.copyAppId")} size={16} />
            </span>
          </div>
          {sheet.appOwner && (
            <p className="connect-owner" data-testid="sign-app-owner">
              <span className="detail-label">{t("dashpay.sign.appOwner")}</span>
              <span className="connect-owner-value">
                {owner.isPending ? (
                  t("dashpay.connect.app.ownerLoading")
                ) : owner.data?.names[0] ? (
                  <bdi className="verbatim" dir="ltr">@{owner.data.names[0]}</bdi>
                ) : (
                  <bdi className="verbatim" dir="ltr">{shortId(sheet.appOwner)}</bdi>
                )}
              </span>
            </p>
          )}
        </>
      )}
      {returnsTo !== null && (
        <p className="field-hint" data-testid="sign-returns-to">
          {t("dashpay.sign.returnsTo", { host: returnsTo })}
        </p>
      )}
    </div>
  );
}

function FieldRows({ fields, testId, item }: { fields: SignField[]; testId: string; item?: SignItem }) {
  if (fields.length === 0) return null;
  return (
    <dl className="detail-list connect-terms" data-testid={testId}>
      {fields.map((f, i) => {
        const { label, value } = signField(f, item);
        return (
          <div key={`${f.label}-${i}`} className="detail-row">
            <dt className="detail-label">{label}</dt>
            <dd className={f.mono ? "detail-value mono" : "detail-value"}>
              <bdi dir={f.mono ? "ltr" : "auto"}>{value}</bdi>
            </dd>
          </div>
        );
      })}
    </dl>
  );
}

function ItemCard({ item, index }: { item: SignItem; index: number }) {
  return (
    <li className="sign-item" data-testid="sign-item" data-index={index}>
      <p className="sign-item-heading">{signText(item.heading)}</p>
      {item.warning && (
        <p className="sheet-warning" role="note" data-testid="sign-item-warning">
          {signText(item.warning)}
        </p>
      )}
      <FieldRows item={item} fields={item.fields} testId={`sign-item-fields-${index}`} />
    </li>
  );
}

function ReviewStep({ flow, network }: { flow: SignFlow; network: NetworkInfo }) {
  const t = useT();
  const keysFirst = useKeysFirst(flow.walletId);
  const backend = useBackend();
  const shown = useDisplay(network);
  const amount = (duffs: number) => `${shown.exact(duffs)} ${shown.name}`;
  const discreet = useUi((s) => s.discreet);
  const balance = discreet ? shown.masked : amount;
  const sheet = flow.sheet!;
  const summary = signText(sheet.summary);
  const who = sheet.username ? `@${sheet.username} (${shortId(sheet.identity)})` : shortId(sheet.identity);
  return (
    <form
      className="connect-form"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void flow.approve();
      }}
    >
      <p className="sign-summary" data-testid="sign-summary" {...summaryMark(summary, "", undefined, onlyAmount(summary, sheet.summaryAmount))}>
        {summary}
      </p>
      {sheet.warnings.length > 0 && (
        <div className="sign-warnings" data-testid="sign-warnings">
          {sheet.warnings.map((w) => (
            <p key={w} className="sheet-warning" role="note" data-testid={`sign-warning-${w}`}>
              {signWarningText(w, sheet.userFeeIncrease)}
            </p>
          ))}
        </div>
      )}
      <dl className="detail-list connect-terms" data-testid="sign-meta">
        <div className="detail-row">
          <dt className="detail-label">{t("dashpay.sign.signingAs")}</dt>
          <dd className="detail-value" data-testid="sign-identity">
            <bdi className="verbatim" dir="ltr">{who}</bdi>
          </dd>
        </div>
        <div className="detail-row">
          <dt className="detail-label">{t("dashpay.sign.signingKey")}</dt>
          <dd className="detail-value mono" data-testid="sign-key">
            {t("dashpay.sign.signingKeyValue", {
              id: String(sheet.signingKey.keyId),
              purpose: sheet.signingKey.purpose,
              level: sheet.signingKey.securityLevel,
            })}
          </dd>
        </div>
        {sheet.userFeeIncrease > 0 && (
          <div className="detail-row">
            <dt className="detail-label">{t("dashpay.sign.feeIncrease")}</dt>
            <dd className="detail-value" data-testid="sign-fee-increase">
              {t("dashpay.sign.feeIncreaseValue", { percent: String(sheet.userFeeIncrease) })}
            </dd>
          </div>
        )}
        <div className="detail-row">
          <dt className="detail-label">{t("dashpay.sign.expiresAt")}</dt>
          <dd className="detail-value" data-testid="sign-expires">
            {formatSignExpiry(sheet.expiresAtSecs, backend.locale)}
          </dd>
        </div>
      </dl>
      {sheet.fields.length > 0 && (
        <div className="connect-asks">
          <p className="connect-asks-title">{t("dashpay.sign.details")}</p>
          <FieldRows fields={sheet.fields} testId="sign-fields" />
        </div>
      )}
      {sheet.items.length > 0 && (
        <div className="connect-asks">
          <p className="connect-asks-title">{t("dashpay.sign.actions")}</p>
          <ul className="sign-items" data-testid="sign-items">
            {sheet.items.map((item, i) => (
              <ItemCard key={`${item.heading}-${i}`} item={item} index={i} />
            ))}
          </ul>
        </div>
      )}
      <details className="sign-raw" open={!sheet.descriptionComplete} data-testid="sign-raw">
        <summary data-testid="sign-raw-toggle">{t("dashpay.sign.rawFields")}</summary>
        <p className="field-hint">{t("dashpay.sign.rawFieldsHint")}</p>
        <pre className="sign-raw-json mono" data-testid="sign-raw-json" tabIndex={0} aria-label={t("dashpay.sign.rawFields")}>
          {sheet.rawFieldsJson}
        </pre>
      </details>
      {flow.actionError !== null && (
        <p className="form-problem" role="alert" data-testid="sign-action-error">
          {signErrorText(flow.actionError, network.dirName, balance)}
        </p>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" type="button" data-testid="sign-deny" disabled={flow.busy} onClick={() => void flow.deny()}>
          {t("dashpay.sign.deny")}
        </DashButton>
        <DashButton variant="filledBlue" size="large" type="submit" data-testid="sign-approve" arm disabled={flow.busy || keysFirst !== null} why={keysFirst}>
          {t("dashpay.sign.approve")}
        </DashButton>
      </div>
    </form>
  );
}

function EndActions({ flow, primary, noReturn }: { flow: SignFlow; primary?: ReactNode; noReturn?: boolean }) {
  const t = useT();
  return (
    <div className="sheet-actions">
      <DashButton variant="tintedGray" size="large" data-testid="sign-close" disabled={flow.busy} onClick={() => flow.close()}>
        {t("dashpay.sign.close")}
      </DashButton>
      {primary}
      {flow.returnsTo !== null && !noReturn && (
        <DashButton variant="filledBlue" size="large" data-testid="sign-return" disabled={flow.busy} onClick={() => void flow.returnToApp()}>
          <span className="dash-button-label-cut">{t("dashpay.sign.return", { host: flow.returnsTo })}</span>
        </DashButton>
      )}
    </div>
  );
}

function Body({
  flow,
  network,
  onSwitchWallet,
}: {
  flow: SignFlow;
  network: NetworkInfo;
  onSwitchWallet: (walletId: string) => void;
}) {
  const t = useT();
  const shown = useDisplay(network);
  const amount = (duffs: number) => `${shown.exact(duffs)} ${shown.name}`;
  const discreet = useUi((s) => s.discreet);
  const balance = discreet ? shown.masked : amount;
  const returnFailed = flow.returnFailed && flow.returnsTo !== null && (
    <p className="form-problem" role="alert" data-testid="sign-return-failed">
      {t("dashpay.sign.err.returnFailed", { host: flow.returnsTo })}
    </p>
  );

  switch (flow.phase) {
    case "loading":
      return (
        <div className="connect-loading" role="status" data-testid="sign-loading">
          <span className="spinner" aria-hidden="true" />
          <span>{t(flow.waitingForNetwork ? "shell.sync.items.network" : "dashpay.sign.loading")}</span>
        </div>
      );
    case "sheet":
      return <ReviewStep flow={flow} network={network} />;
    case "signing":
    case "retrying":
      return (
        <div className="connect-loading" role="status" data-testid="sign-signing">
          <span className="spinner" aria-hidden="true" />
          <span>{t("dashpay.sign.signing")}</span>
        </div>
      );
    case "broadcastFailed":
      return (
        <>
          <p className="form-problem" role="alert" data-testid="sign-broadcast-failed" data-again={flow.retryFailed || undefined}>
            {flow.actionError !== null ? signErrorText(flow.actionError, network.dirName, balance) : t("dashpay.sign.err.broadcastFailed")}
          </p>
          <EndActions
            flow={flow}
            noReturn
            primary={
              <DashButton variant="filledBlue" size="large" data-testid="sign-retry" disabled={flow.busy} onClick={() => void flow.retryBroadcast()}>
                {t("dashpay.sign.retryBroadcast")}
              </DashButton>
            }
          />
        </>
      );
    case "done":
      return (
        <>
          <p className="topup-title" role="status" data-testid="sign-done">
            {t("dashpay.sign.done")}
          </p>
          {flow.done && (
            <div className="sign-txid" data-testid="sign-txid">
              <span className="detail-label">{t("dashpay.sign.txId")}</span>
              <CopyValue value={flow.done.transactionId} action={t("dashpay.sign.copyTxId")} mono line ltr describe />
            </div>
          )}
          {returnFailed}
          <EndActions flow={flow} />
        </>
      );
    case "denied":
      return (
        <>
          <p className="sheet-text" role="status" data-testid="sign-denied">
            {t("dashpay.sign.denied")}
          </p>
          {returnFailed}
          <EndActions flow={flow} />
        </>
      );
    case "wrongWallet": {
      const target = flow.wrongWallet!;
      return (
        <>
          <p className="form-problem" role="alert" data-testid="sign-wrong-wallet">
            {signErrorText(flow.error, network.dirName, balance)}
          </p>
          <div className="sheet-actions">
            <DashButton variant="tintedGray" size="large" data-testid="sign-deny" disabled={flow.busy} onClick={() => void flow.deny()}>
              {t("dashpay.sign.deny")}
            </DashButton>
            <DashButton variant="filledBlue" size="large" data-testid="sign-switch-wallet" disabled={flow.busy} onClick={() => onSwitchWallet(target.walletId)}>
              <span className="dash-button-label-cut">{t("dashpay.sign.switchWallet", { wallet: target.walletName })}</span>
            </DashButton>
          </div>
        </>
      );
    }
    case "refused":
      return (
        <>
          <p className="form-problem" role="alert" data-testid="sign-refusal">
            {signErrorText(flow.error, network.dirName, balance)}
          </p>
          {returnFailed}
          <EndActions
            flow={flow}
            noReturn={!hasReturnAnswer(flow.error)}
            primary={
              flow.canRetryLoad ? (
                <DashButton variant="filledBlue" size="large" data-testid="sign-retry-load" disabled={flow.busy} onClick={() => void flow.load()}>
                  {t("dashpay.sign.tryAgain")}
                </DashButton>
              ) : undefined
            }
          />
        </>
      );
  }
}

function AppSignSheetContent({
  flow,
  walletId,
  network,
  onSwitchWallet,
}: {
  flow: SignFlow;
  walletId: string;
  network: NetworkInfo;
  onSwitchWallet: (walletId: string) => void;
}) {
  const t = useT();
  const [dismissed, setDismissed] = useState<unknown>(null);
  const shortfall = (flow.phase === "sheet" || flow.phase === "broadcastFailed") && flow.actionError !== dismissed ? identityShortfall(flow.actionError) : null;
  return (
    <>
      <Sheet title={t("dashpay.sign.title")} width="medium" testId="sign-sheet" grants={flow.grants} closable={flow.closable} onClose={() => flow.close()}>
        <div className="sign-body" data-testid="sign-body" data-phase={flow.phase}>
          <SignHeader flow={flow} />
          <Body flow={flow} network={network} onSwitchWallet={onSwitchWallet} />
        </div>
      </Sheet>
      <GrantSheet grants={flow.grants} />
      {flow.sheet !== null && shortfall !== null && (
        <IdentityTopUp
          walletId={walletId}
          identity={flow.sheet.identity}
          network={network}
          shortfall={shortfall}
          onClose={(applied) => {
            setDismissed(flow.actionError);
            if (applied) flow.clearActionError();
          }}
          onReceive={() => flow.close()}
        />
      )}
    </>
  );
}

export function AppSignSheet({
  walletId,
  linkId,
  returnsTo,
  network,
  onSwitchWallet,
  onClose,
}: {
  walletId: string;
  linkId: string;
  returnsTo: string | null;
  network: NetworkInfo;
  onSwitchWallet: (walletId: string) => void;
  onClose: () => void;
}) {
  const backend = useBackend();
  const client = useQueryClient();
  const lockGuard = useVaultLockGuard();
  const [flow] = useState(() => signFlowFor(backend, walletId, linkId, returnsTo, onClose));
  const sync = useSyncStatus().raw;
  const dashpaySync = useQuery({ queryKey: dashpayKeys.syncInfo(walletId), queryFn: () => backend.dashpaySyncStatus(walletId), retry: false });
  const networkReady = sync !== undefined && !awaitsMasternodes(sync, dashpaySync.data?.quorumSource);
  useModel(flow);
  useEffect(() => {
    flow.attach();
    flow.rebind(backend, walletId, onClose);
    flow.setNetworkReady(networkReady);
    flow.ensureLoaded(networkReady);
  }, [flow, backend, walletId, onClose, networkReady]);
  useEffect(() => () => flow.stop(), [flow]);
  const reloadBusy = useRef(false);
  const reloadWindow = () => {
    if (reloadBusy.current) return;
    reloadBusy.current = true;
    const go = () => void bootAgain().catch(() => location.reload());
    if (!lockGuard) {
      go();
      reloadBusy.current = false;
      return;
    }
    void lockGuard
      .beforeReload()
      .then((ok) => {
        if (ok) go();
      })
      .finally(() => {
        reloadBusy.current = false;
      });
  };
  return (
    <SheetErrorBoundary
      scope="sheet:appSign"
      resetKeys={[walletId, linkId, flow.phase]}
      onAutoReset={() => void client.invalidateQueries({ queryKey: ["app-sign-owner", walletId] })}
      onReload={() => client.invalidateQueries({ queryKey: ["app-sign-owner", walletId] })}
      onClose={flow.closable ? () => flow.close() : null}
      onReloadWindow={!flow.closable ? reloadWindow : null}
    >
      <AppSignSheetContent flow={flow} walletId={walletId} network={network} onSwitchWallet={onSwitchWallet} />
    </SheetErrorBoundary>
  );
}
