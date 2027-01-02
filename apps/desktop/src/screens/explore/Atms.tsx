// ATMs: machines that sell Dash for cash, buy it for cash, or both, nearest first.

import { addressLines } from "../../format/addressLines";
import { useDeferredValue, useEffect, useMemo, useState } from "react";
import type { AtmFilter, AtmSummary, Bounds } from "../../api/generated/types";
import { useCompact } from "../../app/layout";
import { DashButton } from "../../components/basics";
import { Sheet } from "../../components/sheet";
import { atmQuery, distanceUnit, nearRadiusKm } from "../../explore/model";
import { useAtms } from "../../explore/queries";
import { useT } from "../../i18n";
import { MapBox, mapSupported, type MapPoint } from "./map/MapBox";
import { placeLines, PlaceRow } from "./MerchantDetail";
import { useSearchOverMap } from "./searchOverMap";
import { AtmBadge, EXPLORE_ICONS, Glyph20, LocationBar, PlaceSheet, RowActions, SearchBox, SkeletonRows, useDistance, useExploreLocating, useExploreSpot } from "./parts";

let lastFilter: AtmFilter = "any";

export function AtmsTab({ net }: { net: string }) {
  const t = useT();
  const compact = useCompact();
  const spot = useExploreSpot();
  const locating = useExploreLocating();
  const [filter, setFilterState] = useState<AtmFilter>(lastFilter);
  const [text, setText] = useState("");
  const query = useDeferredValue(text);
  const [placeOpen, setPlaceOpen] = useState(false);
  const [chosen, setChosen] = useState<number | null>(null);
  const [mapBounds, setMapBounds] = useState<Bounds | null>(null);
  const distance = useDistance();
  const search = useSearchOverMap(text);
  const [radiusKm] = useState(() => nearRadiusKm(distanceUnit()));
  const spotKey = spot ? `${spot.at.lat},${spot.at.lon}` : "";
  useEffect(() => {
    setMapBounds(null);
  }, [spotKey]);
  // Near the chosen place: the list, the count and the map all within the same reach of it; with
  // none there, the nearest few beyond, said as such. Panning/zooming the map explores that region.
  const list = useAtms(net, atmQuery(query, filter, spot?.at ?? null, 0, radiusKm, mapBounds), true);
  const near = useMemo(() => list.data?.pages.flatMap((p) => p.items) ?? [], [list.data]);
  const total = list.data?.pages[0]?.total ?? 0;
  const noneNear = !!spot && !mapBounds && !list.isPending && !list.isPlaceholderData && total === 0 && !query.trim();
  const beyond = useAtms(net, atmQuery("", filter, spot?.at ?? null, 0), noneNear);
  const nearest = useMemo(() => (noneNear ? (beyond.data?.pages[0]?.items ?? []).slice(0, 3) : []), [noneNear, beyond.data]);
  const items = near.length > 0 ? near : nearest;
  const split = !compact;
  const selectedId = (chosen !== null && items.some((a) => a.id === chosen) ? chosen : null) ?? (split ? (near[0]?.id ?? null) : null);
  const selected = items.find((a) => a.id === selectedId) ?? null;
  const points = useMemo(
    (): MapPoint[] => items.map((a) => ({ id: String(a.id), at: a.coord, kind: "atm", label: a.name, text: "", tone: null, logo: null })),
    [items],
  );
  const pick = (id: string) => setChosen(Number(id));
  const at = spot?.at ?? null;
  const map = at && mapSupported() && (
    <MapBox points={points} center={at} selected={selectedId === null ? null : String(selectedId)} onSelect={pick} bounds={mapBounds} onBoundsChange={setMapBounds} testId="explore-atm-map" />
  );
  const setFilter = (f: AtmFilter) => {
    lastFilter = f;
    setFilterState(f);
  };

  const row = (a: AtmSummary) => (
    <button type="button" className="explore-row" aria-current={(split && a.id === selectedId) || undefined} data-testid="explore-atm-row" onClick={() => setChosen(a.id)}>
      <span className="explore-logo is-row is-atm" aria-hidden="true">
        <Glyph20>{EXPLORE_ICONS.atm}</Glyph20>
      </span>
      <span className="explore-row-text">
        <span className="explore-row-title">
          <bdi>{a.name}</bdi>
        </span>
        <span className="explore-row-sub">
          <bdi>{[addressLines(a.address)[0], a.city].filter(Boolean).join(", ")}</bdi>
        </span>
        <span className="explore-badges">
          <AtmBadge kind={a.kind} />
          {a.manufacturer && <span className="explore-row-maker">{a.manufacturer}</span>}
        </span>
      </span>
      <span className="explore-row-end">
        {a.distanceKm != null && <span className="explore-row-distance">{distance(a.distanceKm)}</span>}
        <Glyph20 className="explore-chevron">{EXPLORE_ICONS.chevron}</Glyph20>
      </span>
    </button>
  );

  let body;
  if (list.isError)
    body = (
      <div className="explore-empty card-l1" role="alert">
        <h3>{t("explore.list.failed")}</h3>
        <DashButton variant="tintedBlue" onClick={() => void list.refetch()}>
          {t("explore.setup.retry")}
        </DashButton>
      </div>
    );
  else if (list.isPending) body = <SkeletonRows />;
  else if (near.length === 0)
    body = (
      <>
        <div className="explore-empty card-l1" data-testid="explore-atms-empty">
          <p className="explore-muted">{mapBounds && !query.trim() ? t("explore.list.emptyAtmsArea") : noneNear ? t("explore.list.emptyAtmsNear", { distance: distance(radiusKm) ?? "" }) : t("explore.list.emptyAtms")}</p>
        </div>
        {nearest.length > 0 && (
          <section aria-labelledby="explore-atms-nearest">
            <h3 id="explore-atms-nearest" className="explore-section-title">
              {t("explore.list.nearest")}
            </h3>
            <ul className="explore-list card-l1" role="list" data-testid="explore-atms-nearest">
              {nearest.map((a) => (
                <li key={a.id}>{row(a)}</li>
              ))}
            </ul>
          </section>
        )}
      </>
    );
  else
    body = (
      <>
        <ul className="explore-list card-l1" role="list" data-testid="explore-atms" aria-busy={list.isFetching}>
          {items.map((a) => (
            <li key={a.id}>
              {row(a)}
            </li>
          ))}
        </ul>
        {list.hasNextPage && (
          <DashButton variant="tintedGray" fill className="explore-more" data-testid="explore-atms-more" disabled={list.isFetchingNextPage} onClick={() => void list.fetchNextPage()}>
            {list.isFetchingNextPage ? t("explore.list.loading") : t("explore.list.more")}
          </DashButton>
        )}
      </>
    );

  return (
    <div className={split ? "explore-split" : "explore-stack"}>
      <div className="explore-list-pane">
        {!split && map}
        <div ref={search.sheet} className={map && !split ? "explore-sheet" : "explore-sheet-off"} data-searching={search.searching || undefined}>
        <div className="explore-controls">
          <div className="explore-search-row">
            <SearchBox value={text} onChange={setText} onTyping={search.onTyping} label={t("explore.search.atms")} testId="explore-atm-search" />
          </div>
          <div className="segmented explore-scope" role="group" aria-label={t("explore.filters.atmKind")} data-testid="explore-atm-filter">
            {(
              [
                ["any", "explore.filters.atmAny"],
                ["buy", "explore.filters.atmBuy"],
                ["sell", "explore.filters.atmSell"],
              ] as const
            ).map(([f, key]) => (
              <button key={f} type="button" className="segment" aria-pressed={filter === f} data-testid={`explore-atm-filter-${f}`} onClick={() => setFilter(f)}>
                {t(key)}
              </button>
            ))}
          </div>
          <LocationBar current={spot} area={mapBounds !== null} locating={locating} count={list.isPending ? null : t("explore.list.atmResults", { count: total })} onChange={() => setPlaceOpen(true)} testId="explore-atm-location" />
        </div>
        {split && map}
        {body}
        </div>
      </div>
      {split && (
        <aside className="explore-detail-pane card-l1" aria-label={t("explore.tabs.atms")} data-testid="explore-atm-pane">
          {selected ? (
            <AtmDetail atm={selected} distance={distance(selected.distanceKm)} />
          ) : (
            <div className="explore-detail-empty">
              <Glyph20 className="explore-detail-empty-glyph">{EXPLORE_ICONS.atm}</Glyph20>
            </div>
          )}
        </aside>
      )}
      {!split && selected && (
        <Sheet title={selected.name} onClose={() => setChosen(null)} width="large" testId="explore-atm-sheet">
          <AtmDetail atm={selected} distance={distance(selected.distanceKm)} inSheet />
        </Sheet>
      )}
      {placeOpen && <PlaceSheet net={net} onPick={() => setMapBounds(null)} onClose={() => setPlaceOpen(false)} />}
    </div>
  );
}

function AtmDetail({ atm, distance, inSheet = false }: { atm: AtmSummary; distance: string | null; inSheet?: boolean }) {
  const t = useT();
  const [street, place] = placeLines(atm, atm.name, true);
  return (
    <div className="explore-detail" data-testid="explore-atm-detail">
      <header className="explore-detail-head">
        <span className="explore-logo is-large is-atm" aria-hidden="true">
          <Glyph20>{EXPLORE_ICONS.atm}</Glyph20>
        </span>
        <div className="explore-detail-title">
          {!inSheet && <h2>{atm.name}</h2>}
          <p className="explore-muted">{[atm.manufacturer, distance && t("explore.merchant.away", { distance })].filter(Boolean).join(" · ")}</p>
          <span className="explore-badges">
            <AtmBadge kind={atm.kind} />
          </span>
        </div>
      </header>
      <RowActions kind="atm" id={atm.id} coord={atm.coord} label={atm.name} website={atm.hasWebsite} phone={atm.phone !== null} testId="explore-atm-actions" />
      <section className="explore-detail-section">
        <ul className="explore-locations" role="list" data-testid="explore-atm-place">
          <PlaceRow street={street} place={place} />
        </ul>
      </section>
    </div>
  );
}
