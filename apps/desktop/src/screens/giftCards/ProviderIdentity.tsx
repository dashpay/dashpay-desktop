import { useId, useState } from "react";
import { Dropdown, DropdownChevron } from "../../components/Dropdown";
import { useT } from "../../i18n";
import ctxLogo from "./assets/ctx.svg";
import { useCardCountryName } from "./country";
import {
  formatDiscountBps,
  formatMoney,
  type NoPrice,
  type ProviderCatalog,
  type ProviderId,
  type ProviderOffer,
  type UnifiedMerchant,
} from "./model";

/** Logos that spell the provider's name. */
const WORDMARKS: Partial<Record<ProviderId, string>> = { ctx: ctxLogo };

const NAME_KEYS = {
  ctx: "giftCards.ctxName",
  piggy: "giftCards.piggyName",
  bitrefill: "giftCards.bitrefillName",
  cardsrelay: "giftCards.cardsrelayName",
} as const;

const PROVIDER_IDS = Object.keys(NAME_KEYS) as ProviderId[];

export function useProviderName(): (provider: ProviderId) => string {
  const t = useT();
  return (provider) => t(NAME_KEYS[provider]);
}

/** The providers that list this merchant, in the order the list row and detail page show them. */
export function merchantProviders(merchant: UnifiedMerchant): ProviderId[] {
  const out: ProviderId[] = [];
  if (merchant.ctxOffers.length > 0) out.push("ctx");
  if (merchant.piggy) out.push("piggy");
  if (merchant.bitrefill) out.push("bitrefill");
  if (merchant.cardsrelayOffers.length > 0) out.push("cardsrelay");
  return out;
}

/** A seller said once: CTX's logo spells its name, so it stands alone (named for screen readers);
 * the others by name, without a mark beside it. */
export function ProviderIdentity({ provider, context }: {
  provider: ProviderId;
  context?: "soldBy" | "paymentGoesTo";
}) {
  const t = useT();
  const name = t(NAME_KEYS[provider]);
  const wordmark = WORDMARKS[provider];
  const said = context === "soldBy" ? t("giftCards.soldBy", { provider: name }) : context === "paymentGoesTo" ? t("giftCards.paymentGoesTo", { provider: name }) : name;
  return (
    <span className="gift-provider" data-provider={provider} data-testid={`gift-provider-${provider}`}>
      {wordmark && !context ? (
        <img src={wordmark} className="gift-provider-logo" alt={name} />
      ) : (
        <span className="gift-provider-name">{said}</span>
      )}
    </span>
  );
}

/** Where a seller's card works, beside the seller's name; nothing for a country the app doesn't know. */
export function WorksIn({ country }: { country: string | null }) {
  const t = useT();
  const name = useCardCountryName()(country);
  return name && <span className="gift-works-in" data-testid="gift-works-in">{t("giftCards.worksIn", { country: name })}</span>;
}

function useDenominations(): (catalog: ProviderCatalog, currency: string) => string {
  const t = useT();
  return (catalog, currency) => {
    const shown = catalog.fixedValues.slice(0, 5).map((v) => formatMoney(v, currency));
    if (catalog.fixedValues.length > 5) shown.push(t("giftCards.moreValues", { count: catalog.fixedValues.length - 5 }));
    if (catalog.range) shown.push(t("giftCards.range", { min: formatMoney(catalog.range.min, currency), max: formatMoney(catalog.range.max, currency) }));
    return shown.join(t("common.listSeparator"));
  };
}

/** A seller of this merchant's card, as the picker lists it. */
export interface Seller {
  provider: ProviderId;
  /** What it sells; `null` while that is not known. */
  catalog: ProviderCatalog | null;
  /** Why it has no price for the chosen amount, or at all. */
  noPrice?: NoPrice;
  signInNeeded: boolean;
}

interface Choice {
  offers: readonly ProviderOffer[];
  cents: number | null;
  /** More than one card is chosen: each price is said to be one card's. */
  several?: boolean;
  currency: string;
}

const offerOf = (seller: Seller, { offers, cents }: Choice) => (cents === null ? null : (offers.find((o) => o.provider === seller.provider) ?? null));

/** Whether the picker takes it: it sells the chosen amount, its sign-in is missing, or it is to be asked again. */
export const canPick = (seller: Seller, choice: Choice): boolean =>
  seller.noPrice ? seller.noPrice !== "loading" : seller.catalog !== null && (choice.cents === null || offerOf(seller, choice) !== null);

/** What a seller takes off the card's value or adds to it, for the chosen amount or at most; nothing when unknown. */
function SellerSaving({ seller, choice }: { seller: Seller; choice: Choice }) {
  const t = useT();
  const offer = offerOf(seller, choice);
  const bps = offer ? offer.discountBps : (seller.catalog?.discountBps ?? null);
  const upTo = offer === null && seller.catalog?.discountVaries === true;
  if (bps === null || seller.noPrice || !canPick(seller, choice) || (upTo && bps <= 0)) return null;
  return (
    <span className={`gift-offer-discount${bps > 0 ? " is-saving" : bps < 0 ? " is-premium" : ""}`}>
      {bps > 0
        ? t(upTo ? "giftCards.saveUpTo" : "giftCards.saveBadge", { percent: formatDiscountBps(bps) })
        : bps < 0
          ? t("giftCards.premiumBadge", { percent: formatDiscountBps(bps) })
          : t("giftCards.noDiscount")}
    </span>
  );
}

function SignInNeeded() {
  return <span className="gift-sign-in-needed">{useT()("giftCards.signInNeeded")}</span>;
}

const NO_PRICE = { loading: "giftCards.offerLoading", failed: "giftCards.offerFailed", signIn: "giftCards.joinToBuy" } as const;

/** One seller in the picker's list. */
export function SellerOffer({ seller, choice }: { seller: Seller; choice: Choice }) {
  const t = useT();
  const denominations = useDenominations();
  const offer = offerOf(seller, choice);
  const line = seller.noPrice || !seller.catalog
    ? t(NO_PRICE[seller.noPrice ?? "failed"])
    : !canPick(seller, choice)
      ? t("giftCards.offerNotThisAmount")
      : offer && offer.paymentCents !== null
        ? t(choice.several ? "giftCards.offerEach" : "giftCards.offerTotal", { total: formatMoney(offer.paymentCents, choice.currency) })
        : denominations(seller.catalog, choice.currency);
  return (
    <span className="gift-offer-body">
      <span className="gift-offer-head">
        <ProviderIdentity provider={seller.provider} />
        <SellerSaving seller={seller} choice={choice} />
      </span>
      <span className="gift-offer-values">{line}</span>
      {seller.signInNeeded && <SignInNeeded />}
    </span>
  );
}

/** The sellers of this merchant, the chosen one on the trigger and all of them in a list over the page; picking one
 * re-quotes with it. The trigger keeps its height, whatever it says. */
export function ProviderPicker({ sellers, selected, passedOver = null, passedOverCount = false, disabled = false, onSelect, ...choice }: Choice & {
  sellers: readonly Seller[];
  selected: ProviderId;
  /** The seller wanted first, when it does not sell the chosen amount. */
  passedOver?: ProviderId | null;
  /** It sells the amount, only not as many cards of it. */
  passedOverCount?: boolean;
  disabled?: boolean;
  onSelect: (provider: ProviderId) => void;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const labelId = useId();
  const valueId = useId();
  const name = useProviderName();
  const chosen = sellers.find((s) => s.provider === selected);
  const reason = (provider: ProviderId, count: boolean) => t(count ? "giftCards.preferredFewer" : "giftCards.preferredUnavailable", { preferred: name(provider) });
  const passedOverText = passedOver && reason(passedOver, passedOverCount);
  const percent = formatDiscountBps(8888);
  const lines = [
    ...PROVIDER_IDS.map((provider) => reason(provider, false)),
    reason("piggy", true),
    ...Object.values(NO_PRICE).map((key) => t(key)),
    ...(["giftCards.saveBadge", "giftCards.saveUpTo", "giftCards.premiumBadge"] as const).map((key) => t(key, { percent })),
  ];
  return (
    <div className="gift-provider-field">
      <span className="detail-label" id={labelId}>{t("giftCards.providerOffers")}</span>
      <Dropdown
        open={open}
        onOpenChange={setOpen}
        value={selected}
        options={sellers.map((seller) => ({
          value: seller.provider,
          text: name(seller.provider),
          testId: `gift-offer-${seller.provider}`,
          disabled: !canPick(seller, choice),
          content: <SellerOffer seller={seller} choice={choice} />,
        }))}
        onPick={onSelect}
        label={t("giftCards.providerOffers")}
        testId="gift-provider-offers"
        triggerProps={{
          className: "select-trigger gift-provider-trigger",
          disabled,
          id: valueId,
          "aria-labelledby": `${labelId} ${valueId}`,
          "data-testid": "gift-provider-picker",
          "data-provider": selected,
        }}
        trigger={
          <>
            <span className="gift-offer-body">
              <span className="gift-offer-head">
                <ProviderIdentity provider={selected} />
                {chosen?.signInNeeded && <SignInNeeded />}
              </span>
              <span className="gift-provider-line">
                {passedOverText ? (
                  <span data-testid="gift-preferred-unavailable">{passedOverText}</span>
                ) : (
                  <span>{chosen && (chosen.noPrice ? t(NO_PRICE[chosen.noPrice]) : <SellerSaving seller={chosen} choice={choice} />)}</span>
                )}
                {/* Unseen, all the line may come to say, whoever answers: it is as tall as the longest from the start. */}
                {lines.map((text) => (
                  <span key={text} className="gift-provider-line-room" data-line={text} aria-hidden="true" />
                ))}
              </span>
            </span>
            <DropdownChevron />
          </>
        }
      />
      <div className="sr-only" role="status">
        {passedOverText && (
          <>
            <p>{passedOverText}</p>
            <p>{t("giftCards.paymentGoesTo", { provider: name(selected) })}</p>
          </>
        )}
      </div>
    </div>
  );
}

/** The quote's "Pay to" row: always the provider whose offer is being quoted and paid. */
export function QuoteProviderRow({ provider }: { provider: ProviderId }) {
  const t = useT();
  return (
    <div className="gift-summary-row" data-testid="gift-summary-provider" data-provider={provider}>
      <dt>{t("giftCards.paymentRecipient")}</dt>
      <dd><ProviderIdentity provider={provider} /></dd>
    </div>
  );
}
