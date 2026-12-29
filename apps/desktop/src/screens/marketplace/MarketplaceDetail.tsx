import { useEffect, useId, useState } from "react";
import { useKeysFirst } from "../../app/useKeysFirst";
import type { NetworkInfo, MarketplaceName, MarketplaceHistoryEvent } from "../../api/generated/types";
import { creditsToDuffs, creditsToDuffsUp } from "../../api/pending";
import { DashButton } from "../../components/basics";
import { LoadingState } from "../../components/history";
import { useMarketplaceHistory } from "../../dashpay/marketplace";
import type { MarketplaceTrade } from "../../dashpay/marketplaceTrade";
import { useModel } from "../../onboarding/model";
import { GrantSheet } from "../tools/common";
import { BuySheet, DelistSheet, ListSheet, TransferSheet } from "./TradeSheets";
import { useDisplay } from "../../format/display";
import { formatLocale, useT } from "../../i18n";

function HistoryRow({ event, network }: { event: MarketplaceHistoryEvent; network: NetworkInfo }) {
  const fmt = useDisplay(network);
  const t = useT();
  const date = new Date(event.atMs).toLocaleDateString(formatLocale(undefined), {
    year: "numeric",
    month: "short",
    day: "numeric",
  });
  const labels: Record<string, string> = {
    registered: t("marketplace.history.registered"),
    priceSet: t("marketplace.history.priceSet"),
    purchased: t("marketplace.history.purchased"),
    transferred: t("marketplace.history.transferred"),
  };
  return (
    <li className="marketplace-history-row" data-testid={`history-${event.kind}`}>
      <span className="marketplace-history-kind">{labels[event.kind] ?? event.kind}</span>
      <span className="marketplace-history-date">{date}</span>
      {event.price != null && (
        <span className="marketplace-history-price">
          {fmt.brief(creditsToDuffs(event.price))} {fmt.name}
        </span>
      )}
    </li>
  );
}

type Open = "buy" | "list" | "delist" | "transfer" | null;

/** What this wallet can do with the name: buy it when it is listed and another identity owns it;
 * list, reprice, delist or give it away when the wallet's identity owns it. */
function TradeActions({
  walletId,
  network,
  name,
  identity,
  identityPending,
  isOwner,
  trade,
}: {
  walletId: string;
  network: NetworkInfo;
  name: MarketplaceName;
  identity: string | null;
  identityPending: boolean;
  isOwner: boolean;
  trade: MarketplaceTrade | null;
}) {
  const t = useT();
  if (!trade || identity === null) {
    return name.price !== null && !identityPending ? (
      <p className="placeholder" data-testid="marketplace-needs-identity">
        {t("marketplace.needsIdentity")}
      </p>
    ) : null;
  }
  return <TradeActionsOf key={identity} walletId={walletId} network={network} name={name} identity={identity} isOwner={isOwner} trade={trade} />;
}

function TradeActionsOf({
  walletId,
  network,
  name,
  identity,
  isOwner,
  trade,
}: {
  walletId: string;
  network: NetworkInfo;
  name: MarketplaceName;
  identity: string;
  isOwner: boolean;
  trade: MarketplaceTrade;
}) {
  const t = useT();
  const fmt = useDisplay(network);
  const [open, setOpen] = useState<Open>(null);
  const keysId = useId();
  const keysFirst = useKeysFirst(walletId);
  useModel(trade);
  // The last outcome belongs to the name it was for.
  useEffect(() => () => trade.clear(), [trade, name.documentId]);
  const close = () => setOpen(null);
  const outcome = trade.outcome?.ok ? trade.outcome : null;
  const sheet = { trade, name, network, onClose: close };
  const show = (o: Open) => () => {
    trade.clear();
    setOpen(o);
  };
  const buttons = isOwner ? (
    <>
      <DashButton variant="filledBlue" size="medium" data-testid="marketplace-list" disabled={trade.busy || keysFirst !== null} why={keysFirst} whyId={keysId} onClick={show("list")}>
        {t(name.price !== null ? "marketplace.list.change" : "marketplace.action.list")}
      </DashButton>
      {name.price !== null && (
        <DashButton variant="tintedBlue" size="medium" data-testid="marketplace-delist" disabled={trade.busy || keysFirst !== null} why={keysFirst} whyId={keysId} onClick={show("delist")}>
          {t("marketplace.action.delist")}
        </DashButton>
      )}
      <DashButton variant="tintedBlue" size="medium" data-testid="marketplace-transfer" disabled={trade.busy || keysFirst !== null} why={keysFirst} whyId={keysId} onClick={show("transfer")}>
        {t("marketplace.action.transfer")}
      </DashButton>
    </>
  ) : name.price !== null ? (
    <DashButton variant="filledBlue" size="medium" data-testid="marketplace-buy" disabled={trade.busy || keysFirst !== null} why={keysFirst} whyId={keysId} onClick={show("buy")}>
      {t("marketplace.action.buy", { price: `${fmt.exact(creditsToDuffsUp(name.price))} ${fmt.name}` })}
    </DashButton>
  ) : null;
  return (
    <>
      {isOwner && (
        <p className="marketplace-owned" data-testid="marketplace-owned">
          {t("marketplace.owned")}
        </p>
      )}
      {buttons && (
        <div className="marketplace-actions" data-testid="marketplace-actions">
          {buttons}
        </div>
      )}
      {buttons && keysFirst && (
        <p className="field-hint" id={keysId} data-testid="marketplace-keys-first">
          {keysFirst}
        </p>
      )}
      <p className="marketplace-outcome" role="status" data-testid="marketplace-outcome">
        {outcome?.text}
      </p>
      {open === "buy" && <BuySheet {...sheet} />}
      {open === "list" && <ListSheet {...sheet} />}
      {open === "delist" && <DelistSheet {...sheet} />}
      {open === "transfer" && <TransferSheet {...sheet} walletId={walletId} identity={identity} />}
      <GrantSheet grants={trade.grants} />
    </>
  );
}

export function MarketplaceDetail({
  walletId,
  network,
  name,
  identity,
  identityPending,
  trade,
  onClose,
}: {
  walletId: string;
  network: NetworkInfo;
  name: MarketplaceName;
  identity: string | null;
  identityPending: boolean;
  trade: MarketplaceTrade | null;
  /** Back to the names: the pane closes. */
  onClose: () => void;
}) {
  const t = useT();
  const fmt = useDisplay(network);
  const history = useMarketplaceHistory(walletId, name.label);
  const isOwner = identity != null && name.ownerId === identity;

  return (
    <aside className="marketplace-detail" data-testid="marketplace-detail">
      <DashButton variant="tintedGray" size="small" className="marketplace-back" onClick={onClose} data-testid="marketplace-back">
        {t("marketplace.back")}
      </DashButton>
      <div className="marketplace-detail-head">
        <h2 className="marketplace-detail-label">{name.label}</h2>
        <DashButton variant="tintedGray" size="small" className="marketplace-close" onClick={onClose} data-testid="marketplace-close">
          {t("marketplace.close")}
        </DashButton>
      </div>
      <dl className="marketplace-detail-fields">
        <dt>{t("marketplace.detail.owner")}</dt>
        <dd className="mono">{name.ownerId}</dd>
        {name.price != null && (
          <>
            <dt>{t("marketplace.detail.price")}</dt>
            <dd>{fmt.exact(creditsToDuffs(name.price))} {fmt.name}</dd>
          </>
        )}
        {name.createdAtMs != null && (
          <>
            <dt>{t("marketplace.detail.registered")}</dt>
            <dd>
              {new Date(name.createdAtMs).toLocaleDateString(formatLocale(undefined), {
                year: "numeric",
                month: "short",
                day: "numeric",
              })}
            </dd>
          </>
        )}
      </dl>
      <TradeActions walletId={walletId} network={network} name={name} identity={identity} identityPending={identityPending} isOwner={isOwner} trade={trade} />
      <h3 className="marketplace-detail-history-title">{t("marketplace.detail.history")}</h3>
      {history.isLoading ? (
        <LoadingState text={t("marketplace.loading")} testId="history-loading" />
      ) : history.isError ? (
        <p className="placeholder" data-testid="history-error">{t("marketplace.detail.historyError")}</p>
      ) : (history.data?.length ?? 0) === 0 ? (
        <p className="placeholder">{t("marketplace.detail.noHistory")}</p>
      ) : (
        <ul className="marketplace-history" data-testid="marketplace-history">
          {history.data!.map((event, i) => (
            <HistoryRow key={i} event={event} network={network} />
          ))}
        </ul>
      )}
    </aside>
  );
}
