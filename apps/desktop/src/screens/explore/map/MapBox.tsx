// The map's place on the page: its box is drawn at its final size before the map's chunk or its
// tiles arrive (a pulse until the first frame), so nothing moves when it loads. A web view without
// WebGL shows no box at all (`mapSupported`, asked before the first paint).

import { lazy, Suspense, useEffect, useState } from "react";
import type { Bounds } from "../../../api/generated/types";
import type { GeoPoint } from "../../../app/device";
import { useAppearance } from "../../../app/theme";
import { useT } from "../../../i18n";
import { EXPLORE_ICONS, Glyph20 } from "../parts";

export interface MapPoint {
  id: string;
  at: GeoPoint;
  kind: "merchant" | "atm";
  /** The pin's accessible name. */
  label: string;
  /** A merchant's initials and tile colour, or its logo (a PNG data URL) once its row fetched it;
   * ATMs draw their glyph. */
  text: string;
  tone: number | null;
  logo: string | null;
}

const loadPlaceMap = () => import("./PlaceMap");
const PlaceMap = lazy(loadPlaceMap);

const TILE_HOST = "https://tiles.openfreemap.org";
let warmed = false;
/** Once Spend & buy opens (never at launch): the map's code starts loading and the tile host's
 * connection opens, so a map shown next draws without waiting for either. */
export function warmMap() {
  if (warmed || !mapSupported()) return;
  warmed = true;
  void loadPlaceMap().catch(() => undefined);
  const link = document.createElement("link");
  link.rel = "preconnect";
  link.href = TILE_HOST;
  link.crossOrigin = "anonymous";
  document.head.append(link);
}

let webgl: boolean | null = null;
/** Whether this web view can draw the map: callers show no box (and no sheet over it) otherwise. */
export function mapSupported(): boolean {
  if (webgl !== null) return webgl;
  try {
    const c = document.createElement("canvas");
    webgl = !!(c.getContext("webgl2") ?? c.getContext("webgl"));
  } catch {
    webgl = false;
  }
  return webgl;
}

export function MapBox({
  points,
  center,
  selected,
  onSelect,
  bounds = null,
  onBoundsChange,
  resetKey,
  testId,
}: {
  points: readonly MapPoint[];
  center: GeoPoint;
  selected: string | null;
  onSelect: (id: string) => void;
  bounds?: Bounds | null;
  onBoundsChange?: (bounds: Bounds) => void;
  resetKey?: string | number;
  testId: string;
}) {
  const t = useT();
  const dark = useAppearance() === "dark";
  const [state, setState] = useState<"loading" | "ready" | "failed">("loading");
  // A theme switch makes a new map: its box pulses again until the new style draws.
  useEffect(() => setState("loading"), [dark]);
  return (
    <div className="explore-map" data-testid={testId} data-state={state} aria-busy={state === "loading"}>
      {state !== "ready" && (
        <span className="explore-map-placeholder" aria-hidden="true">
          <Glyph20>{EXPLORE_ICONS.pin}</Glyph20>
        </span>
      )}
      {state !== "failed" && (
        <Suspense fallback={null}>
          <PlaceMap
            key={dark ? "dark" : "light"}
            points={points}
            center={center}
            selected={selected}
            onSelect={onSelect}
            bounds={bounds}
            onBoundsChange={onBoundsChange}
            resetKey={resetKey}
            dark={dark}
            label={t("explore.map.label")}
            groupLabel={(count) => t("explore.map.group", { count })}
            onReady={() => setState("ready")}
            onFail={() => setState("failed")}
          />
        </Suspense>
      )}
    </div>
  );
}
