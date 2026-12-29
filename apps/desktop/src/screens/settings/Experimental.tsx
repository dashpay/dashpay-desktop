import { useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { keys } from "../../api/queries";
import { device } from "../../app/device";
import { useCompact } from "../../app/layout";
import { ActionOnPhone, RegularOnly, SwitchRow } from "../../components/adaptive";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { useT } from "../../i18n";
import {
  EXPERIMENTAL_FEATURES,
  experimentalOverride,
  featureDefault,
  isExperimentalEnabled,
  networkOverrideCount,
  withExperimentalOverride,
  withoutNetworkOverrides,
  type ExperimentalFeatureId,
} from "../../settings/experimental";
import { Hint, Problem, SettingsCard } from "./parts";
import { useSavePrefs } from "./savePrefs";

const MAINNET_RISK_KEYS = {
  protxSending: "settings.experimental.risks.protxSending",
  sharedMasternodeSends: "settings.experimental.risks.sharedMasternodeSends",
  coinjoinConversions: "settings.experimental.risks.coinjoinConversions",
  identityToPlatformAddresses: "settings.experimental.risks.identityToPlatformAddresses",
  platformRegistration: "settings.experimental.risks.platformRegistration",
  platformContactPayment: "settings.experimental.risks.platformContactPayment",
  shieldedRemainderRecover: "settings.experimental.risks.shieldedRemainderRecover",
  ctxRequestPay: "settings.experimental.risks.ctxRequestPay",
} as const;

const MAINNET_INLINE_NOTES = {
  coinjoinConversions: "settings.experimental.notes.coinjoinConversions",
  identityToPlatformAddresses: "settings.experimental.notes.identityToPlatformAddresses",
} as const;

export function MainnetEnableSheet({
  featureLabel,
  riskText,
  problem,
  testId,
  onCancel,
  onConfirm,
}: {
  featureLabel: string;
  riskText: string;
  problem: string | null;
  testId: string;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const t = useT();
  const compact = useCompact();
  return (
    <Sheet title={t("settings.experimental.confirmTitle", { feature: featureLabel })} width="small" testId={testId} onClose={onCancel}>
      <p className="sheet-text">{riskText}</p>
      <Problem text={problem} testId={`${testId}-error`} />
      <div className="sheet-actions">
        <DashButton variant="tintedGray" data-autofocus={!compact || undefined} data-dismiss data-testid={`${testId}-cancel`} onClick={onCancel}>
          {t("common.cancel")}
        </DashButton>
        <DashButton variant="filledBlue" size={compact ? "large" : undefined} data-testid={`${testId}-confirm`} onClick={onConfirm}>
          {t("settings.experimental.confirmAction")}
        </DashButton>
      </div>
    </Sheet>
  );
}

export function invalidateExperimentalQueries(client: QueryClient) {
  void Promise.all([
    client.invalidateQueries({ queryKey: keys.dashpayAll }),
    client.invalidateQueries({ queryKey: ["platformMoveQuote"] }),
    client.invalidateQueries({ queryKey: ["platformFundQuote"] }),
    client.invalidateQueries({ queryKey: ["platformSendQuote"] }),
    client.invalidateQueries({ queryKey: ["sendRouteQuote"] }),
    client.invalidateQueries({ queryKey: ["shieldedQuote"] }),
    client.invalidateQueries({ queryKey: ["ctxGiftCards"] }),
    client.invalidateQueries({ queryKey: ["masternodes"] }),
    client.invalidateQueries({ queryKey: ["walletconnect"] }),
  ]);
}

export function ExperimentalCard({ network }: { network: NetworkInfo }) {
  const t = useT();
  const client = useQueryClient();
  const { prefs, save, problem } = useSavePrefs();
  const [confirming, setConfirming] = useState<ExperimentalFeatureId | null>(null);
  const overrides = networkOverrideCount(prefs, network);
  const isMainnet = network.kind === "mainnet";
  const hasEnabledMainnetOverride = isMainnet && EXPERIMENTAL_FEATURES.some((f) => !featureDefault(f.id, network.kind) && isExperimentalEnabled(prefs, network, f.id));

  useEffect(() => {
    setConfirming(null);
  }, [network.dirName]);

  const applyToggle = (feature: ExperimentalFeatureId, enabled: boolean) => {
    const experimentalOverrides = withExperimentalOverride(prefs.experimentalOverrides, network, feature, enabled);
    return save({ experimentalOverrides }).then((ok) => {
      if (ok) invalidateExperimentalQueries(client);
      return ok;
    });
  };

  const toggle = (feature: ExperimentalFeatureId, enabled: boolean, defaultOn: boolean) => {
    if (isMainnet && enabled && !defaultOn) {
      setConfirming(feature);
      return;
    }
    void applyToggle(feature, enabled);
  };

  const resetNetwork = () => {
    const experimentalOverrides = withoutNetworkOverrides(prefs.experimentalOverrides, network.dirName);
    void save({ experimentalOverrides }).then((ok) => {
      if (ok) invalidateExperimentalQueries(client);
    });
  };

  // A build that leaves the card out shows it while a feature is not at its default, on or off: it is the only
  // way back. The last one changed never takes the card from under the finger: it goes with the page.
  const offered = !!device.info.capabilities.experiments || overrides > 0;
  const [shown, setShown] = useState(offered);
  if (offered && !shown) setShown(true);
  if (!shown) return null;

  const riskKey = confirming && confirming in MAINNET_RISK_KEYS ? MAINNET_RISK_KEYS[confirming as keyof typeof MAINNET_RISK_KEYS] : "settings.experimental.risks.default";

  return (
    <>
      <SettingsCard title={t("settings.experimental.title")} testId="settings-experimental">
        <RegularOnly>
          <Hint>{t("settings.experimental.hint")}</Hint>
        </RegularOnly>
        {isMainnet && (
          <p className="settings-experimental-warning" role="note" data-testid="settings-experimental-mainnet-warning">
            {t("settings.experimental.mainnetWarning")}
          </p>
        )}
        {hasEnabledMainnetOverride && (
          <p className="settings-experimental-warning" role="status" data-testid="settings-experimental-active-warning">
            {t("settings.experimental.mainnetActiveWarning")}
          </p>
        )}
        <Problem text={problem} testId="settings-experimental-error" />
        {EXPERIMENTAL_FEATURES.map((feature) => {
          const enabled = isExperimentalEnabled(prefs, network, feature.id);
          const defaultOn = featureDefault(feature.id, network.kind);
          const override = experimentalOverride(prefs, network.dirName, feature.id);
          const overridden = override !== undefined && override !== defaultOn;
          const inlineNoteKey = isMainnet && feature.id in MAINNET_INLINE_NOTES ? MAINNET_INLINE_NOTES[feature.id as keyof typeof MAINNET_INLINE_NOTES] : null;
          return (
            <SwitchRow
              key={feature.id}
              icon={feature.icon}
              tone={feature.tone}
              data-testid={`settings-experimental-${feature.id}`}
              rowTestId={`settings-experimental-row-${feature.id}`}
              checked={enabled}
              onChange={(e) => toggle(feature.id, e.target.checked, defaultOn)}
            >
              <span>{t(`settings.experimental.features.${feature.id}`)}</span>{" "}
              <RegularOnly>
                <span
                  className={overridden ? "settings-experimental-meta is-overridden" : "settings-experimental-meta"}
                  data-testid={`settings-experimental-state-${feature.id}`}
                >
                  {overridden
                    ? t("settings.experimental.overridden")
                    : t(defaultOn ? "settings.experimental.defaultOn" : "settings.experimental.defaultOff")}
                </span>
              </RegularOnly>
              {inlineNoteKey && (
                <span className="settings-experimental-note" data-testid={`settings-experimental-note-${feature.id}`}>
                  {t(inlineNoteKey)}
                </span>
              )}
            </SwitchRow>
          );
        })}
        <ActionOnPhone
          variant="tintedGray"
          size="small"
          chevron={false}
          link
          disabled={overrides === 0}
          data-testid="settings-experimental-reset"
          onClick={resetNetwork}
        >
          {t("settings.experimental.restoreDefaults")}
        </ActionOnPhone>
      </SettingsCard>
      {confirming && isMainnet && (
        <MainnetEnableSheet
          featureLabel={t(`settings.experimental.features.${confirming}`)}
          riskText={t(riskKey)}
          problem={problem}
          testId="settings-experimental-confirm"
          onCancel={() => setConfirming(null)}
          onConfirm={() => {
            const feature = confirming;
            void applyToggle(feature, true).then((ok) => {
              if (ok) setConfirming(null);
            });
          }}
        />
      )}
    </>
  );
}
