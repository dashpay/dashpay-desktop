import { useQueries } from "@tanstack/react-query";
import { keys, useBackend, useWallets } from "../../api/queries";
import { VectorIcon } from "../../components/icons/vector";
import { WalletName } from "../../components/walletName";
import { IDENTITIES_COPY } from "../../dashpay/identities";
import { shortId } from "../../contacts/model";
import { shownName } from "../../format/accounts";
import { walletAvatarLetter } from "../../format/walletName";
import { useT } from "../../i18n";
import { Avatar } from "../contacts/Avatar";

export interface WalletRecipient {
  walletId: string;
  name: string;
  identity: string;
  index: number;
}

export function WalletRecipients({ owner, finding, onPick }: { owner: string; finding: string | null; onPick: (to: WalletRecipient) => void }) {
  const t = useT();
  const b = useBackend();
  const wallets = useWallets().data?.filter((w) => !w.watchOnly) ?? [];
  const reads = useQueries({
    queries: wallets.map(({ walletId }) => ({
      queryKey: keys.identities(walletId),
      queryFn: () => b.identities(walletId),
    })),
  });
  const rows = wallets.flatMap((wallet, index) => {
    const read = reads[index];
    if (!read.isSuccess) return [];
    const main = read.data.find((i) => i.isMain);
    const name = shownName(wallet, wallets, main?.unverified ? null : main?.mainName);
    return read.data.filter((i) => i.identity !== owner).map(({ identity, index, mainName, unverified }) => (
      <button
        key={wallet.walletId + identity}
        type="button"
        className="tx-row"
        data-testid="marketplace-transfer-wallet"
        disabled={finding !== null}
        aria-busy={finding === identity || undefined}
        onClick={() => onPick({ walletId: wallet.walletId, name, identity, index })}
      >
        <Avatar letters={walletAvatarLetter(name)} identity={identity} own walletId={wallet.walletId} />
        <span className="tx-row-text">
          <WalletName className="tx-row-title" name={name} />
          <bdi className="contact-row-username" dir="ltr">
            {mainName && !unverified ? `@${mainName}` : IDENTITIES_COPY.index(index)} · {shortId(identity)}
          </bdi>
        </span>
        {finding === identity ? <span className="spinner" aria-hidden="true" /> : <VectorIcon name="chevronRight" size={16} className="contacts-me-chevron" />}
      </button>
    ));
  });
  if (!rows.length) return null;
  return (
    <div className="form-field" role="group" aria-label={t("pay.recipient.wallets")}>
      <span className="field-hint">{t("pay.recipient.wallets")}</span>
      <div className="marketplace-wallets">{rows}</div>
    </div>
  );
}
