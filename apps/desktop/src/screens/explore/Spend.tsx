// Stores: one list of places to spend, nearby, online or all. The directory's merchants and the gift
// card providers' merchants are one set (explore/merge.ts): a row says what applies, "Dash
// accepted", "Gift card" and the best saving, and the filters choose either. A window shows the
// list and the chosen merchant side by side; a phone opens the merchant in a sheet. Buying a gift
// card starts from the merchant; My gift cards sits beside the filters.

import { onlineManager } from "@tanstack/react-query";
import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import type { Bounds, ExploreLocation, MerchantScope, MerchantSummary, NetworkInfo, WalletSummary } from "../../api/generated/types";
import { lockUnconfirmed, useWalletGateClosed, walletGateClosed } from "../../api/lockGate";
import { device } from "../../app/device";
import { useCompact } from "../../app/layout";
import { useSubPage } from "../../app/navigation";
import { isShellCovered, useShellCovered } from "../../app/returnCover";
import { useTopBarCuts } from "../../components/topBarCuts";
import { ActionOnPhone } from "../../components/adaptive";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { directoryRowKey, duplicateMerchantIds, mergeStoreRows, rowDiscount, type StoreRow } from "../../explore/merge";
import { DEFAULT_SPEND_FILTERS, defaultSpendScope, distanceUnit, filtersChanged, isPerLocation, merchantQuery, monogram, monogramTone, nearestLine, radiusSteps, sellerId, withoutGiftCardStores, type SpendFilters } from "../../explore/model";
import { useCachedLogos, useGiftCardStores, useMerchant, useMerchants, useTerritories } from "../../explore/queries";
import { armLocateOnReturn, autoLocateExploreSpot, consumeLocateOnReturn, locateExploreSpot, shouldAutoLocateExplore } from "../../explore/spot";
import { useT } from "../../i18n";
import { GiftAccountsSheet, GiftBuyPane, setGiftCountry, useGiftCatalog, useGiftCountry } from "../giftCards/GiftCards";
import { FavoriteStar } from "../giftCards/FavoriteStar";
import { merchantSections, useGiftFavorites } from "../giftCards/favorites";
import { MerchantLogo } from "../giftCards/MerchantLogo";
import { useCardCountryName } from "../giftCards/country";
import { cardCountry, storesSearched, SUPPORTED_COUNTRIES, type UnifiedMerchant } from "../giftCards/model";
import { merchantProviders } from "../giftCards/ProviderIdentity";
import { useGiftSellers } from "../giftCards/sellers";
import { GiftServicesSheet } from "../services/ServicesSheet";
import { sellersRefused, setSellersRefused } from "../../services/agreed";
import { useGiftCardsAutoOn } from "./giftAutoOn";
import { useSearchOverMap } from "./searchOverMap";
import { MapBox, mapSupported, type MapPoint } from "./map/MapBox";
import { MerchantDetailView, MerchantPlaces, type GiftActions } from "./MerchantDetail";
import {
  DropdownField,
  EXPLORE_ICONS,
  ExploreLogo,
  Glyph20,
  LocationBar,
  MerchantBadges,
  PlaceSheet,
  PNG_DATA_URL,
  SearchBox,
  SkeletonRows,
  useDistance,
  useExploreLocateFailure,
  useExploreLocating,
  useExploreSpot,
} from "./parts";

let lastScope: MerchantScope | null = null;
let lastFilters: SpendFilters = DEFAULT_SPEND_FILTERS;
const NO_STORES: readonly MerchantSummary[] = [];

const GIFT_GLYPH = <path d="M3.5 8h13v8.5a.8.8 0 0 1-.8.8H4.3a.8.8 0 0 1-.8-.8V8Zm-1-3h15v3h-15zM10 5v12.3M10 5C9 3 6.5 2.6 6 4c-.4 1.2 1.6 1 4 1Zm0 0c1-2 3.5-2.4 4-1 .4 1.2-1.6 1-4 1Z" />;

export function SpendTab({
  net,
  wallet,
  network,
  onMyCards,
  everything = false,
}: {
  net: string;
  wallet: WalletSummary;
  network: NetworkInfo;
  onMyCards: () => void;
  /** Opens on every merchant (All, any payment, anywhere), whatever was chosen last. */
  everything?: boolean;
}) {
  const t = useT();
  const compact = useCompact();
  const spot = useExploreSpot();
  const locating = useExploreLocating();
  const locateFailure = useExploreLocateFailure();
  const shellCovered = useShellCovered();
  const gateClosed = useWalletGateClosed();
  const [scope, setScopeState] = useState<MerchantScope>(() => (everything ? (lastScope = "all") : (lastScope ?? defaultSpendScope(device.info.mobile))));
  const [filters, setFiltersState] = useState<SpendFilters>(() => (everything ? (lastFilters = { ...lastFilters, payment: "any", territory: null }) : lastFilters));
  const [text, setText] = useState("");
  const query = useDeferredValue(text);
  const [placeOpen, setPlaceOpen] = useState(false);
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [accountsOpen, setAccountsOpen] = useState(false);
  const [chosen, setChosen] = useState<string | null>(null);
  const [mapBounds, setMapBounds] = useState<Bounds | null>(null);
  const [buying, setBuying] = useState<{ merchant: UnifiedMerchant; place: MerchantSummary | null; focused: ExploreLocation | null } | null>(null);
  const search = useSearchOverMap(text, buying !== null);
  // Each start of a purchase is a fresh one, even for the merchant already open.
  const [buyRun, setBuyRun] = useState(0);
  const [unit] = useState(() => distanceUnit());
  const distance = useDistance();
  // Until the user agrees to the gift card sellers, Stores is the directory alone. It asks by itself
  // once; after a no, a gift card's button or an empty list's asks again. Agreed, the sellers turn on (giftAutoOn.ts).
  const { sellers, ask } = useGiftSellers(network);
  const [asking, setAsking] = useState(() => ask && !sellersRefused(net));
  // Also when a seller not yet agreed to was turned on in Settings, once Stores shows again.
  useEffect(() => {
    if (ask && !sellersRefused(net)) setAsking(true);
  }, [ask, net]);
  useGiftCardsAutoOn(network, !ask);
  const catalog = useGiftCatalog(wallet, network);
  const spotKey = spot ? `${spot.at.lat},${spot.at.lon}` : "";
  useEffect(() => {
    setMapBounds(null);
  }, [spotKey]);
  const setScope = (s: MerchantScope) => {
    lastScope = s;
    setScopeState(s);
    setMapBounds(null);
  };
  const setFilters = (f: SpendFilters) => {
    if (f.radiusStep !== filters.radiusStep || f.territory !== filters.territory) setMapBounds(null);
    lastFilters = f;
    setFiltersState(f);
  };
  const needsPlace = scope === "nearby" && !spot;
  const locatingPlace = needsPlace && (locating || shouldAutoLocateExplore());
  useEffect(() => {
    if (!needsPlace || asking || shellCovered || gateClosed || lockUnconfirmed()) return;
    const ready = () => document.visibilityState === "visible" && !isShellCovered() && !walletGateClosed() && !lockUnconfirmed();
    const run = () => {
      if (!ready()) return;
      if (shouldAutoLocateExplore()) autoLocateExploreSpot();
      else if (consumeLocateOnReturn()) void locateExploreSpot();
    };
    run();
    document.addEventListener("visibilitychange", run);
    window.addEventListener("focus", run);
    return () => {
      document.removeEventListener("visibilitychange", run);
      window.removeEventListener("focus", run);
    };
  }, [needsPlace, asking, shellCovered, gateClosed]);
  const at = scope === "online" ? null : (spot?.at ?? null);
  const activeBounds = scope === "online" ? null : mapBounds;
  const perLocation = isPerLocation(scope, query, activeBounds);
  const q = merchantQuery(query, scope, filters, at, unit, 0, activeBounds);
  const { storesSellCards } = catalog;
  const list = useMerchants(net, storesSellCards ? q : withoutGiftCardStores(q), !needsPlace);
  const items = useMemo(() => list.data?.pages.flatMap((p) => p.items) ?? [], [list.data]);
  // Provider merchants join only All and Online, unfiltered by Dash, a region or a map viewport:
  // there the directory's gift card stores, read up front, keep the count and the rows from moving.
  // Without a search they are read wherever a favorite or a recent purchase may lead the list from a
  // later page.
  const sellersJoin = scope !== "nearby" && !activeBounds && filters.payment !== "dash" && !filters.territory;
  const providerRows = catalog.merchants.length > 0 && sellersJoin;
  // A search anywhere may find a seller's card by the stores it pays at.
  const sellersListed = sellersJoin || (filters.payment !== "dash" && query.trim() !== "");
  const { favorites } = useGiftFavorites(wallet.walletId, network.dirName);
  const pins = catalog.merchants.length > 0 && filters.payment !== "dash" && !query.trim() && (favorites.size > 0 || catalog.orders.length > 0);
  const stores = useGiftCardStores(net, q, !needsPlace && (providerRows || pins) && storesSellCards);
  const giftStores = storesSellCards && !needsPlace && filters.payment !== "dash" ? stores.data : NO_STORES;
  const merged = useMemo(
    () =>
      mergeStoreRows(items, !list.hasNextPage, catalog.merchants, {
        text: query,
        scope,
        payment: filters.payment,
        sort: filters.sort,
        located: at !== null,
        territory: scope === "nearby" || activeBounds ? null : filters.territory,
        bounded: activeBounds !== null,
      }, giftStores ?? null),
    [items, list.hasNextPage, catalog.merchants, query, scope, filters.payment, filters.sort, at, filters.territory, activeBounds, giftStores],
  );
  // Until the first stores are in, a provider row may be a directory merchant on a later page: those
  // rows and the count wait for them (a later search keeps the last stores meanwhile).
  const storesPending = providerRows && storesSellCards && stores.isPending;
  const rows = needsPlace ? [] : storesPending ? merged.rows.filter((r) => r.directory) : merged.rows;
  // Listing places, a card known to pay at a chain's stores has none to count.
  const total = (list.data?.pages[0]?.total ?? 0) + (perLocation ? 0 : merged.count);
  const catalogWait = filters.sort === "discount" && ((catalog.loading && onlineManager.isOnline()) || storesPending);
  const starved = rows.length === 0 && !needsPlace && !catalogWait && !list.isError && list.hasNextPage && !list.isFetching;
  useEffect(() => {
    if (starved) void list.fetchNextPage();
  }, [starved, items.length]); // eslint-disable-line react-hooks/exhaustive-deps
  // Favorite gift card merchants lead the list, else the ones bought from lately; a search shows
  // every match in its own order.
  const pinnedHeld = useRef(new Set<string>());
  const sections = useMemo(() => {
    if (query.trim()) return { pinned: [] as StoreRow[], hasFavorites: false, rest: rows };
    const held = storesPending ? merged.held.filter((r) => r.directory) : merged.held;
    const gifts = [...rows, ...held].filter((r) => r.gift !== null);
    const { pinned, hasFavorites } = merchantSections(gifts.map((r) => r.gift!), catalog.orders, favorites);
    const order = new Map(pinned.map((m, i) => [m.key, i]));
    const first = gifts.filter((r) => order.has(r.gift!.key)).sort((a, b) => order.get(a.gift!.key)! - order.get(b.gift!.key)!);
    for (const r of first) if (held.includes(r)) pinnedHeld.current.add(r.key);
    const unpinned = held.filter((r) => pinnedHeld.current.has(r.key) && !(r.gift && order.has(r.gift.key)));
    return { pinned: first, hasFavorites, rest: [...rows.filter((r) => !(r.gift && order.has(r.gift.key))), ...unpinned] };
  }, [rows, merged.held, storesPending, query, catalog.orders, favorites]);
  const changed = filtersChanged(filters, scope, activeBounds !== null);
  const focusLocation = perLocation || activeBounds !== null;
  const split = !compact;
  const allRows = useMemo(() => [...sections.pinned, ...sections.rest], [sections]);
  const selected = (chosen && allRows.some((r) => r.key === chosen) ? chosen : null) ?? (split ? (allRows[0]?.key ?? null) : null);
  const selectedRow = allRows.find((r) => r.key === selected) ?? null;
  const dupes = useMemo(() => duplicateMerchantIds(items), [items]);
  const located = useMemo(() => (scope === "online" ? [] : items.filter((m) => m.nearest?.coord)), [items, scope]);
  const logoIds = useMemo(() => [...new Set(located.filter((m) => m.hasLogo).map((m) => m.merchantId))], [located]);
  const logos = useCachedLogos(net, logoIds);
  const points = useMemo(
    (): MapPoint[] =>
      located.map((m) => {
        const logo = logos.get(m.merchantId) ?? null;
        const label = perLocation ? [m.name, nearestLine(m)].filter(Boolean).join(", ") : m.name;
        return {
          id: directoryRowKey(m, perLocation, dupes),
          at: m.nearest!.coord!,
          kind: "merchant",
          label,
          text: monogram(m.name),
          tone: monogramTone(m.name),
          logo: logo && PNG_DATA_URL.test(logo) ? logo : null,
        };
      }),
    [located, logos, perLocation, dupes],
  );
  const buy = (m: UnifiedMerchant, place: MerchantSummary | null = null) => {
    if (!split) setChosen(null);
    setBuying({ merchant: m, place, focused: focusLocation ? (place?.nearest ?? null) : null });
    setBuyRun((n) => n + 1);
  };
  // A merchant with a live gift card offer opens its purchase, its places under it: a known
  // merchant's card is two taps from the search. Any other opens its card. A pin opens the same.
  const open = (row: StoreRow) => {
    setChosen(row.key);
    if (row.gift) buy(row.gift, row.directory);
    else setBuying(null);
  };
  const pinned = (key: string) => {
    const row = [...sections.pinned, ...sections.rest].find((r) => r.key === key);
    if (row) return open(row);
    setBuying(null);
    setChosen(key);
  };
  useSubPage(!split && buying !== null, buying?.merchant.name ?? "", () => setBuying(null));
  // The top bar names the merchant; where it cuts the name, the card under it names it whole.
  const nameCut = useTopBarCuts(buying?.merchant.name ?? "", !split && buying !== null);
  const giftActions = (row: StoreRow | null): GiftActions => ({
    offer: row?.gift ?? null,
    loading: catalog.loading,
    ask: ask ? () => setAsking(true) : null,
    piggySignIn: catalog.piggyJoinable ? () => setAccountsOpen(true) : null,
    onBuy: (m) => buy(m, row?.directory ?? null),
  });
  const map = at && !needsPlace && scope !== "online" && mapSupported() && (
    <MapBox
      points={points}
      center={at}
      selected={selected}
      onSelect={pinned}
      bounds={activeBounds}
      onBoundsChange={setMapBounds}
      resetKey={`${scope}:${filters.radiusStep}:${filters.territory ?? ""}`}
      testId="explore-map"
    />
  );
  // A search that finds nothing says so in the list; the place's count would only repeat it.
  const counted =
    needsPlace || list.isPending || storesPending || (query.trim() !== "" && total === 0)
      ? null
      : t(perLocation ? "explore.merchant.locations" : "explore.list.results", { count: total });

  const header = (
    <div className="explore-controls">
      <div className="explore-search-row">
        <SearchBox value={text} onChange={setText} onTyping={search.onTyping} label={t("explore.search.merchants")} testId="explore-search" />
        <button type="button" className="explore-filter-button" data-testid="explore-filters" aria-haspopup="dialog" aria-label={t("explore.filters.open")} onClick={() => setFiltersOpen(true)}>
          <Glyph20>{EXPLORE_ICONS.filter}</Glyph20>
          <span>{t("explore.filters.open")}</span>
          {changed > 0 && <span className="explore-filter-count">{changed}</span>}
        </button>
        {catalog.on && !compact && (
          <button type="button" className="explore-filter-button explore-my-cards" data-testid="explore-my-cards" aria-label={t("giftCards.myCards")} title={t("giftCards.myCards")} onClick={onMyCards}>
            <Glyph20>{GIFT_GLYPH}</Glyph20>
            <span>{t("giftCards.myCards")}</span>
          </button>
        )}
      </div>
      <div className="segmented explore-scope" role="group" aria-label={t("explore.scope.label")} data-testid="explore-scope">
        {(["nearby", "online", "all"] as const).map((s) => (
          <button key={s} type="button" className="segment" aria-pressed={scope === s} data-testid={`explore-scope-${s}`} onClick={() => setScope(s)}>
            {t(`explore.scope.${s}`)}
          </button>
        ))}
      </div>
      <LocationBar current={spot} place={scope !== "online"} area={activeBounds !== null} locating={locating || locatingPlace} count={counted} onChange={() => setPlaceOpen(true)} testId="explore-location" />
      {catalog.on && compact && !(map ? search.searching : text.trim()) && (
        <ul className="ph-group" role="list">
          <li>
            <ActionOnPhone variant="tintedGray" icon="giftCard" data-testid="explore-my-cards" onClick={onMyCards}>
              {t("giftCards.myCards")}
            </ActionOnPhone>
          </li>
        </ul>
      )}
    </div>
  );

  let body;
  if (locatingPlace) body = <SkeletonRows />;
  else if (needsPlace) {
    const denied = locateFailure === "denied";
    const off = locateFailure === "off";
    const unavailable = locateFailure === "unavailable";
    const message = denied
      ? t("explore.location.denied")
      : off
        ? t("explore.location.off")
        : unavailable
          ? t("explore.location.unavailable")
          : t("explore.location.needPlace");
    body = (
      <div className="explore-empty card-l1" data-testid="explore-need-place">
        <span className="explore-empty-icon" aria-hidden="true">
          <Glyph20>{EXPLORE_ICONS.pin}</Glyph20>
        </span>
        <p className="explore-muted" role={locateFailure ? "status" : undefined}>{message}</p>
        {denied && device.info.capabilities.appSettings && (
          <DashButton
            variant="tintedBlue"
            data-testid="explore-need-place-settings"
            onClick={() => {
              armLocateOnReturn();
              void device.openAppSettings().then((opened) => {
                if (!opened) consumeLocateOnReturn();
              });
            }}
          >
            <Glyph20>{EXPLORE_ICONS.settings}</Glyph20>
            {t("explore.location.settings")}
          </DashButton>
        )}
        {off && device.info.capabilities.locationSettings && (
          <DashButton
            variant="tintedBlue"
            data-testid="explore-need-place-turn-on"
            onClick={() => {
              armLocateOnReturn();
              void device.openLocationSettings().then((opened) => {
                if (!opened) consumeLocateOnReturn();
              });
            }}
          >
            <Glyph20>{EXPLORE_ICONS.settings}</Glyph20>
            {t("explore.location.turnOn")}
          </DashButton>
        )}
        {unavailable && (
          <DashButton variant="tintedBlue" data-testid="explore-need-place-retry" onClick={() => void locateExploreSpot()}>
            {t("explore.setup.retry")}
          </DashButton>
        )}
      </div>
    );
  }
  else if (list.isError)
    body = (
      <div className="explore-empty card-l1" role="alert" data-testid="explore-list-failed">
        <h3>{t("explore.list.failed")}</h3>
        <DashButton variant="tintedBlue" onClick={() => void list.refetch()}>
          {t("explore.setup.retry")}
        </DashButton>
      </div>
    );
  else if (list.isPending || catalogWait || (rows.length === 0 && (list.hasNextPage || (sellersListed && catalog.loading && onlineManager.isOnline())))) body = <SkeletonRows />;
  else if (rows.length === 0 && sellersListed && catalog.failed.length > 0)
    // Without a seller's list, "no matches" would not be known.
    body = (
      <div className="explore-empty card-l1" role="alert" data-testid="explore-sellers-failed">
        {catalog.failed.map((f) => (
          <h3 key={f.provider}>{f.message}</h3>
        ))}
        <DashButton variant="tintedBlue" onClick={() => catalog.failed.forEach((f) => void f.retry())}>
          {t("explore.setup.retry")}
        </DashButton>
      </div>
    );
  else if (rows.length === 0)
    body = (
      <div className="explore-empty card-l1" data-testid="explore-empty">
        <p className="explore-muted">
          {query.trim()
            ? t("explore.list.emptySearch", { text: query.trim() })
            : activeBounds
              ? t("explore.list.emptyArea")
              : scope === "nearby"
                ? t("explore.list.emptyNearby", { distance: distance(radiusSteps(unit)[filters.radiusStep].km) ?? "" })
                : t("explore.list.emptyFiltered")}
        </p>
        {changed > 0 && (
          <DashButton variant="tintedBlue" onClick={() => setFilters(DEFAULT_SPEND_FILTERS)}>
            {t("explore.list.clearFilters")}
          </DashButton>
        )}
        {sellersJoin && ask && (
          <DashButton variant="tintedBlue" data-testid="explore-empty-ask" onClick={() => setAsking(true)}>
            {t("explore.merchant.buyGiftCard")}
          </DashButton>
        )}
      </div>
    );
  else
    body = (
      <>
        {sections.pinned.length > 0 && (
          <>
            <h3 className="explore-section-title">{t(sections.hasFavorites ? "giftCards.favorites" : "giftCards.recent")}</h3>
            <ul className="explore-list card-l1" role="list" data-testid="explore-pinned">
              {sections.pinned.map((r) => (
                <MerchantRow
                  key={r.key}
                  net={net}
                  row={r}
                  wallet={wallet}
                  catalog={catalog}
                  selected={split && r.key === selected}
                  onOpen={() => open(r)}
                  distance={distance(r.directory?.nearest?.distanceKm)}
                />
              ))}
            </ul>
            {sections.rest.length > 0 && <h3 className="explore-section-title">{t("giftCards.moreMerchants")}</h3>}
          </>
        )}
        <ul className="explore-list card-l1" role="list" data-testid="explore-merchants" aria-busy={list.isFetching} hidden={sections.rest.length === 0}>
          {sections.rest.map((r) => (
            <MerchantRow
              key={r.key}
              net={net}
              row={r}
              query={query}
              wallet={wallet}
              catalog={catalog}
              selected={split && r.key === selected}
              onOpen={() => open(r)}
              distance={distance(r.directory?.nearest?.distanceKm)}
            />
          ))}
        </ul>
        {list.hasNextPage && (
          <DashButton variant="tintedGray" fill className="explore-more" data-testid="explore-more" disabled={list.isFetchingNextPage} onClick={() => void list.fetchNextPage()}>
            {list.isFetchingNextPage ? t("explore.list.loading") : t("explore.list.more")}
          </DashButton>
        )}
      </>
    );

  // "Choose another store": back to every merchant.
  const otherStore = () => {
    setBuying(null);
    setText("");
    setScope("all");
    setFilters({ ...filters, payment: "any", territory: null });
  };
  // PiggyCards lists its cards only once signed in: where the directory says it sells this one (on
  // mainnet, where it works), the store page offers it one sign-in away.
  const placeDetail = useMerchant(net, catalog.piggyJoinable ? (buying?.place?.merchantId ?? null) : null, at);
  const joinOffers = placeDetail.isLoading ? null : placeDetail.data?.providers.some((p) => sellerId(p.provider) === "piggy") ? [{ provider: "piggy" as const }] : [];
  const buyPane = buying && (
    <GiftBuyPane
      key={buyRun}
      wallet={wallet}
      network={network}
      merchant={buying.merchant}
      onClose={() => setBuying(null)}
      onOtherStore={otherStore}
      details={buying.place && <MerchantPlaces net={net} id={buying.place.merchantId} at={at} focused={buying.focused} />}
      signInOffers={joinOffers}
    />
  );
  if (!split && buyPane) return <div className={nameCut ? "explore-buying is-name-cut" : "explore-buying"}>{buyPane}</div>;
  return (
    <div className={split ? "explore-split" : "explore-stack"}>
      <div className="explore-list-pane">
        {split ? header : map}
        <div ref={search.sheet} className={map && !split ? "explore-sheet" : "explore-sheet-off"} data-searching={search.searching || undefined}>
          {split ? map : header}
          {body}
        </div>
      </div>
      {split &&
        (buyPane ?? (
          <aside className="explore-detail-pane card-l1" aria-label={t("explore.tabs.spend")} data-testid="explore-detail-pane">
            {selectedRow?.directory ? (
              <MerchantDetailView key={selectedRow.key} net={net} id={selectedRow.directory.merchantId} at={at} gift={giftActions(selectedRow)} focused={focusLocation ? selectedRow.directory.nearest : null} />
            ) : (
              <div className="explore-detail-empty">
                <Glyph20 className="explore-detail-empty-glyph">{EXPLORE_ICONS.store}</Glyph20>
              </div>
            )}
          </aside>
        ))}
      {!split && selectedRow?.directory && (
        <Sheet title={selectedRow.name} onClose={() => setChosen(null)} width="large" testId="explore-merchant-sheet">
          <MerchantDetailView net={net} id={selectedRow.directory.merchantId} at={at} gift={giftActions(selectedRow)} focused={focusLocation ? selectedRow.directory.nearest : null} inSheet />
        </Sheet>
      )}
      {asking && ask && (
        <GiftServicesSheet
          sellers={sellers}
          onAgreed={() => setAsking(false)}
          onClose={() => {
            setSellersRefused(net, true);
            setAsking(false);
          }}
        />
      )}
      {accountsOpen && <GiftAccountsSheet wallet={wallet} catalog={catalog} onClose={() => setAccountsOpen(false)} />}
      {placeOpen && <PlaceSheet net={net} onPick={() => setMapBounds(null)} onClose={() => setPlaceOpen(false)} />}
      {filtersOpen && <FilterSheet net={net} scope={scope} value={filters} onApply={setFilters} onClose={() => setFiltersOpen(false)} />}
    </div>
  );
}

function MerchantRow({ net, row, query = "", wallet, catalog, selected, onOpen, distance }: {
  net: string;
  row: StoreRow;
  /** The search that lists it. */
  query?: string;
  wallet: WalletSummary;
  catalog: ReturnType<typeof useGiftCatalog>;
  selected: boolean;
  onOpen: () => void;
  distance: string | null;
}) {
  const t = useT();
  const m = row.directory;
  const country = useGiftCountry();
  const countryName = useCardCountryName();
  // With another country than the US chosen, a card says where it works.
  const works = !m && row.gift && country !== "US" ? countryName(cardCountry(row.gift, merchantProviders(row.gift)[0], country)) : null;
  const currency = row.gift && row.gift.currency !== SUPPORTED_COUNTRIES.find((c) => c.code === country)?.currency ? row.gift.currency : null;
  // Found by another store its card pays at: that store says why it is listed.
  const paysAt = row.gift ? storesSearched(row.gift, query, row.name) : [];
  const line = paysAt.length > 0 ? t("explore.merchant.cardPaysAt", { stores: new Intl.ListFormat(t.language.tag, { type: "conjunction" }).format(paysAt) }) : !m || m.kind === "online" ? [t("explore.merchant.online"), works, currency].filter(Boolean).join(" · ") : nearestLine(m);
  return (
    <li className={row.gift ? "explore-row-item has-star" : "explore-row-item"} data-favorite-key={row.gift?.key}>
      <button type="button" className="explore-row" aria-current={selected || undefined} data-testid="explore-merchant-row" data-gift-key={row.gift?.key} onClick={onOpen}>
        {m ? (
          <ExploreLogo net={net} id={m.merchantId} name={m.name} hasLogo={m.hasLogo} />
        ) : (
          <MerchantLogo walletId={wallet.walletId} networkDir={net} merchant={row.gift!} piggySignedIn={catalog.piggySignedIn} piggyCatalogReady={catalog.piggyCatalogReady} />
        )}
        <span className="explore-row-text">
          <span className="explore-row-title">
            <bdi>{row.name}</bdi>
          </span>
          <span className={`explore-row-sub${works ? " is-whole" : ""}`}>
            <bdi>{line}</bdi>
          </span>
          <MerchantBadges m={m} gift={row.gift !== null} discountBps={rowDiscount(row)} />
        </span>
        <span className="explore-row-end">
          {distance && <span className="explore-row-distance">{distance}</span>}
          {row.gift && <span className="explore-star-slot" aria-hidden="true" />}
          <Glyph20 className="explore-chevron">{EXPLORE_ICONS.chevron}</Glyph20>
        </span>
      </button>
      {row.gift && <FavoriteStar walletId={wallet.walletId} network={net} merchant={row.gift} />}
    </li>
  );
}

function FilterSheet({ net, scope, value, onApply, onClose }: {
  net: string;
  scope: MerchantScope;
  value: SpendFilters;
  onApply: (f: SpendFilters) => void;
  onClose: () => void;
}) {
  const t = useT();
  const [f, setF] = useState(value);
  const [where, setWhere] = useState(useGiftCountry());
  const countryName = useCardCountryName();
  const [unit] = useState(() => distanceUnit());
  const territories = useTerritories(net, scope !== "nearby");
  const choice = <K extends keyof SpendFilters>(key: K, options: { v: SpendFilters[K]; label: string }[], label: string, testId: string) => (
    <fieldset className="explore-filter-group">
      <legend>{label}</legend>
      <div className="segmented explore-segmented-fill" role="group" data-testid={testId}>
        {options.map((o) => (
          <button key={String(o.v)} type="button" className="segment" aria-pressed={f[key] === o.v} onClick={() => setF({ ...f, [key]: o.v })}>
            {o.label}
          </button>
        ))}
      </div>
    </fieldset>
  );
  return (
    <Sheet title={t("explore.filters.title")} onClose={onClose} width="small" testId="explore-filter-sheet">
      <div className="explore-filter-body">
        {choice(
          "payment",
          [
            { v: "any", label: t("explore.filters.paymentAny") },
            { v: "dash", label: t("explore.filters.paymentDash") },
            { v: "giftCard", label: t("explore.filters.paymentGiftCard") },
          ],
          t("explore.filters.payment"),
          "explore-filter-payment",
        )}
        {choice(
          "sort",
          [
            { v: "distance", label: t("explore.filters.sortDistance") },
            { v: "name", label: t("explore.filters.sortName") },
            { v: "discount", label: t("explore.filters.sortDiscount") },
          ],
          t("explore.filters.sort"),
          "explore-filter-sort",
        )}
        {scope === "nearby" &&
          choice(
            "radiusStep",
            radiusSteps(unit).map((r, i) => ({ v: i, label: t(unit === "mi" ? "explore.units.mi" : "explore.units.km", { n: r.shown }) })),
            t("explore.filters.radius"),
            "explore-filter-radius",
          )}
        {scope !== "nearby" && (
          <div className="explore-filter-group">
            <span className="explore-field-label">{t("explore.filters.region")}</span>
            <DropdownField
              value={f.territory ?? ""}
              options={[{ value: "", label: t("explore.filters.regionAny") }, ...(territories.data ?? []).map((r) => ({ value: r, label: r }))]}
              onPick={(v) => setF({ ...f, territory: v || null })}
              label={t("explore.filters.region")}
              testId="explore-filter-region"
            />
          </div>
        )}
        <div className="explore-filter-group">
          <span className="explore-field-label">{t("giftCards.countryLabel")}</span>
          <DropdownField value={where} options={SUPPORTED_COUNTRIES.map((c) => ({ value: c.code, label: `${countryName(c.code)} (${c.currency})` }))} onPick={setWhere} label={t("giftCards.countryLabel")} testId="gift-country-select" />
        </div>
        <div className="sheet-actions">
          <DashButton variant="tintedGray" onClick={() => setF(DEFAULT_SPEND_FILTERS)}>
            {t("explore.filters.reset")}
          </DashButton>
          <DashButton
            variant="filledBlue"
            data-testid="explore-filter-apply"
            onClick={() => {
              onApply(f);
              setGiftCountry(where);
              onClose();
            }}
          >
            {t("explore.filters.apply")}
          </DashButton>
        </div>
      </div>
    </Sheet>
  );
}
