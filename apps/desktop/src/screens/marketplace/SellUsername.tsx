import { useState } from "react";
import type { UseQueryResult } from "@tanstack/react-query";
import type { IdentitySummary, MarketplaceName, NetworkInfo } from "../../api/generated/types";
import { useBackend } from "../../api/queries";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { showToast } from "../../components/toast";
import { useMarketplaceTrade } from "../../dashpay/marketplace";
import { useT } from "../../i18n";
import { GrantSheet } from "../tools/common";
import { ListSheet } from "./TradeSheets";

export function SellUsername({
  walletId,
  network,
  identities,
  ownedResults,
  onClose,
}: {
  walletId: string;
  network: NetworkInfo;
  identities: UseQueryResult<IdentitySummary[]>;
  ownedResults: MarketplaceName[];
  onClose: () => void;
}) {
  const t = useT();
  const b = useBackend();
  const [checking, setChecking] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [selected, setSelected] = useState<MarketplaceName | null>(null);
  const trade = useMarketplaceTrade(walletId, selected?.ownerId ?? null, (name) => showToast(t("marketplace.done.listed", { name: name.label })));

  async function choose(identity: string, label: string) {
    setChecking(label);
    setProblem(null);
    try {
      const name = await b.marketplaceNameState(walletId, label);
      if (!name) return setProblem(t("marketplace.error"));
      if (name.ownerId !== identity) return setProblem(t("marketplace.sell.noLongerOwned", { name: label }));
      setSelected(name);
    } catch {
      setProblem(t("marketplace.errors.platform"));
    } finally {
      setChecking(null);
    }
  }

  if (selected && trade) {
    return (
      <>
        <ListSheet trade={trade} name={selected} network={network} onClose={onClose} />
        <GrantSheet grants={trade.grants} />
      </>
    );
  }

  const names = new Map<string, string>();
  for (const owner of identities.data ?? []) {
    for (const label of owner.names) names.set(label, owner.identity);
  }
  for (const name of ownedResults) names.set(name.label, name.ownerId);
  const failed = identities.isError || identities.data?.some((i) => i.namesCheck === "failed");
  const updating = identities.isPending || identities.data?.some((i) => i.namesUpdating || i.namesCheck === "pending");
  return (
    <Sheet title={t("marketplace.sell.title")} width="small" testId="marketplace-sell-sheet" onClose={onClose}>
      <div className="pay-form">
        {Array.from(names, ([label, identity]) => (
          <DashButton key={label} variant="tintedBlue" disabled={checking !== null} busy={checking === label} onClick={() => void choose(identity, label)}>
            <bdi className="verbatim" dir="ltr">@{label}</bdi>
          </DashButton>
        ))}
        {failed || updating ? (
          <>
            <p className="sheet-text" role="status">{t(failed ? "marketplace.error" : "dashpay.profile.updating")}</p>
            <DashButton variant="tintedGray" onClick={() => void identities.refetch()}>{t("marketplace.retry")}</DashButton>
          </>
        ) : names.size === 0 && <p className="sheet-text">{t("marketplace.sell.empty")}</p>}
        {problem && <p className="form-problem verbatim" role="alert">{problem}</p>}
      </div>
    </Sheet>
  );
}
