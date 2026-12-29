// Tools (U-05 D1): one route with U-01's eight tabs. A tab mounts only while it is the current one
// and is keyed by the window's wallet (U-03 D24): a switch drops the console's lines, a loaded
// PSBT and a selection. The console's and Coin Selection's models live here, one per wallet, so
// they outlive a tab change (D1, D8). The tabs share one grant model and its passphrase sheet; a
// switch cancels a request still waiting on it.

import { useEffect, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { NetworkInfo, WalletSummary } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { navigate, useUi, type ToolsTab } from "../../app/ui";
import { useT } from "../../i18n";
import { ConsoleModel, IS_MAC } from "../../tools/console";
import { GrantModel } from "../../tools/grant";
import { Page, Tabs, type Tab } from "../Routes";
import { AddressBookTab } from "./AddressBook";
import { CoinSelectionTab, newCoinSelection } from "./CoinSelection";
import { GrantSheet, NeedsWallet } from "./common";
import { ConsoleTab } from "./Console";
import { InformationTab } from "./Information";
import { PeersTab } from "./Peers";
import { PsbtTab } from "./Psbt";
import { RepairTab } from "./Repair";
import { SignVerifyTab } from "./SignVerify";

const TOOLS_TABS: ToolsTab[] = ["information", "console", "peers", "repair", "addressBook", "signVerify", "psbt", "coinSelection"];

/** A value made once per `key`: kept while the key stays, made again when it changes. */
function useKeyed<T>(key: string, make: () => T): T {
  const [held, setHeld] = useState(() => ({ key, value: make() }));
  if (held.key === key) return held.value;
  const next = { key, value: make() };
  setHeld(next);
  return next.value;
}

/** `noWallet` stands in for a wallet tool while the wallet list is loading or failed: no offer to create one then. */
export function ToolsPage({ wallet, wallets, network, noWallet = null }: { wallet: WalletSummary | null; wallets: WalletSummary[]; network: NetworkInfo; noWallet?: ReactNode }) {
  const t = useT();
  const b = useBackend();
  const client = useQueryClient();
  const tab = useUi((s) => s.toolsTab);
  const tabs: Tab<ToolsTab>[] = TOOLS_TABS.map((id) => ({ id, title: t(`tools.tabs.${id}`) }));
  const [grants] = useState(() => new GrantModel(b));
  // The console and Coin Selection belong to the window's wallet, not to a tab (D1, D8).
  const walletKey = wallet?.walletId ?? "";
  const consoleModel = useKeyed(walletKey, () => new ConsoleModel(b, grants, IS_MAC));
  const coins = useKeyed(walletKey, () => (wallet ? newCoinSelection(b, client, wallet.walletId) : null));
  const key = `${tab}:${wallet?.walletId ?? ""}`;
  // A request belongs to the tab and wallet that made it: a switch cancels it (D1).
  useEffect(() => () => grants.cancel(), [grants, key]);
  let content;
  if (tab === "information") content = <InformationTab key={key} />;
  else if (tab === "console") content = <ConsoleTab key={key} model={consoleModel} wallets={wallets} />;
  else if (tab === "peers") content = <PeersTab key={key} />;
  // Without a wallet a PSBT still reads: "(But no wallet is loaded.)".
  else if (tab === "psbt") content = <PsbtTab key={key} grants={grants} walletId={wallet?.walletId ?? null} network={network} />;
  else if (!wallet) content = noWallet ?? <NeedsWallet testId={`tools-${tab}-no-wallet`} />;
  else if (tab === "repair") content = <RepairTab key={key} grants={grants} wallet={wallet} network={network} />;
  else if (tab === "addressBook") content = <AddressBookTab key={key} walletId={wallet.walletId} network={network} />;
  else if (tab === "signVerify") content = <SignVerifyTab key={key} grants={grants} walletId={wallet.walletId} network={network} />;
  else if (coins) content = <CoinSelectionTab key={key} model={coins} walletId={wallet.walletId} network={network} />;
  return (
    <Page route="tools">
      <Tabs label={t("routes.tools")} tabs={tabs} current={tab} onSelect={(toolsTab) => navigate("tools", { toolsTab })} testId="tools-tabs" pushedOnPhone>
        {content}
      </Tabs>
      <GrantSheet grants={grants} />
    </Page>
  );
}
