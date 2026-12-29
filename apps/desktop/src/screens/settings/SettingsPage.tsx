// Settings (U-04 D1): one route, seven tabs (CoinJoin: U-06; Advanced: DP6-01). Each tab is a page of cards; what the engine or the
// shell cannot do yet is listed with the task that brings it (D7).

import type { NetworkInfo } from "../../api/generated/types";
import { ui, useUi, type SettingsTab } from "../../app/ui";
import { useT } from "../../i18n";
import { CompactOnly } from "../../components/adaptive";
import { useCompact } from "../../app/layout";
import { Page, Tabs, type Tab } from "../Routes";
import { AboutTab } from "./About";
import { BackupsTab, CoreExportCard } from "./Backups";
import { CoinJoinTab } from "./CoinJoin";
import { ExperimentalCard } from "./Experimental";
import { GeneralAdvanced, GeneralTab, PhoneResetCard } from "./General";
import { AdvancedTab } from "./Identities";
import { LocalCurrencyCard } from "./LocalCurrency";
import { SecurityTab } from "./Security";
import { useSettingsFocus } from "./settingsFocus";
import { WalletsTab } from "./Wallets";

const SETTINGS_TABS: SettingsTab[] = ["general", "security", "wallets", "coinjoin", "backups", "advanced", "about"];
/** A phone also opens Local currency as a page of its own (More ▸ Settings ▸ Local currency); a
 * window keeps it in General. */
const PHONE_TABS: SettingsTab[] = ["general", "currency", "security", "wallets", "coinjoin", "backups", "advanced", "about"];

export function SettingsPage({ network, activeWalletId }: { network: NetworkInfo; activeWalletId: string | null }) {
  const t = useT();
  const compact = useCompact();
  const asked = useUi((s) => s.settingsTab);
  const tab = !compact && asked === "currency" ? "general" : asked;
  useSettingsFocus();
  const tabs: Tab<SettingsTab>[] = (compact ? PHONE_TABS : SETTINGS_TABS).map((id) => ({ id, title: t(`settings.tabs.${id}`) }));
  return (
    <Page route="settings">
      <Tabs label={t("routes.settings")} tabs={tabs} current={tab} onSelect={(settingsTab) => ui.set({ settingsTab })} testId="settings-tabs" pushedOnPhone>
        {tab === "general" && <GeneralTab network={network} />}
        {tab === "currency" && <LocalCurrencyCard />}
        {tab === "security" && <SecurityTab walletId={activeWalletId} network={network} />}
        {tab === "wallets" && <WalletsTab network={network} />}
        {tab === "coinjoin" && <CoinJoinTab network={network} />}
        {tab === "backups" && <BackupsTab activeWalletId={activeWalletId} />}
        {tab === "advanced" && (
          <>
            {/* A phone's General keeps the look and the language: how amounts look (Amounts) and its other
                settings head Advanced. */}
            <CompactOnly>
              <GeneralAdvanced network={network} />
            </CompactOnly>
            <AdvancedTab network={network} />
            <ExperimentalCard network={network} />
            <CoreExportCard activeWalletId={activeWalletId} />
            <CompactOnly>
              <PhoneResetCard />
            </CompactOnly>
          </>
        )}
        {tab === "about" && <AboutTab />}
      </Tabs>
    </Page>
  );
}
