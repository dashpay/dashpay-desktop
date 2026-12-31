// Settings ▸ General (QT-135…141, QT-075, IOS-104…106): the display settings (saved as they
// change, D2), dust protection, the username in payment requests (DP3-03b), the window's network
// (D6), local currency (MP-01), the language (MP-14), the rows that come later (D7) and Reset
// Options (D8).

import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useState, type ReactNode } from "react";
import type { NetworkInfo, MasternodesItem, ThemeName, UiSettings } from "../../api/generated/types";
import { keys, useBackend, useDustProtection, useNodeInfo, useSpendUnconfirmedChange } from "../../api/queries";
import { useLaunch } from "../../app/App";
import { DEFAULT_PREFS, useUi } from "../../app/ui";
import { governanceTurnedOff, useGovernanceSwitch, useTurnOnGovernance } from "../../governance/queries";
import { DashButton } from "../../components/basics";
import { NetworkPicker, useNetworkPicker } from "../../components/networkPicker";
import { networkName } from "../../network/choice";
import { CopyValue, DetailRow } from "../../components/detail";
import { QuestionSheet, Sheet } from "../../components/sheet";
import { byTag, formatLocale, LANGUAGES, systemLanguage, systemLanguages, useT } from "../../i18n";
import { unitDecimals } from "../../format/amount";
import { DECIMAL_PLACES, decimalPlaces, UNIT_OF } from "../../format/display";
import { failureText } from "../../onboarding/model";
import { DEFAULT_DUST, dustThreshold, OptionsText, UNIT_CHOICES } from "../../settings/options";
import { useSavePrefs } from "./savePrefs";
import { SettingsDashPayCard } from "../dashpay/MyProfile";
import { Done, Hint, pendingText, Problem, SettingsCard } from "./parts";
import { LocalCurrencyCard } from "./LocalCurrency";
import { PrivacyCard } from "./Privacy";
import { walletConnectNetworkSupported, walletConnectPlatformSupported } from "../../walletconnect/model";
import { invalidateExperimentalQueries, MainnetEnableSheet } from "./Experimental";
import { device } from "../../app/device";
import { ActionOnPhone, ChoiceOnPhone, RegularOnly, SwitchRow, type Choice } from "../../components/adaptive";
import { layoutClass, useCompact } from "../../app/layout";
import { CARDSRELAY_NETWORKS } from "../giftCards/model";

const THEMES: { theme: ThemeName | null; label: "themeSystem" | "themeLight" | "themeDark"; id: string }[] = [
  { theme: null, label: "themeSystem", id: "system" },
  { theme: "light", label: "themeLight", id: "light" },
  { theme: "dark", label: "themeDark", id: "dark" },
];


export function GeneralTab({ network }: { network: NetworkInfo }) {
  const t = useT();
  const launch = useLaunch();
  const { prefs, save, problem } = useSavePrefs();
  const id = useId();
  return (
    <>
      <SettingsCard title={t("settings.general.display")} testId="settings-display">
        <Problem text={problem} testId="settings-not-saved" />
        <ChoiceOnPhone
          title={t("settings.general.appearance")}
          choices={THEMES.map((theme) => ({ value: theme.theme, label: t(`settings.general.${theme.label}`), testId: `settings-theme-${theme.id}` }))}
          current={prefs.theme}
          onPick={(theme) => void save({ theme })}
          icon="appearance"
          tone="gray"
          testId="settings-theme-row"
        >
        <div className="settings-row">
          <span className="settings-row-title" id={`${id}-theme`}>
            {t("settings.general.appearance")}
          </span>
          <div className="segmented" role="group" aria-labelledby={`${id}-theme`}>
            {THEMES.map((theme) => (
              <button
                key={theme.id}
                type="button"
                className="segment"
                data-testid={`settings-theme-${theme.id}`}
                aria-pressed={prefs.theme === theme.theme}
                onClick={() => void save({ theme: theme.theme })}
              >
                {t(`settings.general.${theme.label}`)}
              </button>
            ))}
          </div>
        </div>
        </ChoiceOnPhone>
        {launch.theme !== null && (
          <RegularOnly>
            <Hint>{t(launch.theme === "dark" ? "settings.general.themeForced.dark" : "settings.general.themeForced.light")}</Hint>
          </RegularOnly>
        )}
        <RegularOnly>
          <AmountRows prefs={prefs} save={save} />
        </RegularOnly>
        {/* A phone's General keeps the look and the language; the rest is in Settings ▸ Advanced. */}
        <RegularOnly>
          <SubtractFeeRow prefs={prefs} save={save} />
        </RegularOnly>
        <LanguageRow choice={prefs.language} save={save} />
        <RegularOnly>
          <ShowMasternodesRow choice={prefs.masternodesItem} save={save} network={network.dirName} />
        </RegularOnly>
      </SettingsCard>
      {/* A phone opens Local currency from the Settings hub, a page of its own. */}
      <RegularOnly>
        <LocalCurrencyCard />
        <GeneralMore network={network} prefs={prefs} save={save} problem={problem} />
      </RegularOnly>
    </>
  );
}

/** How amounts look, their unit and decimal places: General's in a window; on a phone, the first card
 * of Settings ▸ Advanced ("Amounts"), kept out of the phone's General. The same settings either way. */
function AmountRows({ prefs, save }: { prefs: UiSettings; save: (patch: Partial<UiSettings>) => Promise<boolean> }) {
  const t = useT();
  // Decimal places count in the chosen unit, at most its own decimals. A unit with one choice or none
  // (μDASH, duffs) has no row in a window; a phone keeps the row, disabled (below).
  const places = DECIMAL_PLACES.filter((n) => n <= unitDecimals(UNIT_OF[prefs.unit]));
  const compact = useCompact();
  const id = useId();
  return (
    <>
      <ChoiceOnPhone
        title={t("settings.general.unit")}
        choices={UNIT_CHOICES.map((u) => ({ value: u.unit, label: u.label, testId: `settings-unit-${u.unit}` }))}
        current={prefs.unit}
        onPick={(unit) => void save({ unit })}
        icon="coins"
        testId="settings-unit-row"
      >
      <div className="settings-row">
        <span className="settings-row-title" id={`${id}-unit`}>
          {t("settings.general.unit")}
        </span>
        <div className="segmented" role="group" aria-labelledby={`${id}-unit`}>
          {UNIT_CHOICES.map((u) => (
            <button
              key={u.unit}
              type="button"
              className="segment"
              data-testid={`settings-unit-${u.unit}`}
              aria-pressed={prefs.unit === u.unit}
              onClick={() => void save({ unit: u.unit })}
            >
              {u.label}
            </button>
          ))}
        </div>
      </div>
      </ChoiceOnPhone>
      {/* A phone keeps the row in its place for a unit with one choice or none, disabled with the places
          that unit's amounts show: a unit picked moves nothing under it. A window hides it, as before. */}
      {(places.length > 1 || compact) && (
        <ChoiceOnPhone
          title={t("settings.general.decimals")}
          choices={places.map((n) => ({ value: n, label: String(n), testId: `settings-decimals-${n}` }))}
          current={places.length > 0 ? Math.min(decimalPlaces(prefs.decimalDigits), places[places.length - 1]) : decimalPlaces(prefs.decimalDigits)}
          disabled={places.length <= 1}
          value={places.length <= 1 ? String(unitDecimals(UNIT_OF[prefs.unit])) : undefined}
          onPick={(decimalDigits) => void save({ decimalDigits })}
          icon="decimals"
          tone="gray"
          testId="settings-decimals-row"
        >
          <div className="settings-row">
            <span className="settings-row-title" id={`${id}-decimals`}>
              {t("settings.general.decimals")}
            </span>
            <div className="segmented" role="group" aria-labelledby={`${id}-decimals`}>
              {places.map((n) => (
                <button
                  key={n}
                  type="button"
                  className="segment"
                  data-testid={`settings-decimals-${n}`}
                  aria-pressed={Math.min(decimalPlaces(prefs.decimalDigits), places[places.length - 1]) === n}
                  onClick={() => void save({ decimalDigits: n })}
                >
                  {n}
                </button>
              ))}
            </div>
          </div>
        </ChoiceOnPhone>
      )}
    </>
  );
}

function SubtractFeeRow({ prefs, save }: { prefs: UiSettings; save: (patch: Partial<UiSettings>) => Promise<boolean> }) {
  const t = useT();
  return (
    <SwitchRow
      icon="send"
      tone="blue"
      data-testid="settings-subtract-fee"
      checked={prefs.subtractFeeByDefault}
      onChange={(e) => void save({ subtractFeeByDefault: e.target.checked })}
    >
      {t("settings.general.subtractFee")}
    </SwitchRow>
  );
}

/** A phone's Amounts card, with its own save: a unit or decimal places not saved says so above its rows,
 * as General's Display card does in a window. */
function AmountsCard() {
  const t = useT();
  const { prefs, save, problem } = useSavePrefs();
  return (
    <SettingsCard title={t("settings.general.amounts")} testId="settings-amounts">
      <Problem text={problem} testId="settings-not-saved" />
      <AmountRows prefs={prefs} save={save} />
    </SettingsCard>
  );
}

/** A phone's Settings ▸ Advanced: how amounts look, General's wallet behaviour, gift-card sellers,
 * network and reset, kept out of the phone's General. */
export function GeneralAdvanced({ network }: { network: NetworkInfo }) {
  const { prefs, save, problem } = useSavePrefs();
  return (
    <>
      <AmountsCard />
      <WalletCard>
        <Problem text={problem} testId="settings-not-saved" />
        <SubtractFeeRow prefs={prefs} save={save} />
        <ShowMasternodesRow choice={prefs.masternodesItem} save={save} network={network.dirName} />
      </WalletCard>
      <GeneralMore network={network} prefs={prefs} save={save} problem={problem} />
    </>
  );
}

/** The Settings page that holds General's later cards (gift-card sellers, privacy): General in a
 * window, Advanced on a phone. */
export const generalMoreTab = (): "general" | "advanced" => (layoutClass() === "compact" ? "advanced" : "general");

/** General's cards after Local currency: in a window under it, on a phone in Advanced. */
function GeneralMore({ network, prefs, save, problem }: { network: NetworkInfo } & ReturnType<typeof useSavePrefs>) {
  const t = useT();
  const [confirmingWc, setConfirmingWc] = useState(false);
  const wcEnabled = prefs.walletConnectNetworks.includes(network.dirName);
  useEffect(() => {
    setConfirmingWc(false);
  }, [network.dirName]);
  return (
    <>
      <SettingsCard title={t("giftCards.title")} testId="settings-gift-cards">
        {network.kind === "mainnet" && (
        <SwitchRow
          icon="giftCard"
          tone="orange"
          data-testid="settings-gift-cards-piggycards"
          checked={prefs.giftCardsNetworks.includes(network.dirName)}
          onChange={(e) => void save({
            giftCardsNetworks: e.target.checked
              ? [...prefs.giftCardsNetworks, network.dirName]
              : prefs.giftCardsNetworks.filter((name) => name !== network.dirName),
          })}
        >
          {t("giftCards.enable")}
        </SwitchRow>
        )}
        <SwitchRow
          icon="giftCard"
          tone="orange"
          data-testid="settings-gift-cards-ctx"
          checked={prefs.ctxGiftCardsNetworks.includes(network.dirName)}
          onChange={(e) => void save({
            ctxGiftCardsNetworks: e.target.checked
              ? [...prefs.ctxGiftCardsNetworks, network.dirName]
              : prefs.ctxGiftCardsNetworks.filter((name) => name !== network.dirName),
          })}
        >
          {t("giftCards.ctxEnable")}
        </SwitchRow>
        {network.kind === "mainnet" && (
        <SwitchRow
          icon="giftCard"
          tone="orange"
          data-testid="settings-gift-cards-bitrefill"
          checked={prefs.bitrefillGiftCardsNetworks.includes(network.dirName)}
          onChange={(e) => void save({
            bitrefillGiftCardsNetworks: e.target.checked
              ? [...prefs.bitrefillGiftCardsNetworks, network.dirName]
              : prefs.bitrefillGiftCardsNetworks.filter((name) => name !== network.dirName),
          })}
        >
          {t("giftCards.bitrefillEnable")}
        </SwitchRow>
        )}
        {CARDSRELAY_NETWORKS.includes(network.kind) && (
          <SwitchRow
            icon="giftCard"
            tone="orange"
            data-testid="settings-gift-cards-cardsrelay"
            checked={prefs.cardsrelayGiftCardsNetworks.includes(network.dirName)}
            onChange={(e) => void save({
              cardsrelayGiftCardsNetworks: e.target.checked
                ? [...prefs.cardsrelayGiftCardsNetworks, network.dirName]
                : prefs.cardsrelayGiftCardsNetworks.filter((name) => name !== network.dirName),
            })}
          >
            {t("giftCards.cardsrelayEnable")}
          </SwitchRow>
        )}
      </SettingsCard>
      <RegularOnly>
        <WalletCard />
      </RegularOnly>
      {walletConnectPlatformSupported() && walletConnectNetworkSupported(network.kind) && (
        <>
          <SettingsCard title={t("walletconnect.title")} testId="settings-walletconnect">
            {network.kind === "mainnet" && wcEnabled && (
              <p className="settings-experimental-warning" role="status" data-testid="settings-walletconnect-mainnet-warning">
                {t("settings.experimental.walletConnectMainnetWarning")}
              </p>
            )}
            <SwitchRow
              icon="walletConnect"
              tone="blue"
              data-testid="settings-walletconnect-toggle"
              checked={wcEnabled}
              onChange={(e) => {
                if (network.kind === "mainnet" && e.target.checked) {
                  setConfirmingWc(true);
                  return;
                }
                void save({
                  walletConnectNetworks: e.target.checked
                    ? [...prefs.walletConnectNetworks.filter((name) => name !== network.dirName), network.dirName]
                    : prefs.walletConnectNetworks.filter((name) => name !== network.dirName),
                });
              }}
            >
              {t("walletconnect.enable")}
            </SwitchRow>
          </SettingsCard>
          {confirmingWc && network.kind === "mainnet" && (
            <MainnetEnableSheet
              featureLabel={t("walletconnect.title")}
              riskText={t("settings.experimental.risks.walletConnect")}
              problem={problem}
              testId="settings-walletconnect-confirm"
              onCancel={() => setConfirmingWc(false)}
              onConfirm={() => {
                void save({
                  walletConnectNetworks: [...prefs.walletConnectNetworks.filter((name) => name !== network.dirName), network.dirName],
                }).then((ok) => {
                  if (ok) setConfirmingWc(false);
                });
              }}
            />
          )}
        </>
      )}
      <DustCard />
      <PrivacyCard />
      <NetworkCard />
      {/* A phone has the profile at the top of More. */}
      <RegularOnly>
        <SettingsDashPayCard />
      </RegularOnly>
      {/* A phone's Reset closes Settings ▸ Advanced, under its identities. */}
      <RegularOnly>
        <ResetCard save={save} problem={problem} />
      </RegularOnly>
    </>
  );
}

/** Reset Options (QT-141, D8): every display setting back to its default, after a confirmation on
 * every platform (audit C-02). */
function ResetCard({ save, problem }: Pick<ReturnType<typeof useSavePrefs>, "save" | "problem">) {
  const t = useT();
  const compact = useCompact();
  const client = useQueryClient();
  const [resetting, setResetting] = useState(false);
  const [resetDone, setResetDone] = useState(false);
  const legacyNoticeDismissed = useUi((s) => s.prefs.preReleaseNoticeDismissed);
  // A failed save keeps the sheet open with the problem.
  const reset = () =>
    void save({ ...DEFAULT_PREFS, preReleaseNoticeDismissed: legacyNoticeDismissed }).then((saved) => {
      if (!saved) return;
      invalidateExperimentalQueries(client);
      setResetting(false);
      setResetDone(true);
    });
  return (
    <>
      <SettingsCard title={t("settings.general.resetCard")} testId="settings-reset-card">
        <Done text={resetDone ? OptionsText.resetDone : null} testId="settings-reset-done" />
        <ActionOnPhone variant="plainRed" data-testid="settings-reset" onClick={() => setResetting(true)}>
          {t("settings.general.resetOptions")}
        </ActionOnPhone>
      </SettingsCard>
      {resetting && (
        <Sheet title={OptionsText.resetTitle} width="small" testId="settings-reset-sheet" onClose={() => setResetting(false)}>
          <p className="sheet-text">{OptionsText.resetMessage}</p>
          <Problem text={problem} testId="settings-reset-error" />
          <div className="sheet-actions">
            {/* Only closes: a phone's × is it. No autofocus on Reset: Enter on opening must not reset. */}
            <DashButton variant="tintedGray" data-autofocus={!compact || undefined} data-dismiss data-testid="settings-reset-cancel" onClick={() => setResetting(false)}>
              {t("common.cancel")}
            </DashButton>
            <DashButton variant="filledBlue" size={compact ? "large" : undefined} data-testid="settings-reset-confirm" onClick={reset}>
              {t("settings.general.reset")}
            </DashButton>
          </div>
        </Sheet>
      )}
    </>
  );
}

/** A phone's Reset options, the last card of Settings ▸ Advanced. */
export function PhoneResetCard() {
  const { save, problem } = useSavePrefs();
  return <ResetCard save={save} problem={problem} />;
}

/** Spend unconfirmed funds (QT-065, owner ruling 2026-12-12): on by default, a normal payment may
 * spend Dash that is still confirming once the confirmed Dash falls short; off, only confirmed or
 * InstantSend-locked Dash. A phone's card holds General's other wallet rows too (`children`). */
function WalletCard({ children }: { children?: ReactNode }) {
  const t = useT();
  const backend = useBackend();
  const client = useQueryClient();
  const setting = useSpendUnconfirmedChange();
  const [turning, setTurning] = useState<boolean | null>(null);
  if (setting.isPending) return null;
  const on = turning ?? (setting.data !== false);
  return (
    <SettingsCard title={t("settings.general.wallet")} testId="settings-wallet">
      {children}
      <SwitchRow
        icon="coins"
        tone="green"
        data-testid="settings-spend-unconfirmed"
        checked={on}
        disabled={turning !== null}
        onChange={(e) => {
          const want = e.target.checked;
          setTurning(want);
          void backend
            .setSpendUnconfirmedChange(want)
            // Available and Max (`maxSpendable`, under the coin keys) count what the setting allows.
            .then(() => Promise.all([client.invalidateQueries({ queryKey: keys.spendUnconfirmedChange }), client.invalidateQueries({ queryKey: ["coins"] })]))
            .catch(() => undefined)
            .finally(() => setTurning(null));
        }}
      >
        {t("settings.general.spendUnconfirmedChange")}
      </SwitchRow>
    </SettingsCard>
  );
}

/** A phone's dust thresholds: round steps, and the one saved when it is none of them. */
const DUST_STEPS = [DEFAULT_DUST, 10_000, 100_000, 1_000_000];
const dustChoices = (saved: number) => (DUST_STEPS.includes(saved) ? DUST_STEPS : [...DUST_STEPS, saved].sort((a, b) => a - b));

/** Dust attack protection (QT-075): the engine's, saved with its own button (a phone picks a step). */
function DustCard() {
  const t = useT();
  const backend = useBackend();
  const client = useQueryClient();
  const dust = useDustProtection();
  const [text, setText] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  /** The box as clicked, until the engine has answered (D36). */
  const [turning, setTurning] = useState<boolean | null>(null);
  const id = useId();
  if (dust.isPending) return null;
  const current = dust.data ?? null;
  const on = turning ?? current !== null;
  const shown = text ?? String(current ?? DEFAULT_DUST);
  const apply = async (threshold: number | null) => {
    setProblem(null);
    try {
      await backend.setDustProtection(threshold);
      setText(null);
      // It decides which coins are locked, so what every payment and quote may use.
      await Promise.all([keys.dust, ["coins"], ["coinjoin", "status"], ["dashpay", "quote"], ["platformFundQuote"], ["sendRouteQuote"]].map((queryKey) => client.invalidateQueries({ queryKey })));
    } catch (e) {
      setProblem(failureText(e));
    }
  };
  return (
    <SettingsCard title={t("settings.general.dust")} testId="settings-dust">
      {dust.isError && <Problem text={failureText(dust.error)} testId="settings-dust-error" />}
      <SwitchRow
        icon="eyeOff"
        tone="gray"
        data-testid="settings-dust-on"
        checked={on}
        // One save at a time: a second click's answer could arrive first (D36).
        disabled={turning !== null}
        onChange={(e) => {
          const want = e.target.checked;
          const t = dustThreshold(shown);
          setTurning(want);
          void apply(want ? (typeof t === "number" ? t : DEFAULT_DUST) : null).finally(() => setTurning(null));
        }}
      >
        {t("settings.general.dustOn")}
      </SwitchRow>
      <ChoiceOnPhone
        title={t("settings.general.dustThreshold")}
        choices={dustChoices(current ?? DEFAULT_DUST).map((n) => ({ value: n, label: t("settings.general.dustDuffs", { amount: n.toLocaleString(formatLocale(undefined)) }), testId: `settings-dust-${n}` }))}
        current={current ?? DEFAULT_DUST}
        onPick={(n) => {
          setTurning(true);
          void apply(n).finally(() => setTurning(null));
        }}
        disabled={!on || turning !== null}
        icon="sliders"
        tone="gray"
        testId="settings-dust-row"
      >
      <form
        className="settings-inline-form"
        onSubmit={(e) => {
          e.preventDefault();
          const t = dustThreshold(shown);
          if (typeof t === "string") return setProblem(t);
          void apply(t);
        }}
      >
        <div className="form-field">
          <label htmlFor={`${id}-dust`}>{t("settings.general.dustThreshold")}</label>
          <input
            id={`${id}-dust`}
            data-testid="settings-dust-threshold"
            inputMode="numeric"
            autoComplete="off"
            value={shown}
            disabled={!on}
            aria-invalid={problem ? true : undefined}
            onChange={(e) => {
              setText(e.target.value);
              setProblem(null);
            }}
          />
        </div>
        <DashButton type="submit" variant="tintedBlue" data-testid="settings-dust-save" disabled={!on || text === null}>
          {t("common.save")}
        </DashButton>
      </form>
      </ChoiceOnPhone>
      <Problem text={problem} testId="settings-dust-problem" />
    </SettingsCard>
  );
}

/** The window's network and data directory, and the switch to the other one (the 0.1 release
 * plan; D6's switch without a restart, row 74). */
function NetworkCard() {
  const t = useT();
  const { network } = useLaunch();
  const node = useNodeInfo();
  const picker = useNetworkPicker();
  const { prefs, save, problem } = useSavePrefs();
  const hint = useId();
  const compact = useCompact();
  return (
    <SettingsCard title={t("settings.general.network")} testId="settings-network">
      {/* A phone has the picker alone: it names the network it runs. */}
      <RegularOnly>
      <dl className="detail-list settings-details">
        <DetailRow label={t("settings.general.network")} testId="settings-network-name">
          {network.kind === "devnet" ? network.dirName : networkName(network.kind)}
        </DetailRow>
        {device.info.capabilities.fileManager && (
          <DetailRow label={t("settings.general.dataDirectory")} testId="settings-data-dir">
            {node.data ? <CopyValue value={node.data.dataDir} action={t("settings.general.dataDirectoryCopy")} mono ltr /> : pendingText(node)}
          </DetailRow>
        )}
      </dl>
      </RegularOnly>
      <NetworkPicker state={picker} testId="settings-network-choice" row />
      <SwitchRow
        icon="sync"
        tone="gray"
        data-testid="settings-retain-filters"
        checked={prefs.retainBlockFilters}
        aria-describedby={compact ? undefined : hint}
        onChange={(e) => void save({ retainBlockFilters: e.target.checked })}
      >
        {t("settings.general.retainFilters")}
      </SwitchRow>
      <RegularOnly>
        <Hint id={hint}>{t("settings.general.retainFiltersHint")}</Hint>
      </RegularOnly>
      <Problem text={problem} testId="settings-retain-filters-error" />
    </SettingsCard>
  );
}

/** Show Masternodes (MG-00 D2): the sidebar item whatever the wallet holds. Turning it on while
 * governance data is off asks once to load it too (MG-09 D6). */
/** The language of the app's own screens (MP-14): the system's, or one this build ships, each
 * named in its own language. */
function LanguageRow({ choice, save }: { choice: string | null; save: (patch: Partial<UiSettings>) => Promise<boolean> }) {
  const t = useT();
  const id = useId();
  const system = systemLanguage(systemLanguages());
  // A saved tag is bound to its option whatever its case; one this build does not ship gets a row
  // of its own, so it shows and choosing System default clears it.
  const shipped = choice === null ? undefined : byTag(choice);
  const value = choice === null ? "" : (shipped?.tag ?? choice);
  const choices: Choice<string>[] = [
    // The phone's sheet: its option and the row's value say the same.
    { value: "", label: t("settings.general.languageSystemShort", { language: system.name }), testId: "settings-language-system" },
    ...(choice !== null && !shipped ? [{ value: choice, label: t("settings.general.languageUnavailable", { tag: choice }) }] : []),
    ...LANGUAGES.map((l) => ({ value: l.tag, label: l.name, testId: `settings-language-${l.tag}`, lang: l.tag, dir: l.dir })),
  ];
  return (
    <ChoiceOnPhone
      title={t("settings.general.language")}
      choices={choices}
      current={value}
      onPick={(language) => void save({ language: language || null })}
      searchable
      icon="globe"
      tone="green"
      testId="settings-language-row"
    >
      <div className="settings-row">
        <label className="settings-row-title" htmlFor={`${id}-language`}>
          {t("settings.general.language")}
        </label>
        <select
          id={`${id}-language`}
          className="settings-select"
          data-testid="settings-language"
          value={value}
          onChange={(e) => void save({ language: e.target.value || null })}
        >
          <option value="">{t("settings.general.languageSystem", { language: system.name })}</option>
          {choice !== null && !shipped && <option value={choice}>{t("settings.general.languageUnavailable", { tag: choice })}</option>}
          {LANGUAGES.map((l) => (
            <option key={l.tag} value={l.tag} lang={l.tag} dir={l.dir}>
              {l.name}
            </option>
          ))}
        </select>
      </div>
    </ChoiceOnPhone>
  );
}

const MASTERNODES_ITEM: { item: MasternodesItem; label: "masternodesAuto" | "masternodesOn" | "masternodesOff" }[] = [
  { item: "auto", label: "masternodesAuto" },
  { item: "on", label: "masternodesOn" },
  { item: "off", label: "masternodesOff" },
];

function ShowMasternodesRow({ choice, save, network }: { choice: MasternodesItem; save: (patch: Partial<UiSettings>) => Promise<boolean>; network: string }) {
  const t = useT();
  const id = useId();
  const backend = useBackend();
  const { turnOn } = useTurnOnGovernance();
  const governance = useGovernanceSwitch(network);
  const phone = device.info.mobile;
  const [ask, setAsk] = useState(false);
  // On a phone On is on: governance data loads with it, unless it was turned off here (do it, let people turn
  // it off). A desktop asks first.
  const change = async (item: MasternodesItem) => {
    if (!(await save({ masternodesItem: item })) || item !== "on" || (phone && governanceTurnedOff(network))) return;
    if (await backend.governanceSyncEnabled().catch(() => true)) return;
    if (phone) turnOn();
    else setAsk(true);
  };
  return (
    <>
      <ChoiceOnPhone
        title={t("settings.general.showMasternodes")}
        choices={MASTERNODES_ITEM.map((c) => ({ value: c.item, label: t(`settings.general.${c.label}`), testId: `settings-show-masternodes-${c.item}` }))}
        current={choice}
        onPick={(item) => void change(item)}
        icon="masternodes"
        tone="gray"
        testId="settings-show-masternodes-row"
      >
      <div className="settings-row">
        <span className="settings-row-title" id={`${id}-masternodes`}>
          {t("settings.general.showMasternodes")}
        </span>
        <div className="segmented" role="group" aria-labelledby={`${id}-masternodes`}>
          {MASTERNODES_ITEM.map((c) => (
            <button
              key={c.item}
              type="button"
              className="segment"
              data-testid={`settings-show-masternodes-${c.item}`}
              aria-pressed={choice === c.item}
              onClick={() => void change(c.item)}
            >
              {t(`settings.general.${c.label}`)}
            </button>
          ))}
        </div>
      </div>
      </ChoiceOnPhone>
      {ask && (
        <QuestionSheet
          title={t("settings.general.governanceAskTitle")}
          text={t("settings.general.governanceAskText")}
          confirm={t("settings.general.governanceTurnOn")}
          testId="settings-governance-ask"
          confirmTestId="settings-governance-turn-on"
          onConfirm={turnOn}
          onClose={() => setAsk(false)}
        />
      )}
      {/* A phone's, shown once it is on, or turned off here; never-on is not a choice anyone made (it turns on with Masternodes). */}
      {phone && choice !== "off" && governance.on !== undefined && (governance.on || governance.busy || governanceTurnedOff(network)) && (
        <SwitchRow icon="masternodes" tone="gray" data-testid="settings-governance-data" checked={governance.on} disabled={governance.busy} onChange={(e) => governance.set(e.target.checked)}>
          {t("settings.general.governanceData")}
        </SwitchRow>
      )}
    </>
  );
}
