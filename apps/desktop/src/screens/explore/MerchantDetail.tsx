// One merchant: how it takes Dash, its gift card sellers and discounts (the live offers of the
// providers that are on, and PiggyCards when signing in is the step left), and its locations nearest
// first, each with directions and a call. The actions pay in Dash and buy a gift card.

import { addressLines } from "../../format/addressLines";
import { useId, type ReactNode } from "react";
import type { Coord, ExploreLocation, MerchantDetail, MerchantSummary, ProviderOffer } from "../../api/generated/types";
import { openPayForm } from "../../app/ui";
import { ActionBar } from "../../components/ActionBar";
import { DashButton } from "../../components/basics";
import { liveSellers, sellerId } from "../../explore/model";
import { useMerchant } from "../../explore/queries";
import { useT } from "../../i18n";
import ctxLogo from "../giftCards/assets/ctx.svg";
import { formatDiscountBps, type UnifiedMerchant } from "../giftCards/model";
import { ExploreLogo, MerchantBadges, RowActions, useDistance } from "./parts";

/** What buying a gift card can do for a merchant: its live offer, PiggyCards' sign-in when that is
 * the missing step, or wait while the providers' lists load. */
export interface GiftActions {
  offer: UnifiedMerchant | null;
  loading: boolean;
  /** Asks for the gift card sellers, while the user has not agreed to them. */
  ask: (() => void) | null;
  /** Offered when PiggyCards sells this merchant and its account is not signed in. */
  piggySignIn: (() => void) | null;
  onBuy: (m: UnifiedMerchant) => void;
}

function orderLocations(locations: readonly ExploreLocation[], focused?: ExploreLocation | null): readonly ExploreLocation[] {
  if (!focused) return locations;
  const chosen = locations.find((l) => l.id === focused.id) ?? focused;
  return [chosen, ...locations.filter((l) => l.id !== chosen.id)];
}

export function MerchantDetailView({ net, id, at, gift, focused = null, inSheet = false }: { net: string; id: string; at: Coord | null; gift: GiftActions; focused?: ExploreLocation | null; inSheet?: boolean }) {
  const t = useT();
  const detail = useMerchant(net, id, at);
  if (detail.isPending)
    return (
      <div className="explore-detail is-loading" aria-busy="true" data-testid="explore-detail-loading">
        <span className="explore-logo is-large skeleton-block" />
        <span className="skeleton-line" style={{ width: "50%" }} />
        <span className="skeleton-line is-short" />
      </div>
    );
  if (detail.isError || !detail.data)
    return (
      <div className="explore-detail" role="alert" data-testid="explore-detail-missing">
        <p className="explore-muted">{detail.isError ? t("explore.list.failed") : t("explore.merchant.notFound")}</p>
      </div>
    );
  return <Detail net={net} d={detail.data} gift={gift} focused={focused} inSheet={inSheet} />;
}

function Detail({ net, d, gift, focused, inSheet }: { net: string; d: MerchantDetail; gift: GiftActions; focused: ExploreLocation | null; inSheet: boolean }) {
  const t = useT();
  const distance = useDistance();
  const m = d.summary;
  const locations = orderLocations(d.locations, focused);
  const nearest = locations[0] ?? null;
  // One place: its directions and call are the sheet's; several: each place has its own.
  const several = locations.length > 1;
  const dash = m.payment === "dash";
  const offer = gift.offer;
  // The live offers, and the directory's word for a seller they lack (PiggyCards before sign-in).
  const live = offer ? liveSellers(offer) : [];
  // The live offers, and from the directory only a seller one sign-in away here (PiggyCards on
  // mainnet): never one that is off or cannot sell on this network.
  const sellers = [
    ...live,
    ...d.providers.filter((p) => gift.piggySignIn && sellerId(p.provider) === "piggy" && !live.some((l) => sellerId(l.provider) === "piggy")).map((p) => ({ ...p, discountBps: 0, signIn: true })),
  ];
  const joinable = sellers.length > live.length;
  // Before the user agrees no live offer is known: the directory says a card is sold.
  const ask = !offer && !gift.loading && !joinable && (m.payment === "giftCard" || d.providers.length > 0) ? gift.ask : null;
  const kindLine =
    m.kind === "online" ? t("explore.merchant.online") : m.kind === "both" ? t("explore.merchant.onlineAndStores") : t("explore.merchant.locations", { count: m.locations });
  return (
    <div className="explore-detail" data-testid="explore-detail">
      <header className="explore-detail-head">
        <ExploreLogo net={net} id={m.merchantId} name={m.name} hasLogo={m.hasLogo} size="large" />
        <div className="explore-detail-title">
          {!inSheet && <h2 data-testid="explore-detail-name">{m.name}</h2>}
          <p className="explore-muted">
            {kindLine}
            {nearest?.distanceKm != null && ` · ${t("explore.merchant.away", { distance: distance(nearest.distanceKm) ?? "" })}`}
          </p>
          <MerchantBadges m={m} gift={offer !== null} discountBps={offer?.bestDiscountBps ?? 0} />
        </div>
      </header>

      <RowActions
        kind="merchant"
        id={nearest?.id ?? m.rowId}
        coord={several ? null : (nearest?.coord ?? null)}
        label={m.name}
        website={d.website !== null}
        phone={!several && (nearest ? nearest.phone : d.phone) !== null}
        testId="explore-detail-actions"
      />

      {sellers.length > 0 && <Sellers providers={sellers} onSignIn={gift.piggySignIn} />}

      <Locations m={m} locations={locations} />

      {(dash || offer || ask || (gift.loading && !joinable)) && (
        <ActionBar className="explore-detail-cta">
          {dash && (
            <DashButton variant="filledBlue" size="large" fill data-testid="explore-pay" onClick={() => openPayForm()}>
              {t("explore.merchant.payNow")}
            </DashButton>
          )}
          {offer ? (
            <DashButton variant={dash ? "tintedBlue" : "filledBlue"} size="large" fill data-testid="explore-buy-gift-card" onClick={() => gift.onBuy(offer)}>
              {t("explore.merchant.buyGiftCard")}
            </DashButton>
          ) : ask ? (
            <DashButton variant={dash ? "tintedBlue" : "filledBlue"} size="large" fill data-testid="explore-buy-gift-card" onClick={ask}>
              {t("explore.merchant.buyGiftCard")}
            </DashButton>
          ) : (
            !dash && (
              <DashButton variant="filledBlue" size="large" fill data-testid="explore-buy-gift-card" disabled>
                {t("explore.merchant.buyGiftCard")}
              </DashButton>
            )
          )}
        </ActionBar>
      )}
    </div>
  );
}

/** A place's two lines: its street, then its city and region; a place the directory gives no
 * address for reads as the merchant's name. `every`: each address line (a suite, a unit) before the
 * city, an ATM's as the directory gives them. */
export function placeLines(l: Pick<ExploreLocation, "address" | "city" | "territory">, name: string, every = false): [string, string] {
  const lines = every ? addressLines(l.address) : [addressLines(l.address)[0]];
  const parts = [...lines, l.city, l.territory].map((p) => p?.trim() ?? "").filter((p, i, all) => p !== "" && all.indexOf(p) === i);
  return parts.length === 0 ? [name, ""] : [parts[0], parts.slice(1).join(", ")];
}

/** A place as one row: its street over its city, then what follows (a distance, its actions). */
export function PlaceRow({ street, place, addressId, children }: { street: string; place: string; addressId?: string; children?: ReactNode }) {
  return (
    <li className="explore-location-row">
      <span className="explore-location-address" id={addressId}>
        <bdi>{street}</bdi>
        {place && <bdi className="explore-muted">{place}</bdi>}
      </span>
      {children}
    </li>
  );
}

/** The merchant's places, nearest first. One place is a row alone (the sheet's header says how far,
 * its actions are the sheet's); several are titled, each with its distance, directions and a call. */
function Locations({ m, locations }: { m: MerchantSummary; locations: readonly ExploreLocation[] }) {
  const t = useT();
  const distance = useDistance();
  const ids = useId();
  if (locations.length === 0) return null;
  const several = locations.length > 1;
  return (
    <section className="explore-detail-section">
      {several && <h3>{locations[0].distanceKm != null ? t("explore.merchant.nearest") : t("explore.merchant.allLocations")}</h3>}
      <ul className="explore-locations" role="list" data-testid="explore-locations">
        {locations.map((l) => {
          const [street, place] = placeLines(l, m.name);
          return (
            <PlaceRow key={l.id} street={street} place={place} addressId={several ? `${ids}-${l.id}` : undefined}>
              {several && l.distanceKm != null && <span className="explore-row-distance" id={`${ids}-${l.id}-far`}>{distance(l.distanceKm)}</span>}
              {several && <RowActions kind="merchant" id={l.id} coord={l.coord} label={m.name} website={false} phone={l.phone !== null} testId={`explore-location-${l.id}`} describedBy={`${ids}-${l.id}${l.distanceKm != null ? ` ${ids}-${l.id}-far` : ""}`} />}
            </PlaceRow>
          );
        })}
      </ul>
    </section>
  );
}

/** Where a merchant bought by gift card is, under its purchase: how far, directions, its website,
 * a call, and its places. Nothing while the directory reads it. */
export function MerchantPlaces({ net, id, at, focused = null }: { net: string; id: string; at: Coord | null; focused?: ExploreLocation | null }) {
  const t = useT();
  const distance = useDistance();
  const detail = useMerchant(net, id, at);
  const d = detail.data;
  if (!d) return null;
  const m = d.summary;
  const locations = orderLocations(d.locations, focused);
  const nearest = locations[0] ?? null;
  const several = locations.length > 1;
  const kindLine =
    m.kind === "online" ? t("explore.merchant.online") : m.kind === "both" ? t("explore.merchant.onlineAndStores") : t("explore.merchant.locations", { count: m.locations });
  return (
    <div className="explore-detail gift-merchant-places" data-testid="gift-merchant-places">
      <p className="explore-muted">
        {kindLine}
        {nearest?.distanceKm != null && ` · ${t("explore.merchant.away", { distance: distance(nearest.distanceKm) ?? "" })}`}
      </p>
      <RowActions
        kind="merchant"
        id={nearest?.id ?? m.rowId}
        coord={several ? null : (nearest?.coord ?? null)}
        label={m.name}
        website={d.website !== null}
        phone={!several && (nearest ? nearest.phone : d.phone) !== null}
        testId="gift-merchant-actions"
      />
      <Locations m={m} locations={locations} />
    </div>
  );
}

/** The gift card sellers side by side, the best discount first: one row each, its saving at the
 * end, or the sign-in that shows its price. */
function Sellers({ providers, onSignIn }: { providers: (ProviderOffer & { signIn?: boolean })[]; onSignIn: (() => void) | null }) {
  const t = useT();
  const sorted = [...providers].sort((a, b) => b.discountBps - a.discountBps);
  const best = !providers.some((p) => p.signIn) && sorted.length > 1 && sorted[0].discountBps > sorted[1].discountBps ? sorted[0].provider : null;
  return (
    <section className="explore-detail-section">
      <h3>{t("explore.merchant.sellers")}</h3>
      <ul className="explore-sellers" role="list" data-testid="explore-sellers">
        {sorted.map((p) => {
          return (
            <li key={p.provider} className={`explore-seller${p.provider === best ? " is-best" : ""}`} data-testid="explore-seller">
              <span className="explore-seller-name">
                <SellerMark provider={p.provider} />
                {p.denominations && <span className="explore-muted explore-seller-kind">{p.denominations === "fixed" ? t("explore.merchant.fixed") : t("explore.merchant.range")}</span>}
              </span>
              <span className="explore-seller-end">
                {p.provider === best && <span className="explore-badge is-best">{t("explore.merchant.best")}</span>}
                {p.signIn && onSignIn && (
                  <DashButton variant="tintedBlue" size="small" data-testid="explore-piggy-sign-in" onClick={onSignIn}>
                    {t("giftCards.joinToBuy")}
                  </DashButton>
                )}
                {p.discountBps > 0 && <span className="explore-seller-saving">{t("explore.merchant.discount", { percent: formatDiscountBps(p.discountBps) })}</span>}
              </span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** A seller, said once: CTX's logo is its name (and carries it for screen readers); the others
 * by name. */
function SellerMark({ provider }: { provider: string }) {
  const t = useT();
  const id = sellerId(provider);
  if (id === "ctx") return <img src={ctxLogo} className="explore-seller-logo is-wordmark" alt={t("giftCards.ctxName")} />;
  return <span className="explore-seller-mark">{id === "piggy" ? t("giftCards.piggyName") : id === "bitrefill" ? t("giftCards.bitrefillName") : id === "cardsrelay" ? t("giftCards.cardsrelayName") : provider}</span>;
}
