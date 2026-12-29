// Giving away one of an identity's usernames from where they are listed (My profile, Settings ▸
// Advanced ▸ Identities): the username marketplace's transfer sheet with a trade of its own.

import { useMarketplaceTrade } from "../../dashpay/marketplace";
import { showToast } from "../../components/toast";
import { t } from "../../i18n";
import { GrantSheet } from "../tools/common";
import { TransferSheet } from "./TradeSheets";

export function TransferUsername({
  walletId,
  identity,
  label,
  last,
  after,
  onClose,
}: {
  walletId: string;
  identity: string;
  label: string;
  /** The identity's only username. */
  last: boolean;
  /** Where focus goes once the username, and its row, are gone. */
  after: () => HTMLElement | null;
  onClose: () => void;
}) {
  const trade = useMarketplaceTrade(walletId, identity, (name) => showToast(t("marketplace.done.transferred", { name: name.label })));
  if (!trade) return null;
  return (
    <>
      <TransferSheet trade={trade} name={{ label }} walletId={walletId} identity={identity} last={last} after={after} onClose={onClose} />
      <GrantSheet grants={trade.grants} />
    </>
  );
}
