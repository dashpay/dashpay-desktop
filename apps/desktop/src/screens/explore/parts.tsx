// Pieces the Explore tabs share: the merchant logo tile, distance text, the "Near …" location bar
// and its place sheet, the open-in-OS actions, and the location the lists measure from.

import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import * as cmd from "../../api/generated/commands";
import type { AtmKind, ExploreAction, MerchantSummary, RowKind } from "../../api/generated/types";
import { device, type Located } from "../../app/device";
import { useCompact } from "../../app/layout";
import { DashButton } from "../../components/basics";
import { Dropdown, DropdownChevron } from "../../components/Dropdown";
import { GEAR } from "../../components/icons/vector";
import { SearchField } from "../../components/SearchField";
import { Sheet } from "../../components/sheet";
import { showToast } from "../../components/toast";
import { distanceNumber, distanceUnit, monogram, monogramTone, type DistanceUnit } from "../../explore/model";
import { useMerchantLogo, usePlaces } from "../../explore/queries";
import {
  getExploreLocateFailure,
  getExploreLocating,
  getExploreSpot,
  locateExploreSpot,
  pendingExploreLocate,
  setExploreSpot,
  subscribeExploreSpot,
  type ExploreLocateFailure,
  type ExploreSpot,
} from "../../explore/spot";
import { useT } from "../../i18n";
import { formatDiscountBps } from "../giftCards/model";

// ------------------------------------------------------------------ icons

export const EXPLORE_ICONS = {
  search: (
    <>
      <circle cx="8.8" cy="8.8" r="5.3" />
      <path d="m12.8 12.8 3.7 3.7" />
    </>
  ),
  filter: <path d="M3.5 6h13M6 10h8M8.5 14h3" />,
  pin: (
    <>
      <path d="M10 17.5s5.5-5 5.5-9.2a5.5 5.5 0 0 0-11 0c0 4.2 5.5 9.2 5.5 9.2Z" />
      <circle cx="10" cy="8.3" r="2" />
    </>
  ),
  locate: (
    <>
      <circle cx="10" cy="10" r="3" />
      <path d="M10 2.5v2.5M10 15v2.5M2.5 10H5M15 10h2.5" />
      <circle cx="10" cy="10" r="6" />
    </>
  ),
  directions: <path d="M10 2.8 17.2 10 10 17.2 2.8 10 10 2.8Zm-2.4 9.4v-2.4a1.2 1.2 0 0 1 1.2-1.2h3.6m-1.6-1.8 1.8 1.8-1.8 1.8" />,
  globe: (
    <>
      <circle cx="10" cy="10" r="7" />
      <path d="M3 10h14M10 3c2 2 2.8 4.4 2.8 7s-.8 5-2.8 7c-2-2-2.8-4.4-2.8-7S8 5 10 3Z" />
    </>
  ),
  phone: <path d="M6.2 3.5h-2a1 1 0 0 0-1 1.1c.6 6.4 5.8 11.6 12.2 12.2a1 1 0 0 0 1.1-1v-2l-3.2-1.3-1.6 1.6a10 10 0 0 1-4.9-4.9l1.6-1.6L6.2 3.5Z" />,
  atm: (
    <>
      <rect x="3" y="4" width="14" height="9" rx="1.6" />
      <path d="M6 13v3h8v-3M7.5 8.5h5" />
    </>
  ),
  close: <path d="m5 5 10 10M15 5 5 15" />,
  chevron: <path d="m7.5 4.5 5.5 5.5-5.5 5.5" />,
  swap: <path d="M4 7h12l-3-3M16 13H4l3 3" />,
  store: <path d="M3.5 8 5 4h10l1.5 4M3.5 8h13M3.5 8v8a.8.8 0 0 0 .8.8h11.4a.8.8 0 0 0 .8-.8V8M8 16.8v-4.3h4v4.3" />,
  // The phone set's gear (24 grid), drawn on this 20 grid at the same stroke.
  settings: (
    <g transform="scale(0.8333)" strokeWidth="1.92">
      <path d={GEAR} />
      <circle cx="12" cy="12" r="3" />
    </g>
  ),
};

export function Glyph20({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <svg viewBox="0 0 20 20" aria-hidden="true" className={className ? `explore-glyph ${className}` : "explore-glyph"}>
      {children}
    </svg>
  );
}

// ------------------------------------------------------------------ logo

export const PNG_DATA_URL = /^data:image\/png;base64,[A-Za-z0-9+/]+={0,2}$/;

/** A merchant's logo, fetched once it scrolls near view; its initials until (or unless) one loads. */
export function ExploreLogo({ net, id, name, hasLogo, size = "row" }: { net: string; id: string; name: string; hasLogo: boolean; size?: "row" | "large" }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [seen, setSeen] = useState(size === "large" || typeof IntersectionObserver === "undefined");
  useEffect(() => {
    const node = ref.current;
    if (seen || !node) return;
    const observer = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && setSeen(true), { rootMargin: "160px" });
    observer.observe(node);
    return () => observer.disconnect();
  }, [seen]);
  const logo = useMerchantLogo(net, id, hasLogo && seen);
  const src = logo.data && PNG_DATA_URL.test(logo.data) ? logo.data : null;
  return (
    <span ref={ref} className={`explore-logo is-${size}${src ? " has-image" : ` tone-${monogramTone(name)}`}`} aria-hidden="true">
      {src ? <img src={src} alt="" draggable={false} /> : monogram(name)}
    </span>
  );
}

// ------------------------------------------------------------------ badges

/** What applies to a merchant: "Dash accepted", "Gift card" (from the directory or a provider's
 * live offer), and the best saving. */
export function MerchantBadges({ m, gift = false, discountBps }: { m: Pick<MerchantSummary, "payment" | "discountBps"> | null; gift?: boolean; discountBps?: number }) {
  const t = useT();
  const saving = discountBps ?? m?.discountBps ?? 0;
  const giftCard = gift || m?.payment === "giftCard";
  // A phone's rows drop "Dash accepted": every row of a Dash directory would carry it; "Gift card" says the other kind.
  const dash = !useCompact() && m?.payment === "dash";
  // No badge, no line: an empty one would lift the row's text off its centre.
  if (!dash && !giftCard && saving <= 0) return null;
  return (
    <span className="explore-badges">
      {dash && <span className="explore-badge is-dash">{t("explore.merchant.dash")}</span>}
      {giftCard && <span className="explore-badge is-gift">{t("explore.merchant.giftCard")}</span>}
      {saving > 0 && <span className="explore-badge is-discount">{t("explore.merchant.discount", { percent: formatDiscountBps(saving) })}</span>}
    </span>
  );
}

export function AtmBadge({ kind }: { kind: AtmKind }) {
  const t = useT();
  return <span className={`explore-badge ${kind === "sell" ? "is-sell" : "is-dash"}`}>{t(`explore.atm.${kind}`)}</span>;
}

// ------------------------------------------------------------------ distance

export function useDistance(): (km: number | null | undefined) => string | null {
  const t = useT();
  const [unit] = useState<DistanceUnit>(() => distanceUnit());
  return (km) => (km == null ? null : t(unit === "mi" ? "explore.units.mi" : "explore.units.km", { n: distanceNumber(km, unit) }));
}

// ------------------------------------------------------------------ location

export function useExploreSpot(): ExploreSpot | null {
  return useSyncExternalStore(subscribeExploreSpot, getExploreSpot, getExploreSpot);
}

export function useExploreLocating(): boolean {
  return useSyncExternalStore(subscribeExploreSpot, getExploreLocating, getExploreLocating);
}

export function useExploreLocateFailure(): ExploreLocateFailure | null {
  return useSyncExternalStore(subscribeExploreSpot, getExploreLocateFailure, getExploreLocateFailure);
}

/** One line over the list: the place it is near ("Chicago, Illinois"), which opens the place
 * sheet, and how many it lists. Online, the count alone. Always one line tall, counted or not, so
 * nothing moves when the count arrives. */
export function LocationBar({ current, place = true, area = false, locating: finding = false, count, onChange, testId }: { current: ExploreSpot | null; place?: boolean; area?: boolean; locating?: boolean; count: string | null; onChange: () => void; testId: string }) {
  const t = useT();
  if (!place)
    return (
      <p className="explore-location is-count" aria-live="polite" data-testid={`${testId}-count`}>
        {count}
      </p>
    );
  return (
    <button type="button" className="explore-location" data-testid={testId} onClick={onChange}>
      <Glyph20>{EXPLORE_ICONS.pin}</Glyph20>
      <span className="explore-location-text">{area ? t("explore.location.mapArea") : current ? (current.label ?? t("explore.location.yourLocation")) : finding ? t("explore.location.locating") : t("explore.location.title")}</span>
      {count && (
        <span className="explore-location-count" aria-live="polite" data-testid={`${testId}-count`}>
          {count}
        </span>
      )}
      <Glyph20 className="explore-chevron">{EXPLORE_ICONS.chevron}</Glyph20>
    </button>
  );
}

/** Where to measure from: the device's location (asked on each tap, and automatically once when
 * Nearby opens on iOS or Android without a place), or a city or ZIP code found in the directory's
 * own addresses. Refused where the OS no longer asks, the same button opens the app's settings
 * instead (where the shell can), then asks again; with location off for the whole phone, it opens
 * the system's location switch (where the shell can). */
export function PlaceSheet({ net, onPick, onClose }: { net: string; onPick?: () => void; onClose: () => void }) {
  const t = useT();
  const [text, setText] = useState("");
  const [initialPending] = useState(() => pendingExploreLocate());
  const [mode, setMode] = useState<"locate" | "locating" | "settings" | "turnOn">(() => (initialPending ? "locating" : "locate"));
  const [problem, setProblem] = useState<string | null>(null);
  const alive = useRef(true);
  const textRef = useRef(text);
  textRef.current = text;
  const onPickRef = useRef(onPick);
  onPickRef.current = onPick;
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const places = usePlaces(net, text, true);
  const list = text.trim().length >= 2 ? (places.data ?? []) : [];

  const applyResult = (found: Located, closeIfFound: boolean) => {
    if (!alive.current) return;
    if (found.kind === "found") {
      onPickRef.current?.();
      if (closeIfFound) onCloseRef.current();
      else setMode("locate");
      return;
    }
    if (found.kind === "denied" && device.info.capabilities.appSettings) return setMode("settings");
    setMode(found.kind === "off" && device.info.capabilities.locationSettings ? "turnOn" : "locate");
    // No this time: the next press asks again, nothing to say.
    if (found.kind === "dismissed") return;
    setProblem(t(found.kind === "denied" ? "explore.location.denied" : found.kind === "off" ? "explore.location.off" : "explore.location.unavailable"));
  };

  useEffect(() => {
    alive.current = true;
    let cancelled = false;
    if (initialPending) {
      void initialPending.then((found) => {
        if (!cancelled) applyResult(found, textRef.current.trim().length === 0);
      });
    }
    return () => {
      cancelled = true;
      alive.current = false;
    };
  }, [initialPending]); // eslint-disable-line react-hooks/exhaustive-deps

  const press = async () => {
    if (mode === "settings") {
      setMode("locate");
      await device.openAppSettings();
      return;
    }
    if (mode === "turnOn") {
      setMode("locate");
      setProblem(null);
      await device.openLocationSettings();
      return;
    }
    setMode("locating");
    setProblem(null);
    const found = await locateExploreSpot();
    applyResult(found, true);
  };
  return (
    <Sheet title={t("explore.location.title")} onClose={onClose} width="small" testId="explore-place-sheet">
      <div className="explore-place">
        <DashButton variant="tintedBlue" fill onClick={() => void press()} disabled={mode === "locating"} data-testid="explore-locate" data-mode={mode}>
          <Glyph20>{mode === "settings" || mode === "turnOn" ? EXPLORE_ICONS.settings : EXPLORE_ICONS.locate}</Glyph20>
          {t(
            mode === "locating"
              ? "explore.location.locating"
              : mode === "settings"
                ? "explore.location.settings"
                : mode === "turnOn"
                  ? "explore.location.turnOn"
                  : "explore.location.useMine",
          )}
        </DashButton>
        <p className="explore-place-problem" role="status" data-testid="explore-locate-problem">
          {problem}
        </p>
        <label className="explore-field-label" htmlFor="explore-place-input">
          {t("explore.location.manual")}
        </label>
        <div className="search-field explore-search">
          <Glyph20>{EXPLORE_ICONS.search}</Glyph20>
          <input
            id="explore-place-input"
            type="search"
            data-testid="explore-place-input"
            placeholder={t("explore.location.manualPlaceholder")}
            autoComplete="off"
            autoCorrect="off"
            spellCheck={false}
            enterKeyHint="search"
            value={text}
            onChange={(e) => setText(e.target.value)}
          />
        </div>
        <ul className="explore-place-list" role="list" aria-label={t("explore.location.choose")} data-testid="explore-place-results">
          {list.map((p) => (
            <li key={`${p.label}:${p.coord.lat}`}>
              <button
                type="button"
                className="explore-place-row"
                onClick={() => {
                  setExploreSpot({ at: p.coord, label: p.label });
                  onPick?.();
                  onClose();
                }}
              >
                <Glyph20>{EXPLORE_ICONS.pin}</Glyph20>
                <span>{p.label}</span>
              </button>
            </li>
          ))}
          {text.trim().length >= 2 && places.isFetched && list.length === 0 && (
            <li className="explore-muted explore-place-none">{t("explore.location.noPlaces", { text: text.trim() })}</li>
          )}
        </ul>
      </div>
    </Sheet>
  );
}

// ------------------------------------------------------------------ open in the OS

/** Website, call and directions for a directory row, through `explore_open` (the URL is built in
 * Rust from the row). Directions go to the OS's maps app first where the shell offers one. */
function useOpenRow() {
  const t = useT();
  return async (kind: RowKind, id: number, action: ExploreAction, target?: { lat: number; lon: number; label: string }) => {
    const run = () => cmd.exploreOpen(kind, id, action);
    try {
      if (action === "directions" && target) await device.openMaps(target, run);
      else await run();
    } catch {
      showToast(t("explore.merchant.openFailed"));
    }
  };
}

/** The round icon buttons under a place: Directions, Website, Call. */
/** `describedBy`: the place the actions act on, when several places each have their own. */
export function RowActions({ kind, id, coord, label, website, phone, testId, describedBy }: { kind: RowKind; id: number; coord: { lat: number; lon: number } | null; label: string; website: boolean; phone: boolean; testId: string; describedBy?: string }) {
  const t = useT();
  const open = useOpenRow();
  const all: { key: ExploreAction; icon: ReactNode; text: string; shown: boolean }[] = [
    { key: "directions", icon: EXPLORE_ICONS.directions, text: t("explore.merchant.directions"), shown: coord !== null },
    { key: "website", icon: EXPLORE_ICONS.globe, text: t("explore.merchant.website"), shown: website },
    { key: "call", icon: EXPLORE_ICONS.phone, text: t("explore.merchant.call"), shown: phone },
  ];
  const actions = all.filter((a) => a.shown);
  if (actions.length === 0) return null;
  return (
    <div className="explore-row-actions" data-testid={testId}>
      {actions.map((a) => (
        <button
          key={a.key}
          type="button"
          className="explore-round-action"
          data-testid={`${testId}-${a.key}`}
          aria-describedby={describedBy}
          onClick={() => void open(kind, id, a.key, coord ? { ...coord, label } : undefined)}
        >
          <span className="explore-round-icon">
            <Glyph20>{a.icon}</Glyph20>
          </span>
          <span>{a.text}</span>
        </button>
      ))}
    </div>
  );
}

/** A search field with a clear button that keeps the field's width (no layout shift); on a phone the
 * app's one search field. */
export function SearchBox({ value, onChange, onTyping, label, testId }: {
  value: string;
  onChange: (v: string) => void;
  /** The phone's field took or lost the focus. */
  onTyping?: (on: boolean) => void;
  label: string;
  testId: string;
}) {
  const t = useT();
  const compact = useCompact();
  if (compact)
    return (
      <SearchField
        className="explore-search-input"
        label={label}
        placeholder={t("explore.search.short")}
        testId={testId}
        value={value}
        onChange={onChange}
        onFocus={() => onTyping?.(true)}
        onBlur={() => onTyping?.(false)}
        // The keyboard's search key has nothing left to do but leave the matches the screen.
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.nativeEvent.isComposing) e.currentTarget.blur();
        }}
      />
    );
  return (
    <div className="search-field explore-search">
      <Glyph20>{EXPLORE_ICONS.search}</Glyph20>
      <input
        type="search"
        data-testid={testId}
        placeholder={label}
        aria-label={label}
        autoComplete="off"
        autoCorrect="off"
        spellCheck={false}
        enterKeyHint="search"
        value={value}
        onChange={(e) => onChange(e.target.value)}
      />
      <button type="button" className="explore-search-clear" aria-label={t("explore.search.clear")} hidden={!value} onClick={() => onChange("")}>
        <Glyph20>{EXPLORE_ICONS.close}</Glyph20>
      </button>
    </div>
  );
}

/** Skeleton rows the height of real ones, while a page loads. */
export function SkeletonRows({ count = 6 }: { count?: number }) {
  return (
    <ul className="explore-list" role="list" aria-hidden="true" data-testid="explore-skeleton">
      {Array.from({ length: count }, (_, i) => (
        <li key={i} className="explore-row is-skeleton">
          <span className="explore-logo is-row skeleton-block" />
          <span className="explore-row-text">
            <span className="skeleton-line" style={{ width: `${55 + ((i * 17) % 30)}%` }} />
            <span className="skeleton-line is-short" />
          </span>
        </li>
      ))}
    </ul>
  );
}

/** A value picked from a list: the list opens over the content under the trigger, never pushing
 * it (components/Dropdown.tsx). */
export function DropdownField<T extends string>({ value, options, onPick, label, testId, className }: { value: T; options: readonly { value: T; label: string }[]; onPick: (v: T) => void; label: string; testId: string; className?: string }) {
  const [open, setOpen] = useState(false);
  const current = options.find((o) => o.value === value);
  return (
    <Dropdown
      className={className}
      open={open}
      onOpenChange={setOpen}
      value={value}
      options={options.map((o) => ({ value: o.value, text: o.label, content: o.label, testId: `${testId}-${o.value || "any"}` }))}
      onPick={onPick}
      label={label}
      testId={`${testId}-menu`}
      triggerProps={{ className: "dropdown-field", "aria-label": `${label}: ${current?.label ?? ""}`, "data-testid": testId }}
      trigger={
        <>
          <span className="dropdown-field-value">{current?.label}</span>
          <DropdownChevron />
        </>
      }
    />
  );
}
