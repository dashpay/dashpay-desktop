// What a seller needs before it takes an order, asked over the purchase so nothing on it moves: an account with
// CTX, PiggyCards or CardsRelay; for a Bitrefill guest, the address the receipt goes to (or the sign-in instead).

import { useEffect, type FormEvent } from "react";
import type { BitrefillAccount, CardsRelayAccount, CtxAccount, GiftAccount, GiftStoredAccount } from "../../api/generated/types";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { useT } from "../../i18n";
import { FormField } from "../pay/form";
import { CardsRelayAccountPanel, CtxAccountPanel, PiggyAccountPanel, useBitrefillAuth } from "./AccountForms";
import type { ProviderId } from "./model";
import { useProviderName } from "./ProviderIdentity";

interface SellerAccounts {
  ctx: CtxAccount | null;
  piggy: GiftAccount | null;
  bitrefill: BitrefillAccount | null;
  cardsrelay: CardsRelayAccount | null;
}

export function SellerStepSheet({ provider, walletId, accounts, piggyStored, guestEmail, onGuestEmail, onGuest, onClose }: {
  provider: ProviderId;
  walletId: string;
  accounts: SellerAccounts;
  piggyStored: readonly GiftStoredAccount[];
  guestEmail: string;
  onGuestEmail: (email: string) => void;
  /** Buys as a Bitrefill guest, the receipt going to `guestEmail`. */
  onGuest: () => void;
  onClose: () => void;
}) {
  const t = useT();
  const name = useProviderName();
  const signedIn = accounts[provider]?.kind === "signedIn";
  useEffect(() => {
    if (signedIn) onClose();
  }, [signedIn]); // eslint-disable-line react-hooks/exhaustive-deps
  const guest = provider === "bitrefill";
  return (
    <Sheet title={guest ? t("giftCards.bitrefill.receiptEmail") : t("giftCards.signInTo", { provider: name(provider) })} width="small" testId="gift-seller-step" onClose={onClose}>
      {provider === "ctx" && accounts.ctx && <CtxAccountPanel walletId={walletId} status={accounts.ctx} compact />}
      {provider === "cardsrelay" && accounts.cardsrelay && <CardsRelayAccountPanel walletId={walletId} status={accounts.cardsrelay} compact />}
      {provider === "piggy" && accounts.piggy && <PiggyAccountPanel walletId={walletId} status={accounts.piggy} stored={piggyStored} compact />}
      {guest && <BitrefillGuest walletId={walletId} canSignIn={accounts.bitrefill !== null} email={guestEmail} onEmail={onGuestEmail} onBuy={onGuest} />}
    </Sheet>
  );
}

function BitrefillGuest({ walletId, canSignIn, email, onEmail, onBuy }: { walletId: string; canSignIn: boolean; email: string; onEmail: (email: string) => void; onBuy: () => void }) {
  const t = useT();
  const auth = useBitrefillAuth(walletId);
  const buy = (e: FormEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (email.trim()) onBuy();
  };
  return (
    <form className="form-stack" onSubmit={buy} data-testid="bitrefill-guest-email">
      <FormField label={t("giftCards.email")} hint={t("giftCards.bitrefill.receiptEmailHint")}>
        {(p) => (
          <input
            {...p}
            type="email"
            required
            maxLength={254}
            autoComplete="email"
            value={email}
            data-testid="bitrefill-guest-email-input"
            onChange={(e) => onEmail(e.target.value)}
          />
        )}
      </FormField>
      <div className="gift-actions">
        <DashButton type="submit" variant="filledBlue" disabled={auth.signingIn || !email.trim()} data-testid="bitrefill-guest-buy">
          {t("giftCards.quote")}
        </DashButton>
        {canSignIn &&
          (auth.signingIn ? (
            <DashButton variant="tintedGray" data-testid="bitrefill-cancel-sign-in" onClick={auth.cancelSignIn}>
              {t("giftCards.bitrefill.cancelSignIn")}
            </DashButton>
          ) : (
            <DashButton variant="tintedGray" disabled={auth.busy} data-testid="bitrefill-inline-signin" onClick={() => void auth.startSignIn()}>
              {t("giftCards.bitrefill.signInInstead")}
            </DashButton>
          ))}
      </div>
      {auth.signingIn && <p className="field-hint" role="status">{t("giftCards.bitrefill.signingIn")}</p>}
      {auth.error && <p className="form-problem" role="alert">{auth.error}</p>}
    </form>
  );
}
