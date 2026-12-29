// The place Spend & buy measures from: a city or ZIP code the user typed (persisted on this
// device) or the device's own fix (kept for this app run). On iOS and Android, Nearby asks the OS
// for a fix automatically once when no place is set; explicit presses in "Where are you?" always
// ask the OS again.

import { device, type GeoPoint, type Located } from "../app/device";

export interface ExploreSpot {
  at: GeoPoint;
  /** A place's name; `null` for the device's own fix. */
  label: string | null;
}

export type ExploreLocateFailure = Exclude<Located["kind"], "found">;

const SPOT_KEY = "dw-explore-place";
let spot: ExploreSpot | null = readSavedSpot();
let spotVersion = 0;
let locating = false;
let locateFailure: ExploreLocateFailure | null = null;
let locateTask: Promise<Located> | null = null;
let autoLocated = false;
let retryAfterSettings = false;
const watchers = new Set<() => void>();

function notify() {
  for (const w of watchers) w();
}

export function subscribeExploreSpot(w: () => void) {
  watchers.add(w);
  return () => void watchers.delete(w);
}

/** A place the user typed is kept on this device for the next visit; the device's own fix is not. */
function readSavedSpot(): ExploreSpot | null {
  try {
    const raw = typeof localStorage === "undefined" ? null : localStorage.getItem(SPOT_KEY);
    if (!raw) return null;
    const v = JSON.parse(raw) as ExploreSpot;
    return typeof v?.at?.lat === "number" && typeof v.at.lon === "number" && typeof v.label === "string" ? v : null;
  } catch {
    return null;
  }
}

export function getExploreSpot(): ExploreSpot | null {
  return spot;
}

export function getExploreLocating(): boolean {
  return locating;
}

export function getExploreLocateFailure(): ExploreLocateFailure | null {
  return locateFailure;
}

export function pendingExploreLocate(): Promise<Located> | null {
  return locateTask;
}

export function setExploreSpot(next: ExploreSpot | null) {
  spotVersion += 1;
  spot = next;
  if (next) {
    locateFailure = null;
    retryAfterSettings = false;
  }
  try {
    if (next?.label) localStorage.setItem(SPOT_KEY, JSON.stringify(next));
    else localStorage.removeItem(SPOT_KEY);
  } catch {
    // No storage: the place lasts for this window.
  }
  notify();
}

export function canAutoLocateExplore(): boolean {
  return device.info.mobile && Boolean(device.info.capabilities.locate);
}

export function shouldAutoLocateExplore(): boolean {
  return !autoLocated && spot === null && canAutoLocateExplore();
}

export function locateExploreSpot(): Promise<Located> {
  if (locateTask) return locateTask;
  autoLocated = true;
  const version = spotVersion;
  locating = true;
  notify();
  const task = device
    .locate()
    .catch((): Located => ({ kind: "unavailable" }))
    .then((found) => {
      locateTask = null;
      locating = false;
      if (found.kind === "found") {
        if (spotVersion === version) {
          const here: ExploreSpot = { at: found.at, label: null };
          setExploreSpot(here);
          // The OS's recent fix shows at once; a newer one replaces it unless another place was
          // chosen or a newer locate request is under way.
          if (found.recent)
            void device.locate(true).then((newer) => {
              if (newer.kind === "found" && spot === here && !locateTask) setExploreSpot({ at: newer.at, label: null });
            });
          return found;
        }
      } else if (spotVersion === version) {
        locateFailure = found.kind;
      }
      notify();
      return found;
    });
  locateTask = task;
  return task;
}

export function autoLocateExploreSpot(): void {
  if (!shouldAutoLocateExplore()) return;
  void locateExploreSpot();
}

export function armLocateOnReturn(): void {
  retryAfterSettings = true;
}

export function consumeLocateOnReturn(): boolean {
  if (!retryAfterSettings) return false;
  retryAfterSettings = false;
  return true;
}
