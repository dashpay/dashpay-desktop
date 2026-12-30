// "Sign in to an app" (DashPay App Connect): what the app claims to be and asks for, the identity
// to sign in as, the keys and funding limit, then Approve or Deny; progress, the answer, and the
// way back to the app. The flow is dashpay/connect.ts. The app's name is its own claim, so it is
// never styled as trusted.

import { summaryMark } from "../../components/stepSummary";
import { useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type { ConnectBinding, ConnectGroup, NetworkInfo } from "../../api/generated/types";
import { hasCode } from "../../api/backend";
import { useBackend, useSyncStatus } from "../../api/queries";
import { dashpayKeys } from "../../dashpay/queries";
import { awaitsMasternodes } from "../../format/syncItems";
import { resetAppConnectQueries } from "../../app/retryQueries";
import { useVaultLockGuard } from "../../app/vaultLockGuard";
import { useKeysFirst } from "../../app/useKeysFirst";
import { DashButton } from "../../components/basics";
import { CopyIconButton } from "../../components/copy";
import { CopyValue } from "../../components/detail";
import { SheetErrorBoundary } from "../../components/ErrorBoundary";
import { SelectMenu } from "../../components/SelectMenu";
import { useCompact } from "../../app/layout";
import { DateField } from "../../components/DateField";
import { Sheet } from "../../components/sheet";
import { bootAgain } from "../../network/switch";
import {
  bindingText,
  cannotText,
  CONNECT_STEPS,
  ConnectFlow,
  appClaim,
  appName,
  connectErrorText,
  criticalText,
  EXPIRY_PRESET_DAYS,
  expiryPresetLabel,
  formatExpiryDate,
  limitText,
  maxCustomExpiryDate,
  minCustomExpiryDate,
  tokenCostText,
  type ConnectStepsState,
} from "../../dashpay/connect";
import { platformAmount } from "../../dashpay/profile";
import { identityShortfall } from "../../dashpay/topup";
import { useDisplay } from "../../format/display";
import { useUi } from "../../app/ui";
import { shortId } from "../../contacts/model";
import { useT } from "../../i18n";
import { useModel } from "../../onboarding/model";
import { GrantSheet } from "../tools/common";
import { IdentityTopUp } from "./TopUpSheet";

function AppHeader({ flow, walletConnect }: { flow: ConnectFlow; walletConnect?: { host: string; verified: boolean } }) {
  const t = useT();
  const { sheet, returnsTo } = flow;
  const backend = useBackend();
  const owner = useQuery({
    queryKey: ["app-connect-owner", flow.walletId, sheet?.appOwner] as const,
    queryFn: () => backend.identityFind(flow.walletId, sheet!.appOwner),
    enabled: sheet !== null,
    retry: false,
    staleTime: 300_000,
  });
  return (
    <div className="connect-app" data-testid="connect-app">
      {sheet && (
        <>
          <p className="connect-claim" data-testid="connect-claim">
            {appClaim(sheet.label)}
          </p>
          {flow.phase === "sheet" && (
            <p className="sheet-text" data-testid="connect-unverified">
              {t("dashpay.connect.app.unverified")}
            </p>
          )}
          <p className="connect-owner" data-testid="connect-owner">
            <span className="detail-label">{t("dashpay.connect.app.owner")}</span>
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
          <div className="connect-app-id">
            <span className="detail-label">{t("dashpay.connect.app.id")}</span>
            <span className="connect-app-id-value">
              <bdi dir="ltr" className="mono" data-testid="connect-app-id">
                {sheet.appId}
              </bdi>
              <CopyIconButton text={sheet.appId} label={t("dashpay.connect.app.copyId")} size={16} />
            </span>
          </div>
        </>
      )}
      {walletConnect ? (
        <p className="field-hint" data-testid="connect-walletconnect-origin">
          {t(walletConnect.verified ? "dashpay.connect.walletConnectOriginVerified" : "dashpay.connect.walletConnectOrigin", { host: walletConnect.host })}
        </p>
      ) : returnsTo !== null && (
        <p className="field-hint" data-testid="connect-returns-to">
          {t("dashpay.connect.returnsTo", { host: returnsTo })}
        </p>
      )}
    </div>
  );
}

export function GroupDetails({ group }: { group: ConnectGroup }) {
  const t = useT();
  // Ids, each on one line (a phone elides its middle) with its copy, so every one can be read and copied whole;
  // a document type or a token names itself over its contract's id. A kind with none has no row.
  const copyContract = t("dashpay.connect.group.copyContract");
  const rows: [string, string, string, { id: string; name?: string }[]][] = [
    ["owner", t("dashpay.connect.group.owner"), t("dashpay.connect.group.copyOwner"), [{ id: group.owner }]],
    ["admins", t("dashpay.connect.group.admins"), t("dashpay.connect.group.copyAdmin"), group.admins.map((id) => ({ id }))],
    ["contracts", t("dashpay.connect.group.contracts"), copyContract, group.contracts.map((id) => ({ id }))],
    ["documentTypes", t("dashpay.connect.group.documentTypes"), copyContract, group.documentTypes.map((d) => ({ id: d.contract, name: d.documentType }))],
    ["tokens", t("dashpay.connect.group.tokens"), copyContract, group.tokens.map((k) => ({ id: k.contract, name: t("dashpay.connect.group.position", { position: String(k.position) }) }))],
  ];
  return (
    <dl className="connect-group" data-testid="connect-group">
      {rows
        .filter(([, , , items]) => items.length > 0)
        .map(([key, label, copy, items]) => (
          <div key={key} className="connect-group-row" data-testid={`connect-group-${key}`}>
            <dt className="field-hint">{label}</dt>
            {items.map(({ id, name }) => (
              <GroupId key={`${name ?? ""}${id}`} id={id} name={name} copy={copy} />
            ))}
          </div>
        ))}
    </dl>
  );
}

/** One id of a group with its copy, described by what it copies: several alike copies share a row. */
function GroupId({ id, name, copy }: { id: string; name?: string; copy: string }) {
  const nameId = useId();
  return (
    <dd className="connect-group-id">
      {name !== undefined && (
        <span className="connect-group-name" id={nameId}>
          {name}
        </span>
      )}
      <CopyValue value={id} action={copy} mono line ltr describe describedBy={name !== undefined ? nameId : undefined} />
    </dd>
  );
}

function BindingRow({ flow, binding }: { flow: ConnectFlow; binding: ConnectBinding }) {
  const t = useT();
  const { scope } = binding;
  const critical = criticalText(binding);
  const tokenCost = tokenCostText(binding);
  const contract = scope.kind === "contract" || scope.kind === "documentType" ? scope.contract : null;
  return (
    <li className="connect-binding" data-testid="connect-binding" data-index={binding.index} data-primary={binding.primary || undefined}>
      <label className="check-row">
        <input
          type="checkbox"
          data-testid="connect-binding-check"
          checked={flow.selected(binding)}
          disabled={binding.primary || !flow.editable}
          onChange={() => flow.toggle(binding)}
        />
        <span>{bindingText(binding)}</span>
      </label>
      {contract !== null && (
        <span className="connect-binding-detail">
          <CopyValue value={contract} action={t("dashpay.connect.group.copyContract")} mono line ltr describe />
        </span>
      )}
      {scope.kind === "group" && <GroupDetails group={scope.group} />}
      {scope.kind === "profile" && (
        <p className="sheet-warning connect-key-note" role="note" data-testid="connect-profile-note">
          {t("dashpay.connect.profileNote")}
        </p>
      )}
      {critical !== null && (
        <p className="sheet-warning connect-critical" role="note" data-testid="connect-critical">
          {critical}
        </p>
      )}
      {tokenCost !== null && (
        <div className="sheet-warning connect-key-note" role="note" data-testid="connect-token-cost">
          <p>{tokenCost.text}</p>
          {tokenCost.charges.length > 0 && (
            <ul className="connect-token-lines" role="list">
              {tokenCost.charges.map((line, i) => (
                <li key={i} data-testid="connect-token-line">
                  {line}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </li>
  );
}

function SheetStep({ flow, network }: { flow: ConnectFlow; network: NetworkInfo }) {
  const t = useT();
  const backend = useBackend();
  const shown = useDisplay(network);
  const amount = (duffs: number) => `${shown.exact(duffs)} ${shown.name}`;
  const discreet = useUi((s) => s.discreet);
  const balance = discreet ? shown.masked : amount;
  const id = useId();
  const keysFirst = useKeysFirst(flow.walletId);
  const sheet = flow.sheet!;
  const limitProblem = flow.limitValid() ? null : t("dashpay.connect.limitInvalid", { max: limitText(sheet.maxFundingLimit) });
  const expiryProblem = flow.expiryProblem(backend.locale);
  const selectedExpiry = flow.expiresAtMs();
  return (
    <form
      className="connect-form"
      {...summaryMark(flow.quote ? t("components.pinStep.signIn", { amount: platformAmount(flow.quote.budgets.reduce((sum, b) => sum + BigInt(b), 0n), amount) }) : t("components.pinStep.signInNoLimit"), t("components.pinStep.tail.signIn", { who: appName(sheet) }))}
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void flow.approve();
      }}
    >
      {flow.planChanged && (
        <p className="form-problem" role="status" data-testid="connect-plan-changed">
          {t("dashpay.connect.planChanged")}
        </p>
      )}
      <div className="form-field">
        <span id={`${id}-sign-in-as`}>{t("dashpay.connect.signInAs")}</span>
        <SelectMenu
          className="verbatim"
          testId="connect-identity"
          label={t("dashpay.connect.signInAs")}
          labelledBy={`${id}-sign-in-as`}
          value={flow.identity ?? ""}
          options={sheet.identities.map((i) => ({ value: i.identity, label: i.username }))}
          disabled={!flow.editable}
          onChange={flow.setIdentity}
        />
      </div>
      <div className="connect-asks">
        <p className="connect-asks-title" id={`${id}-asks`}>
          {t("dashpay.connect.asks")}
        </p>
        <ul className="connect-bindings" aria-labelledby={`${id}-asks`} data-testid="connect-bindings">
          {sheet.bindings.map((b) => (
            <BindingRow key={b.index} flow={flow} binding={b} />
          ))}
          {sheet.encryption && (
            <li className="connect-binding" data-testid="connect-encryption">
              <span className="check-row">
                <input type="checkbox" checked disabled aria-label={t("dashpay.connect.grant.encryption")} />
                <span aria-hidden="true">{t("dashpay.connect.grant.encryption")}</span>
              </span>
            </li>
          )}
        </ul>
      </div>
      <p className="sheet-text" data-testid="connect-cannot">
        {cannotText(sheet)}
      </p>
      <label className="form-field">
        {t("dashpay.connect.limit")}
        <input
          data-testid="connect-limit"
          inputMode="decimal"
          spellCheck={false}
          autoComplete="off"
          value={flow.limit}
          disabled={!flow.editable}
          aria-invalid={limitProblem !== null}
          aria-describedby={`${id}-limit-hint ${id}-limit-problem`}
          onChange={(e) => flow.setLimit(e.target.value)}
        />
      </label>
      <p className="field-hint" id={`${id}-limit-hint`}>
        {t("dashpay.connect.limitHint")}
      </p>
      <p className="form-problem" id={`${id}-limit-problem`} role="alert" data-testid="connect-limit-problem">
        {limitProblem}
      </p>
      <div className="form-field connect-expiry-field">
        <span id={`${id}-expiry-label`}>{t("dashpay.connect.expiry")}</span>
        <div
          className="segmented connect-expiry-presets"
          role="group"
          aria-labelledby={`${id}-expiry-label`}
          data-testid="connect-expiry-presets"
        >
          {EXPIRY_PRESET_DAYS.map((days) => (
            <button
              key={days}
              type="button"
              className="segment"
              data-testid={`connect-expiry-preset-${days}`}
              aria-pressed={flow.expiryMode === days}
              disabled={!flow.editable}
              onClick={() => flow.setExpiryPreset(days)}
            >
              {expiryPresetLabel(days)}
            </button>
          ))}
          <button
            type="button"
            className="segment"
            data-testid="connect-expiry-preset-custom"
            aria-pressed={flow.expiryMode === "custom"}
            disabled={!flow.editable}
            onClick={() => flow.selectCustomExpiry()}
          >
            {t("dashpay.connect.expiryPreset.custom")}
          </button>
        </div>
        {flow.expiryMode === "custom" && (
          // A window's label focuses its date input; a phone's field opens a sheet, which a label
          // must not hold.
          <ExpiryField className="form-field connect-expiry-custom">
            <span id={`${id}-expiry-label`}>{t("dashpay.connect.expiryCustomLabel")}</span>
            <DateField
              label={t("dashpay.connect.expiryCustomLabel")}
              labelledBy={`${id}-expiry-label`}
              testId="connect-expiry-date"
              min={minCustomExpiryDate(sheet.blockTimeMs)}
              max={maxCustomExpiryDate(sheet.maxExpiresAtMs)}
              value={flow.customExpiryDate}
              disabled={!flow.editable}
              invalid={expiryProblem !== null}
              describedBy={`${id}-expiry-problem`}
              onChange={(v) => flow.setCustomExpiryDate(v)}
            />
          </ExpiryField>
        )}
      </div>
      <p className="form-problem" id={`${id}-expiry-problem`} role="alert" data-testid="connect-expiry-problem">
        {expiryProblem}
      </p>
      <dl className="detail-list connect-terms">
        {flow.quote && (
          <div className="detail-row">
            <dt className="detail-label">{t("dashpay.connect.limit")}</dt>
            <dd className="detail-value mono" data-testid="connect-limit-confirm">
              {platformAmount(flow.quote.budgets.reduce((sum, b) => sum + BigInt(b), 0n), amount)}
            </dd>
          </div>
        )}
        <div className="detail-row">
          <dt className="detail-label">{t("dashpay.connect.expiry")}</dt>
          <dd className="detail-value" data-testid="connect-expiry">
            {selectedExpiry !== null ? formatExpiryDate(selectedExpiry, backend.locale) : "—"}
          </dd>
        </div>
      </dl>
      {flow.quoteError !== null ? (
        <div className="connect-quote-problem">
          <p className="form-problem" role="alert" data-testid="connect-quote-error">
            {connectErrorText(flow.quoteError, network.dirName, balance)}
          </p>
          {flow.quote === null && (
            <DashButton variant="tintedBlue" size="small" type="button" data-testid="connect-quote-retry" disabled={flow.busy} onClick={() => flow.retryQuote()}>
              {t("dashpay.connect.retryQuote")}
            </DashButton>
          )}
        </div>
      ) : (
        <p className="sheet-text" role="status" data-testid="connect-fee">
          {flow.quote ? t("dashpay.connect.fee", { amount: platformAmount(flow.quote.fee, amount) }) : flow.quoting && <span className="spinner" aria-hidden="true" />}
        </p>
      )}
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" type="button" data-testid="connect-deny" disabled={flow.busy} onClick={() => void flow.deny()}>
          {t("dashpay.connect.deny")}
        </DashButton>
        <DashButton variant="filledBlue" size="large" type="submit" data-testid="connect-approve" arm disabled={flow.busy || flow.quoting || flow.quote === null || limitProblem !== null || expiryProblem !== null || keysFirst !== null} why={keysFirst}>
          {t("dashpay.connect.approve")}
        </DashButton>
      </div>
    </form>
  );
}

/** The approval's live steps, driven by engine `appConnectProgress` events. */
export function ConnectSteps({ steps }: { steps: ConnectStepsState }) {
  const t = useT();
  const label = { keys: t("dashpay.connect.step.keys"), confirm: t("dashpay.connect.step.confirm"), send: t("dashpay.connect.step.send") };
  const active = CONNECT_STEPS.find((s) => steps[s] === "active");
  return (
    <ol className="connect-steps" aria-live="polite" data-testid="connect-steps" data-step={active}>
      {CONNECT_STEPS.map((s) => {
        const state = steps[s];
        return (
          <li key={s} className="connect-step" data-testid={`connect-step-${s}`} data-state={state} data-current={state === "active" || undefined} aria-current={state === "active" ? "step" : undefined}>
            <span className="connect-step-mark" aria-hidden="true">
              {state === "active" ? <span className="spinner" /> : state === "done" ? "✓" : "○"}
            </span>
            <span>{label[s]}</span>
          </li>
        );
      })}
    </ol>
  );
}

/** Return to the app (when the request came with a return link, and it has an answer to carry) and Close. */
function EndActions({ flow, primary, noReturn, walletConnect }: { flow: ConnectFlow; primary?: ReactNode; noReturn?: boolean; walletConnect?: { host: string; verified: boolean } }) {
  const t = useT();
  return (
    <div className="sheet-actions">
      <DashButton variant="tintedGray" size="large" data-testid="connect-close" disabled={flow.busy} onClick={() => flow.close()}>
        {t("dashpay.connect.close")}
      </DashButton>
      {primary}
      {flow.returnsTo !== null && !noReturn && !walletConnect && (
        <DashButton variant="filledBlue" size="large" data-testid="connect-return" disabled={flow.busy} onClick={() => void flow.returnToApp()}>
          <span className="dash-button-label-cut">{t("dashpay.connect.return", { host: flow.returnsTo })}</span>
        </DashButton>
      )}
    </div>
  );
}

function Body({ flow, network, walletConnect }: { flow: ConnectFlow; network: NetworkInfo; walletConnect?: { host: string; verified: boolean } }) {
  const t = useT();
  const shown = useDisplay(network);
  const amount = (duffs: number) => `${shown.exact(duffs)} ${shown.name}`;
  const discreet = useUi((s) => s.discreet);
  const balance = discreet ? shown.masked : amount;
  const returnFailed = flow.returnFailed && flow.returnsTo !== null && (
    <p className="form-problem" role="alert" data-testid="connect-return-failed">
      {t("dashpay.connect.err.returnFailed", { host: flow.returnsTo })}
    </p>
  );
  switch (flow.phase) {
    case "loading":
      return (
        <div className="connect-loading" role="status" data-testid="connect-loading">
          <span className="spinner" aria-hidden="true" />
          <span>{t(flow.waitingForNetwork ? "shell.sync.items.network" : "dashpay.connect.loading")}</span>
        </div>
      );
    case "refused":
      return (
        <>
          <p className="form-problem" role="alert" data-testid="connect-refusal">
            {connectErrorText(flow.error, network.dirName, balance)}
          </p>
          {!walletConnect && returnFailed}
          <EndActions
            flow={flow}
            walletConnect={walletConnect}
            noReturn={hasCode(flow.error, "connect.answered") || flow.retryableLoad}
            primary={flow.retryableLoad ? (
              <DashButton variant="filledBlue" size="large" data-testid="connect-load-retry" onClick={() => flow.retryLoad()}>
                {t("dashpay.connect.retryQuote")}
              </DashButton>
            ) : undefined}
          />
        </>
      );
    case "sheet":
      return <SheetStep flow={flow} network={network} />;
    case "approving":
    case "sending":
      return <ConnectSteps steps={flow.steps} />;
    case "sendFailed":
      return (
        <>
          <p className="form-problem" role="alert" data-testid="connect-send-failed" data-again={flow.retryFailed || undefined}>
            {t("dashpay.connect.sendFailed")}
          </p>
          <EndActions
            flow={flow}
            walletConnect={walletConnect}
            noReturn
            primary={
              <DashButton variant="filledBlue" size="large" data-testid="connect-retry" onClick={() => void flow.retrySend()}>
                {t("dashpay.connect.retrySend")}
              </DashButton>
            }
          />
        </>
      );
    case "done":
      return (
        <>
          <p className="topup-title" role="status" data-testid="connect-done">
            {t("dashpay.connect.done", { label: flow.sheet ? appName(flow.sheet) : "" })}
          </p>
          {!walletConnect && returnFailed}
          <EndActions flow={flow} walletConnect={walletConnect} />
        </>
      );
    case "denied":
      return (
        <>
          <p className="sheet-text" role="status" data-testid="connect-denied">
            {t(flow.attempted ? "dashpay.connect.deniedAfterApprove" : "dashpay.connect.denied")}
          </p>
          {!walletConnect && returnFailed}
          <EndActions flow={flow} walletConnect={walletConnect} />
        </>
      );
  }
}

function AppConnectSheetContent({
  flow,
  walletId,
  walletConnect,
  network,
}: {
  flow: ConnectFlow;
  walletId: string;
  walletConnect?: { host: string; verified: boolean };
  network: NetworkInfo;
}) {
  const t = useT();
  const [dismissed, setDismissed] = useState<unknown>(null);
  const shortfall = flow.phase === "sheet" && flow.quoteError !== dismissed ? identityShortfall(flow.quoteError) : null;
  return (
    <>
      <Sheet title={t("dashpay.connect.title")} width="medium" testId="connect-sheet" grants={flow.grants} closable={flow.closable} onClose={() => flow.close()}>
        <div className="connect-body" data-testid="connect-body" data-phase={flow.phase}>
          <AppHeader flow={flow} walletConnect={walletConnect} />
          <Body flow={flow} network={network} walletConnect={walletConnect} />
        </div>
      </Sheet>
      <GrantSheet grants={flow.grants} />
      {flow.identity !== null && shortfall !== null && (
        <IdentityTopUp
          walletId={walletId}
          identity={flow.identity}
          network={network}
          shortfall={shortfall}
          onClose={(applied) => {
            setDismissed(flow.quoteError);
            if (applied) flow.retryQuote();
          }}
          onReceive={() => flow.close()}
        />
      )}
    </>
  );
}

/** The sheet of the request `linkId`, for the wallet `walletId`; `onClose` once it closed.
 * Keeps `ConnectFlow` above the sheet error boundary so Try again preserves an in-flight approval
 * or send, phase transitions recover automatically onto the outcome, and Close always goes through
 * `flow.close()` when idle while never dismissing or denying an in-flight request. */
export function AppConnectSheet({
  walletId,
  linkId,
  returnsTo,
  walletConnect,
  network,
  onClose,
}: {
  walletId: string;
  linkId: string;
  returnsTo: string | null;
  walletConnect?: { host: string; verified: boolean };
  network: NetworkInfo;
  onClose: () => void;
}) {
  const backend = useBackend();
  const client = useQueryClient();
  const lockGuard = useVaultLockGuard();
  const [flow] = useState(() => new ConnectFlow(backend, walletId, linkId, returnsTo, onClose));
  const sync = useSyncStatus().raw;
  const dashpaySync = useQuery({ queryKey: dashpayKeys.syncInfo(walletId), queryFn: () => backend.dashpaySyncStatus(walletId), retry: false });
  const networkReady = sync !== undefined && !awaitsMasternodes(sync, dashpaySync.data?.quorumSource);
  useModel(flow);
  useEffect(() => {
    void flow.load(networkReady);
    return () => flow.stop();
  }, [flow]);
  useEffect(() => {
    flow.setNetworkReady(networkReady);
  }, [flow, networkReady]);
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
      scope="sheet:appConnect"
      resetKeys={[walletId, linkId, flow.phase]}
      onAutoReset={() => void resetAppConnectQueries(client, walletId)}
      onReload={() => resetAppConnectQueries(client, walletId)}
      onClose={flow.closable ? () => flow.close() : null}
      onReloadWindow={!flow.closable ? reloadWindow : null}
    >
      <AppConnectSheetContent flow={flow} walletId={walletId} network={network} walletConnect={walletConnect} />
    </SheetErrorBoundary>
  );
}

function ExpiryField({ className, children }: { className: string; children: ReactNode }) {
  return useCompact() ? <div className={className}>{children}</div> : <label className={className}>{children}</label>;
}
