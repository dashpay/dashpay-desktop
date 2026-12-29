import { Fragment } from "react";
import { useCompact } from "../../app/layout";
import { AddressLine } from "../../components/AddressLine";
import { middleTruncate } from "../../components/detail";
import { WalletName } from "../../components/walletName";
import { Avatar } from "../contacts/Avatar";
import { walletSubtitleParts, type WalletPayee } from "./wallet";

/** "My wallet · Watch-only · @name": each part whole, so a line breaks only at a separator. */
export function WalletSubtitle({ wallet }: { wallet: Pick<WalletPayee, "sub" | "watchOnly"> }) {
  return (
    <span className="contact-row-username pay-payee-sub">
      {walletSubtitleParts(wallet).map((part, i) => (
        <Fragment key={i}>
          {i > 0 && " · "}
          <span className="pay-payee-sub-part">{part}</span>
        </Fragment>
      ))}
    </span>
  );
}

/** What the review shows under a wallet payee's name, as one line: its subtitle and its address's
 * ends (two wallets of one name differ there), for a PIN step's summary. */
export const walletPayeeSub = (wallet: WalletPayee, address: string) => `${walletSubtitleParts(wallet).join(" · ")} · ${middleTruncate(address, 10)}`;

/** Review's payee row for another open wallet: its avatar, name, subtitle, and the ends of the
 * receive address paid, so two wallets with one name still read apart. On a phone the address takes
 * one line (AddressLine), its middle elided past its room; the whole address is its title. */
export function ReviewedWalletPayee({ wallet, address, testId }: { wallet: WalletPayee; address: string; testId: string }) {
  const compact = useCompact();
  return (
    <span className="pay-payee">
      <Avatar letters={wallet.letters} identity={wallet.identity} own walletId={wallet.walletId} />
      <span className="pay-payee-names">
        <span className="confirm-label verbatim"><WalletName name={wallet.name} /></span>
        <WalletSubtitle wallet={wallet} />
        {compact ? (
          <span className="pay-payee-address">
            <AddressLine address={address} testId={testId} ends />
          </span>
        ) : (
          <bdi className="contact-row-username pay-payee-address" dir="ltr" data-testid={testId} title={address}>{middleTruncate(address, 10)}</bdi>
        )}
      </span>
    </span>
  );
}
