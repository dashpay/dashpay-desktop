// The map over Stores and ATMs, in its own chunk: MapLibre GL with OpenFreeMap's keyless vector
// tiles (no account, no key; attribution through MapLibre's own control). Pins are DOM markers so
// they read like the rows they stand for; pins that would overlap become one numbered pin.

import { AttributionControl, Map as MapLibre, Marker, setWorkerUrl, type LngLatBoundsLike } from "maplibre-gl";
import workerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?url";
import "maplibre-gl/dist/maplibre-gl.css";
import { useEffect, useRef } from "react";
import type { Bounds } from "../../../api/generated/types";
import type { GeoPoint } from "../../../app/device";
import { boundsOf, groupPins, nearOf, normalizeBounds } from "./cluster";
import type { MapPoint } from "./MapBox";

setWorkerUrl(workerUrl);

export const MAP_STYLES = {
  light: "https://tiles.openfreemap.org/styles/positron",
  dark: "https://tiles.openfreemap.org/styles/dark",
} as const;

const PIN_RADIUS = 36;
const PADDING = 44;
/** On a phone the list's sheet overlaps the map's foot. */
const FIT_PADDING = { top: PADDING, right: PADDING, bottom: PADDING + 24, left: PADDING };
const MAX_FIT_ZOOM = 15;
const GROUP_MAX_ZOOM = 16;
const LOAD_TIMEOUT_MS = 20_000;
/** How far from the chosen place the first view reaches. */
const FIT_RADIUS_KM = 25;
/** The OSM credit shows in full when a map first opens in this run, then folds to its ⓘ after this
 * long or at the first touch of the map, as OSMF's attribution guidelines allow; later maps in the
 * same run start folded. */
const CREDIT_SHOWN_MS = 5_000;
const BOUNDS_DEBOUNCE_MS = 200;
const PROG = { dwProgrammatic: true } as const;
let creditShown = false;

const ATM_GLYPH =
  '<svg viewBox="0 0 20 20" aria-hidden="true"><rect x="3" y="4" width="14" height="9" rx="1.6"/><path d="M6 13v3h8v-3M7.5 8.5h5"/></svg>';

interface Props {
  points: readonly MapPoint[];
  center: GeoPoint;
  selected: string | null;
  onSelect: (id: string) => void;
  bounds?: Bounds | null;
  onBoundsChange?: (bounds: Bounds) => void;
  resetKey?: string | number;
  dark: boolean;
  label: string;
  /** "{count} places": a numbered pin's accessible name. */
  groupLabel: (count: number) => string;
  onReady: () => void;
  onFail: () => void;
}

const isProg = (e: unknown): boolean => !!(e as { dwProgrammatic?: boolean } | null)?.dwProgrammatic;

function mapBoundsLike(b: Bounds): LngLatBoundsLike {
  return [
    [b.west, b.south],
    [b.west <= b.east ? b.east : b.east + 360, b.north],
  ];
}

export default function PlaceMap({ points, center, selected, onSelect, bounds = null, onBoundsChange, resetKey, dark, label, groupLabel, onReady, onFail }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const map = useRef<MapLibre | null>(null);
  const markers = useRef<Marker[]>([]);
  const exploring = bounds !== null;
  const latest = useRef({ points, center, selected, onSelect, bounds, exploring, onBoundsChange, groupLabel });
  latest.current = { points, center, selected, onSelect, bounds, exploring, onBoundsChange, groupLabel };
  const fitted = useRef<string>("");
  const fittedNow = useRef(false);
  const ready = useRef(false);
  const userMoving = useRef(false);
  const boundsTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const cancelBounds = () => {
    clearTimeout(boundsTimer.current);
    boundsTimer.current = undefined;
  };

  const draw = () => {
    const m = map.current;
    if (!m) return;
    const { points: pts, selected: sel, onSelect: pick, groupLabel: many } = latest.current;
    const focused = (document.activeElement as HTMLElement | null)?.closest?.(".explore-pin") as HTMLElement | null;
    const refocus = focused && m.getContainer().contains(focused) ? (focused.dataset.id ?? focused.dataset.ids ?? null) : null;
    for (const old of markers.current) old.remove();
    markers.current = [];
    const byId = new Map(pts.map((p) => [p.id, p]));
    const screen = pts.map((p) => {
      const s = m.project([p.at.lon, p.at.lat]);
      return { id: p.id, x: s.x, y: s.y };
    });
    for (const g of groupPins(screen, PIN_RADIUS, sel)) {
      const el = document.createElement("button");
      el.type = "button";
      if (g.ids.length === 1) {
        const p = byId.get(g.ids[0])!;
        el.className = `explore-pin is-${p.kind}${p.tone !== null ? ` tone-${p.tone}` : ""}${p.id === sel ? " is-selected" : ""}`;
        el.dataset.testid = "explore-map-pin";
        el.dataset.id = p.id;
        el.setAttribute("aria-label", p.label);
        if (p.id === sel) el.setAttribute("aria-current", "true");
        if (p.kind === "atm") el.innerHTML = ATM_GLYPH;
        else if (p.logo) {
          const img = document.createElement("img");
          img.src = p.logo;
          img.alt = "";
          img.draggable = false;
          el.append(img);
          el.classList.add("has-image");
        } else el.textContent = p.text;
        el.addEventListener("click", (e) => {
          e.stopPropagation();
          pick(p.id);
        });
        markers.current.push(new Marker({ element: el, anchor: "center" }).setLngLat([p.at.lon, p.at.lat]).addTo(m));
      } else {
        const members = g.ids.map((id) => byId.get(id)!);
        el.className = "explore-pin is-group";
        el.dataset.testid = "explore-map-group";
        el.dataset.ids = g.ids.join(",");
        el.textContent = String(g.ids.length);
        el.setAttribute("aria-label", many(g.ids.length));
        el.addEventListener("click", (e) => {
          e.stopPropagation();
          const b = boundsOf(members.map((p) => p.at))!;
          // Places at one address never come apart: the group opens its first place instead.
          if (m.getZoom() >= GROUP_MAX_ZOOM - 0.1 || (b[0][0] === b[1][0] && b[0][1] === b[1][1])) pick(members[0].id);
          else if (latest.current.exploring) {
            userMoving.current = true;
            m.fitBounds(b as LngLatBoundsLike, { padding: FIT_PADDING, maxZoom: GROUP_MAX_ZOOM });
          } else {
            m.fitBounds(b as LngLatBoundsLike, { padding: FIT_PADDING, maxZoom: GROUP_MAX_ZOOM }, PROG);
          }
        });
        markers.current.push(new Marker({ element: el, anchor: "center" }).setLngLat(m.unproject([g.x, g.y])).addTo(m));
      }
    }
    // Redrawing replaces the buttons: keyboard focus goes back to the same place's pin.
    if (refocus) {
      const again = markers.current.map((mk) => mk.getElement()).find((e) => e.dataset.id === refocus || e.dataset.ids?.split(",").includes(refocus.split(",")[0]));
      again?.focus();
    }
  };

  /** Frames the chosen place and what is near it; a far-off place in the list does not pull the
   * view out to a continent. Never overrides the camera while the user is exploring the map. */
  const fit = (animate: boolean): boolean => {
    const m = map.current;
    if (!m) return false;
    const { points: pts, center: at, exploring: free } = latest.current;
    if (free) {
      fitted.current = "";
      return false;
    }
    const near = nearOf(pts, at, FIT_RADIUS_KM);
    // A later page ("Show more") adds farther places: the view the user moved stays.
    const key = `${at.lat},${at.lon}:${near.map((p) => p.id).join(",")}`;
    if (key === fitted.current) return false;
    fitted.current = key;
    cancelBounds();
    userMoving.current = false;
    if (near.length === 0) {
      m.jumpTo({ center: [at.lon, at.lat], zoom: 13 }, PROG);
      return true;
    }
    const b = boundsOf([at, ...near.map((p) => p.at)])!;
    m.fitBounds(b as LngLatBoundsLike, { padding: FIT_PADDING, maxZoom: MAX_FIT_ZOOM, animate }, PROG);
    return true;
  };

  useEffect(() => {
    const node = box.current;
    if (!node) return;
    let m: MapLibre;
    try {
      m = new MapLibre({
        container: node,
        style: dark ? MAP_STYLES.dark : MAP_STYLES.light,
        center: [center.lon, center.lat],
        zoom: 12,
        attributionControl: false,
        dragRotate: false,
        pitchWithRotate: false,
        touchPitch: false,
        fadeDuration: 0,
        maxZoom: 18,
        trackResize: false,
      });
    } catch {
      onFail();
      return;
    }
    // The licence's credit: MapLibre's own control at the top (the list's sheet covers the foot on
    // a phone), folded as CREDIT_SHOWN_MS says.
    m.addControl(new AttributionControl({ compact: true }), "top-right");
    let creditTimer: ReturnType<typeof setTimeout> | undefined;
    const foldCredit = () => {
      clearTimeout(creditTimer);
      creditShown = true;
      const credit = node.querySelector(".maplibregl-ctrl-attrib.maplibregl-compact-show");
      credit?.classList.remove("maplibregl-compact-show");
      credit?.setAttribute("open", "");
    };
    m.on("styledata", () => {
      if (creditShown) foldCredit();
    });
    m.on("movestart", (e) => {
      if (!ready.current || isProg(e)) return;
      cancelBounds();
      foldCredit();
      userMoving.current = true;
    });
    m.on("moveend", (e) => {
      if (!ready.current) return;
      draw();
      if (!isProg(e) && userMoving.current) {
        userMoving.current = false;
        const b = m.getBounds();
        const next = normalizeBounds(b.getSouthWest(), b.getNorthEast());
        cancelBounds();
        boundsTimer.current = setTimeout(() => {
          boundsTimer.current = undefined;
          latest.current.onBoundsChange?.(next);
        }, BOUNDS_DEBOUNCE_MS);
      }
    });
    m.on("click", foldCredit);
    m.touchZoomRotate.disableRotation();
    m.keyboard.disableRotation();
    map.current = m;
    m.getCanvas().setAttribute("aria-label", label);
    // A style, tile host or worker that never answers leaves the box quiet instead of pulsing.
    const giveUp = setTimeout(onFail, LOAD_TIMEOUT_MS);
    // The map shows, its pins on it, as soon as its style is in; the tiles fill in as they arrive
    // instead of a blank box waiting for every one of them (MapLibre's "load").
    const start = () => {
      if (ready.current) return;
      clearTimeout(giveUp);
      if (creditShown) foldCredit();
      else creditTimer = setTimeout(foldCredit, CREDIT_SHOWN_MS);
      ready.current = true;
      if (latest.current.bounds) {
        fitted.current = "";
        m.fitBounds(mapBoundsLike(latest.current.bounds), { animate: false }, PROG);
      } else {
        fit(false);
      }
      draw();
      onReady();
    };
    m.on("styledata", () => {
      if (m.isStyleLoaded()) start();
    });
    m.on("load", start);
    // The style failing is fatal; a tile that fails just leaves its square blank.
    m.on("error", (e) => {
      if (!ready.current && !("sourceId" in e) && !("tile" in e)) onFail();
    });
    const resize = new ResizeObserver(() => m.resize(PROG));
    resize.observe(node);
    return () => {
      clearTimeout(giveUp);
      clearTimeout(creditTimer);
      cancelBounds();
      resize.disconnect();
      for (const old of markers.current) old.remove();
      markers.current = [];
      map.current = null;
      ready.current = false;
      userMoving.current = false;
      fitted.current = "";
      m.remove();
    };
    // The map is made once per theme; points and selection redraw below.
  }, [dark]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!exploring) {
      cancelBounds();
      userMoving.current = false;
    }
  }, [exploring]);

  useEffect(() => {
    cancelBounds();
    userMoving.current = false;
  }, [center.lat, center.lon, resetKey]);

  const drawn = `${center.lat},${center.lon}|${points.map((p) => `${p.id}@${p.at.lat},${p.at.lon}${p.logo ? "*" : ""}`).join("|")}`;
  useEffect(() => {
    if (!ready.current) return;
    fittedNow.current = fit(true);
    draw();
  }, [drawn, selected, exploring]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (fittedNow.current) {
      fittedNow.current = false;
      return;
    }
    if (latest.current.exploring) return;
    const m = map.current;
    const p = points.find((x) => x.id === selected);
    if (!m || !ready.current || !p) return;
    const at = m.project([p.at.lon, p.at.lat]);
    const { clientWidth: w, clientHeight: h } = m.getContainer();
    if (at.x < PADDING || at.y < PADDING || at.x > w - PADDING || at.y > h - PADDING) m.easeTo({ center: [p.at.lon, p.at.lat] }, PROG);
  }, [selected]); // eslint-disable-line react-hooks/exhaustive-deps

  return <div ref={box} className={`explore-map-canvas${dark ? " is-dark" : ""}`} data-testid="explore-map-canvas" />;
}
