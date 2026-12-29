// Activity's filters on a phone: the search keeps its line, one Filters button beside it opens a
// sheet with the type and date, and the tax category and minimum amount behind "More filters"; each
// filter that is on shows under the search as a chip that removes it. A window keeps its inline bar
// (Transactions.tsx) and never shows these: each piece carries `compact-only`.

import { useLayoutEffect, useReducer, useRef, type ReactNode } from "react";
import { device } from "../app/device";
import { useT } from "../i18n";
import { DashButton } from "../components/basics";
import { VectorIcon } from "../components/icons/vector";
import { Sheet } from "../components/sheet";

export interface Choice {
  id: string;
  title: string;
}

export interface ActiveFilter {
  label: string;
  onRemove: () => void;
  testId: string;
  /** Extra attributes a test reads (the masternode filter's transaction ids). */
  data?: Record<`data-${string}`, string | undefined>;
}

function SlidersIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" className="filter-button-icon">
      <path d="M4 7h9m4 0h3M4 17h3m4 0h9" />
      <circle cx="15" cy="7" r="2.2" />
      <circle cx="9" cy="17" r="2.2" />
    </svg>
  );
}

export function FilterButton({ count, onOpen }: { count: number; onOpen: () => void }) {
  const t = useT();
  return (
    <button
      type="button"
      className="compact-only filter-button"
      aria-haspopup="dialog"
      aria-label={count ? t("activity.list.filterOn", { count }) : t("activity.list.filter")}
      data-active={count > 0 || undefined}
      data-testid="tx-filter-open"
      onClick={onOpen}
    >
      <SlidersIcon />
      {count > 0 && (
        <span className="filter-button-count" aria-hidden="true">
          {count}
        </span>
      )}
    </button>
  );
}

export function ActiveFilters({ filters, onClearAll }: { filters: ActiveFilter[]; onClearAll: () => void }) {
  const t = useT();
  if (filters.length === 0) return null;
  return (
    <div className="compact-only active-filters" role="group" aria-label={t("activity.list.filter")} data-testid="tx-active-filters">
      {filters.map((f) => (
        <button
          key={f.testId}
          type="button"
          className="active-filter"
          aria-label={t("activity.list.removeFilter", { name: f.label })}
          data-testid={f.testId}
          {...f.data}
          onClick={() => {
            device.haptic("selection");
            f.onRemove();
          }}
        >
          <span className="active-filter-label">{f.label}</span>
          <svg viewBox="0 0 16 16" aria-hidden="true" className="active-filter-x">
            <path d="M4.5 4.5l7 7M11.5 4.5l-7 7" />
          </svg>
        </button>
      ))}
      {filters.length > 1 && (
        <button type="button" className="active-filter-clear" data-testid="tx-filters-clear" onClick={onClearAll}>
          {t("activity.list.clearAll")}
        </button>
      )}
    </div>
  );
}

function ChoiceList({ label, choices, current, onPick, testId }: { label: string; choices: Choice[]; current: string; onPick: (id: string) => void; testId: string }) {
  return (
    <fieldset className="filter-sheet-group" data-testid={testId}>
      <legend className="filter-sheet-legend">{label}</legend>
      <div className="filter-sheet-options">
        {choices.map((c) => (
          <label key={c.id} className="filter-sheet-option">
            <input
              type="radio"
              name={testId}
              checked={current === c.id}
              data-testid={`${testId}-${c.id}`}
              onChange={() => {
                device.haptic("selection");
                onPick(c.id);
              }}
            />
            <span>{c.title}</span>
          </label>
        ))}
      </div>
    </fieldset>
  );
}

export function FilterSheet({
  types,
  type,
  onType,
  dates,
  date,
  onDate,
  taxes,
  tax,
  onTax,
  minAmount,
  moreOn,
  moreOpen,
  count,
  canClear,
  onClear,
  onClose,
}: {
  types: Choice[];
  type: string;
  onType: (id: string) => void;
  dates: Choice[];
  date: string;
  onDate: (id: string) => void;
  /** Tax categories (history/taxCategory.ts), after the date. */
  taxes: Choice[];
  tax: string;
  onTax: (id: string) => void;
  /** The minimum-amount field with its error line, as the page builds it. */
  minAmount: ReactNode;
  /** How many of the tax category and the minimum filter the list, as their chips count them: the
   * row counts them while it is closed. */
  moreOn: number;
  /** Whether the sheet opens with them shown under "More filters": a tax category, or any text in
   * the minimum (one that filters nothing shows its error there). */
  moreOpen: boolean;
  /** The matches so far, `null` while they are counted. */
  count: number | null;
  canClear: boolean;
  onClear: () => void;
  onClose: () => void;
}) {
  const t = useT();
  // Nothing to show is not a recommendation: the sheet closes on Done, and the list says it (D-16).
  const done = count === null || count === 0 ? t("activity.list.done") : t("activity.list.show", { count });
  return (
    <Sheet title={t("activity.list.filterTitle")} width="small" testId="tx-filter-sheet" onClose={onClose}>
      <div className="filter-sheet">
        <ChoiceList label={t("activity.list.type")} choices={types} current={type} onPick={onType} testId="tx-filter-type" />
        <ChoiceList label={t("activity.list.date")} choices={dates} current={date} onPick={onDate} testId="tx-filter-date" />
        <MoreFilters on={moreOn} startOpen={moreOpen}>
          <ChoiceList label={t("activity.list.taxCategory")} choices={taxes} current={tax} onPick={onTax} testId="tx-filter-tax" />
          <div className="filter-sheet-group">
            <span className="filter-sheet-legend">{t("activity.list.minAmount")}</span>
            {minAmount}
          </div>
        </MoreFilters>
      </div>
      <div className="sheet-actions filter-sheet-actions">
        <DashButton variant="filledBlue" data-testid="tx-filter-done" onClick={onClose}>
          {done}
        </DashButton>
        <DashButton variant="tintedGray" disabled={!canClear} data-testid="tx-filter-reset" onClick={onClear}>
          {t("activity.list.clearAll")}
        </DashButton>
      </div>
    </Sheet>
  );
}

const ease = (x: number) => 1 - (1 - x) ** 3;

type MoreState = { open: boolean; closing: boolean };
const moreStep = (s: MoreState, step: "toggle" | "closed"): MoreState => (step === "toggle" ? { open: !s.open, closing: s.open } : { ...s, closing: false });

/** The groups behind "More filters", drawn above the row so the row and the buttons stay under the
 * thumb: they open and close in 200 ms, the sheet growing or shrinking from its top edge, and where
 * the sheet is already at its tallest its body scrolls in the same frame so the row does not move.
 * Closed, the groups are `hidden`: out of the tab order and the accessibility tree, and the row
 * counts what is set behind it. Opened, focus moves to the tax category's choice. */
function MoreFilters({ on, startOpen, children }: { on: number; startOpen: boolean; children: ReactNode }) {
  const t = useT();
  const [{ open, closing }, step] = useReducer(moreStep, { open: startOpen, closing: false });
  const groups = useRef<HTMLDivElement>(null);
  const row = useRef<HTMLButtonElement>(null);
  const shownBefore = useRef(open);
  const height = useRef<number | null>(null);
  useLayoutEffect(() => {
    const el = groups.current;
    const button = row.current;
    if (!el || !button) return;
    if (shownBefore.current === open) {
      // Opened and closed again before a frame was drawn: nothing to close.
      if (closing) step("closed");
      return;
    }
    shownBefore.current = open;
    const body = button.closest<HTMLElement>(".sheet-body");
    el.style.height = "";
    el.style.overflow = "";
    const full = el.getBoundingClientRect().height;
    const from = height.current ?? (open ? 0 : full);
    const to = open ? full : 0;
    const finish = () => {
      height.current = null;
      // Hidden in the frame the last step is drawn in, not a frame later when React renders it.
      if (!open) el.hidden = true;
      el.style.height = "";
      el.style.overflow = "";
      if (!open) step("closed");
    };
    el.style.overflow = "hidden";
    el.style.height = `${from}px`;
    height.current = from;
    if (open) el.querySelector<HTMLInputElement>("input:checked")?.focus({ preventScroll: true });
    el.scrollTop = 0;
    // Where the sheet is at its tallest, the body scrolls so the row stays above the pinned buttons:
    // measured from them, so a sheet that moves whole (the keyboard, a drag) scrolls nothing.
    const actions = body?.querySelector<HTMLElement>(".filter-sheet-actions");
    const gap = () => button.getBoundingClientRect().top - (actions?.getBoundingClientRect().top ?? 0);
    const rowGap = gap();
    const hold = () => {
      if (body && actions) body.scrollTop += gap() - rowGap;
    };
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
      el.style.height = `${to}px`;
      hold();
      finish();
      return;
    }
    const start = performance.now();
    let frame = 0;
    const draw = (now: number) => {
      const p = Math.min(1, Math.max(0, (now - start) / 200));
      height.current = from + (to - from) * ease(p);
      el.style.height = `${height.current}px`;
      // WebKit scrolls the clipped groups to a choice focused by a script or an assistive click,
      // preventScroll or not: they open from their top.
      el.scrollTop = 0;
      hold();
      if (p < 1) frame = requestAnimationFrame(draw);
      else finish();
    };
    frame = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(frame);
  }, [open, closing]);
  const counted = !open && on > 0;
  return (
    <>
      <div ref={groups} id="tx-filter-more-groups" className="filter-sheet-more-groups" hidden={!open && !closing} inert={closing || undefined} data-testid="tx-filter-more-groups">
        {children}
      </div>
      <button
        ref={row}
        type="button"
        className="filter-sheet-more"
        aria-expanded={open}
        aria-controls="tx-filter-more-groups"
        aria-label={counted ? t("activity.list.moreFiltersOn", { count: on }) : undefined}
        data-testid="tx-filter-more"
        onClick={() => {
          step("toggle");
          row.current?.focus();
        }}
      >
        <span>
          {t("activity.list.moreFilters")}
          {counted && (
            <span className="filter-sheet-more-count" data-testid="tx-filter-more-count">
              {` · ${on}`}
            </span>
          )}
        </span>
        <VectorIcon name="chevronDown" size={18} className="filter-sheet-more-chevron" />
      </button>
    </>
  );
}
