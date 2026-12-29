// A calendar date ("YYYY-MM-DD", or "" for none).
//
//   <DateField label="Wallet made on" value={day} onChange={setDay} max={today()} testId="repair-birth-day" />
//
// In a window: the browser's date field, as before. On a phone: a field with the date in the user's
// words that opens a sheet with a month's grid (six rows always, so nothing moves from month to
// month); its title opens a grid of years, then of months, so a date years back is three taps.
// Dates outside min…max are shown but cannot be picked. Arrow keys move a day or a week, Page Up
// and Page Down a month; each day reads its whole date to a screen reader.

import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { useBackend } from "../api/queries";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { useT } from "../i18n";
import { DropdownChevron } from "./Dropdown";
import { VectorIcon } from "./icons/vector";
import { Sheet } from "./sheet";

/** A day as numbers: month 1–12. */
export interface Day {
  year: number;
  month: number;
  day: number;
}

export function parseDay(text: string): Day | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (!m) return null;
  const d = { year: +m[1], month: +m[2], day: +m[3] };
  const check = new Date(Date.UTC(d.year, d.month - 1, d.day));
  return check.getUTCFullYear() === d.year && check.getUTCMonth() === d.month - 1 && check.getUTCDate() === d.day ? d : null;
}

export const dayText = (d: Day) => `${String(d.year).padStart(4, "0")}-${String(d.month).padStart(2, "0")}-${String(d.day).padStart(2, "0")}`;

/** A day in the user's words ("Mar 3, 2021"). */
export const dayLabel = (d: Day, locale: string | undefined) => new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeZone: "UTC" }).format(utc(d));

const utc = (d: Day) => Date.UTC(d.year, d.month - 1, d.day);
const fromUtc = (ms: number): Day => {
  const x = new Date(ms);
  return { year: x.getUTCFullYear(), month: x.getUTCMonth() + 1, day: x.getUTCDate() };
};
export const addDays = (d: Day, n: number) => fromUtc(utc(d) + n * 86_400_000);
export function addMonths(d: Day, n: number): Day {
  const index = d.year * 12 + (d.month - 1) + n;
  const year = Math.floor(index / 12);
  const month = (index % 12) + 1;
  const last = new Date(Date.UTC(year, month, 0)).getUTCDate();
  return { year, month, day: Math.min(d.day, last) };
}

/** Whether `d` is inside `min`…`max` (either may be ""). */
export function inRange(d: Day, min?: string, max?: string): boolean {
  const t = dayText(d);
  return (!min || t >= min) && (!max || t <= max);
}

/** The nearest day inside min and max ("YYYY-MM-DD"; a bound that is no date counts as none). */
export function clampDay(d: Day, min?: string, max?: string): Day {
  const lo = min ? parseDay(min) : null;
  const hi = max ? parseDay(max) : null;
  const t = dayText(d);
  return lo && t < dayText(lo) ? lo : hi && t > dayText(hi) ? hi : d;
}

/** The 42 days of a month's grid, starting on the week's first day (1 Monday … 7 Sunday). */
export function monthGrid(year: number, month: number, firstDay: number): Day[] {
  const first = { year, month, day: 1 };
  const weekday = new Date(utc(first)).getUTCDay() || 7;
  const lead = (weekday - firstDay + 7) % 7;
  const start = addDays(first, -lead);
  return Array.from({ length: 42 }, (_, i) => addDays(start, i));
}

/** The locale's first day of the week (1 Monday … 7 Sunday): Intl's week info where the engine has it. */
export function firstDayOfWeek(locale: string | undefined): number {
  try {
    const l = new Intl.Locale(locale ?? navigator.language) as Intl.Locale & { getWeekInfo?: () => { firstDay: number }; weekInfo?: { firstDay: number } };
    const info = l.getWeekInfo?.() ?? l.weekInfo;
    if (info?.firstDay) return info.firstDay;
    return ["US", "CA", "MX", "BR", "JP", "KR", "IL", "PH", "IN", "TW", "HK", "ZA", "AU"].includes(l.maximize().region ?? "") ? 7 : 1;
  } catch {
    return 1;
  }
}

const today = (): Day => {
  const n = new Date();
  return { year: n.getFullYear(), month: n.getMonth() + 1, day: n.getDate() };
};

export function DateField({
  label,
  value,
  onChange,
  testId,
  min,
  max,
  placeholder,
  labelledBy,
  disabled = false,
  invalid = false,
  describedBy,
}: {
  /** The sheet's title, and the field's name when no visible label names it. */
  label: string;
  value: string;
  onChange: (value: string) => void;
  testId: string;
  min?: string;
  max?: string;
  /** The field's words while no date is chosen. */
  placeholder?: string;
  /** The id of the visible label beside it. */
  labelledBy?: string;
  disabled?: boolean;
  /** The chosen date is refused; `describedBy` names the line that says why. */
  invalid?: boolean;
  describedBy?: string;
}) {
  const compact = useCompact();
  const { locale } = useBackend();
  const valueId = useId();
  const [open, setOpen] = useState(false);
  if (!compact)
    return (
      <input
        type="date"
        data-testid={testId}
        min={min}
        max={max}
        value={value}
        disabled={disabled}
        aria-labelledby={labelledBy}
        aria-label={labelledBy ? undefined : label}
        aria-invalid={invalid || undefined}
        aria-describedby={describedBy}
        onChange={(e) => onChange(e.target.value)}
        onBlur={(e) => {
          const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(e.currentTarget.value);
          if (!match) return;
          const year = Number(match[1]);
          if (year < 1 || year > 99) return;
          onChange(`20${String(year).padStart(2, "0")}-${match[2]}-${match[3]}`);
        }}
      />
    );
  const chosen = parseDay(value);
  const shown = chosen ? dayLabel(chosen, locale) : (placeholder ?? "");
  return (
    <>
      <button
        type="button"
        className="select-trigger date-field"
        data-testid={testId}
        data-value={value}
        aria-haspopup="dialog"
        aria-labelledby={labelledBy ? `${labelledBy} ${valueId}` : undefined}
        aria-label={labelledBy ? undefined : `${label}, ${shown}`}
        aria-invalid={invalid || undefined}
        aria-describedby={describedBy}
        disabled={disabled}
        onClick={() => {
          device.haptic("selection");
          setOpen(true);
        }}
      >
        <span className={chosen ? "select-trigger-value" : "select-trigger-value is-placeholder"} id={valueId}>
          {shown}
        </span>
        <DropdownChevron />
      </button>
      {open && (
        <DateSheet
          title={label}
          value={chosen}
          min={min}
          max={max}
          locale={locale}
          testId={testId}
          onPick={(d) => {
            setOpen(false);
            onChange(dayText(d));
          }}
          onClose={() => setOpen(false)}
        />
      )}
    </>
  );
}

type View = "days" | "years" | "months";

function DateSheet({ title, value, min, max, locale, testId, onPick, onClose }: { title: string; value: Day | null; min?: string; max?: string; locale: string | undefined; testId: string; onPick: (d: Day) => void; onClose: () => void }) {
  const t = useT();
  const now = today();
  const minDay = min ? parseDay(min) : null;
  const maxDay = max ? parseDay(max) : null;
  const clamp = (d: Day) => clampDay(d, min, max);
  const [cursor, setCursor] = useState<Day>(() => clamp(value ?? now));
  const [view, setView] = useState<View>("days");
  const grid = useRef<HTMLDivElement>(null);
  /** A key moved the day: focus follows it (a header button keeps its own focus). */
  const keyed = useRef(false);
  const firstDay = firstDayOfWeek(locale);
  const days = monthGrid(cursor.year, cursor.month, firstDay);
  const fmt = (opts: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(locale, { ...opts, timeZone: "UTC" });
  const monthTitle = fmt({ month: "long", year: "numeric" }).format(utc({ ...cursor, day: 1 }));
  const fullDate = fmt({ dateStyle: "full" });
  const weekdays = days.slice(0, 7).map((d) => fmt({ weekday: "narrow" }).format(utc(d)));
  const yearPage = Math.floor(cursor.year / 12) * 12;
  const monthOpen = (year: number, month: number) => (!minDay || year * 12 + month >= minDay.year * 12 + minDay.month) && (!maxDay || year * 12 + month <= maxDay.year * 12 + maxDay.month);
  const heading = view === "days" ? monthTitle : view === "months" ? String(cursor.year) : `${yearPage} – ${yearPage + 11}`;
  const yearOpen = (year: number) => (!minDay || year >= minDay.year) && (!maxDay || year <= maxDay.year);

  // The day that has focus moves with the arrow keys; the grid follows it across months.
  useEffect(() => {
    if (view !== "days" || !keyed.current) return;
    keyed.current = false;
    grid.current?.querySelector<HTMLElement>(`[data-day="${dayText(cursor)}"]`)?.focus({ preventScroll: true });
  }, [cursor, view]);

  // A date chosen elsewhere while the sheet is open: the grid shows its month.
  const valueText = value ? dayText(value) : "";
  const [seenValue, setSeenValue] = useState(valueText);
  if (seenValue !== valueText) {
    setSeenValue(valueText);
    if (value) setCursor(clamp(value));
  }

  const onKey = (e: KeyboardEvent) => {
    const back = getComputedStyle(e.currentTarget).direction === "rtl" ? 1 : -1;
    const step: Record<string, () => Day> = {
      ArrowLeft: () => addDays(cursor, back),
      ArrowRight: () => addDays(cursor, -back),
      ArrowUp: () => addDays(cursor, -7),
      ArrowDown: () => addDays(cursor, 7),
      PageUp: () => addMonths(cursor, -1),
      PageDown: () => addMonths(cursor, 1),
    };
    const go = step[e.key];
    if (!go) return;
    e.preventDefault();
    const to = go();
    if (!inRange(to, min, max)) return;
    keyed.current = true;
    setCursor(to);
  };
  const page = (by: number) => {
    device.haptic("selection");
    if (view === "days") setCursor(clamp(addMonths({ ...cursor, day: 1 }, by)));
    else if (view === "months") setCursor(clamp({ ...cursor, year: cursor.year + by, day: 1 }));
    else setCursor(clamp({ ...cursor, year: cursor.year + by * 12, day: 1 }));
  };
  const canPage = (by: number) =>
    view === "days" ? monthOpen(addMonths({ ...cursor, day: 1 }, by).year, addMonths({ ...cursor, day: 1 }, by).month) : view === "months" ? yearOpen(cursor.year + by) : Array.from({ length: 12 }, (_, i) => yearPage + by * 12 + i).some(yearOpen);

  return (
    <Sheet title={title} width="small" testId={`${testId}-sheet`} onClose={onClose}>
      <div className="date-sheet">
        <div className="date-sheet-head">
          <button type="button" className="date-sheet-step" data-testid={`${testId}-prev`} data-enter-repeats aria-label={t(`components.datePicker.prev.${view}`)} disabled={!canPage(-1)} onClick={() => page(-1)}>
            <VectorIcon name="back" size={20} />
          </button>
          <button
            type="button"
            className="date-sheet-title"
            data-testid={`${testId}-title`}
            aria-label={view === "days" ? `${heading}, ${t("components.datePicker.choose")}` : undefined}
            onClick={() => {
              device.haptic("selection");
              setView(view === "days" ? "years" : "days");
            }}
          >
            <span aria-live="polite">{heading}</span>
            <DropdownChevron />
          </button>
          <button type="button" className="date-sheet-step is-next" data-testid={`${testId}-next`} data-enter-repeats aria-label={t(`components.datePicker.next.${view}`)} disabled={!canPage(1)} onClick={() => page(1)}>
            <VectorIcon name="back" size={20} />
          </button>
        </div>
        {view === "days" && (
          <div className="date-grid" role="group" aria-label={monthTitle} ref={grid} onKeyDown={onKey}>
            {weekdays.map((w, i) => (
              <span key={`w${i}`} className="date-weekday" aria-hidden="true">
                {w}
              </span>
            ))}
            {days.map((d) => {
              const text = dayText(d);
              const inMonth = d.month === cursor.month;
              const open = inRange(d, min, max);
              const picked = value !== null && text === dayText(value);
              const isToday = text === dayText(now);
              return inMonth ? (
                <button
                  key={text}
                  type="button"
                  className="date-day"
                  data-day={text}
                  data-testid={`${testId}-day-${text}`}
                  aria-label={fullDate.format(utc(d))}
                  aria-pressed={picked}
                  aria-current={isToday ? "date" : undefined}
                  tabIndex={text === dayText(cursor) ? 0 : -1}
                  data-autofocus={text === dayText(cursor) || undefined}
                  disabled={!open}
                  // The arrow keys move from the day that has focus, however it got it.
                  onFocus={() => text !== dayText(cursor) && setCursor(d)}
                  onClick={() => {
                    device.haptic("selection");
                    onPick(d);
                  }}
                >
                  {d.day}
                </button>
              ) : (
                <span key={text} className="date-day is-outside" aria-hidden="true" />
              );
            })}
          </div>
        )}
        {view === "years" && (
          <div className="date-choices" role="group" aria-label={t("components.datePicker.choose")}>
            {Array.from({ length: 12 }, (_, i) => yearPage + i).map((year) => (
              <button
                key={year}
                type="button"
                className="date-choice"
                data-testid={`${testId}-year-${year}`}
                aria-pressed={year === cursor.year}
                disabled={!yearOpen(year)}
                onClick={() => {
                  device.haptic("selection");
                  setCursor(clamp({ ...cursor, year, day: 1 }));
                  setView("months");
                }}
              >
                {year}
              </button>
            ))}
          </div>
        )}
        {view === "months" && (
          <div className="date-choices" role="group" aria-label={String(cursor.year)}>
            {Array.from({ length: 12 }, (_, i) => i + 1).map((month) => (
              <button
                key={month}
                type="button"
                className="date-choice"
                data-testid={`${testId}-month-${month}`}
                aria-pressed={month === cursor.month}
                disabled={!monthOpen(cursor.year, month)}
                onClick={() => {
                  device.haptic("selection");
                  setCursor(clamp({ year: cursor.year, month, day: 1 }));
                  setView("days");
                }}
              >
                {fmt({ month: "short" }).format(Date.UTC(2000, month - 1, 1))}
              </button>
            ))}
          </div>
        )}
      </div>
    </Sheet>
  );
}
