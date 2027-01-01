// Small adaptive pieces for the phone layout, so screens state what changes on a phone once,
// declaratively, instead of branching on the layout themselves.
//
//   <FoldOnPhone title="From" value={<>Dash wallet</>} testId="pay-from-fold">…</FoldOnPhone>
//     In a window: its children, in place, exactly as before. On a phone: one row (title, value,
//     chevron) that opens its children in a bottom sheet. Children may be a function of `close`,
//     for a pick that ends the choice.
//   <CompactOnly>…</CompactOnly>
//     Only in the compact layout: an affordance it adds (Paste beside a field, Share). A regular
//     window renders nothing of it, so its layout stays exactly as is.

import { useId, useImperativeHandle, useLayoutEffect, useRef, useState, type ComponentProps, type ReactNode, type RefObject } from "react";
import { device } from "../app/device";
import { useCompact } from "../app/layout";
import { formatLocale, useT } from "../i18n";
import { DashButton } from "./button";
import { VectorIcon, type VectorName } from "./icons/vector";
import { SearchField } from "./SearchField";
import { Sheet } from "./sheet";
import type { Ref } from "react";

export function CompactOnly({ children }: { children: ReactNode }) {
  return useCompact() ? children : null;
}

/** Only in a regular window: what makes no sense on a phone (a sidebar's wording, a data
 * directory, a "coming soon" row). A phone renders nothing of it. */
export function RegularOnly({ children }: { children: ReactNode }) {
  return useCompact() ? null : children;
}

export const Chevron = ({ className }: { className: string }) => (
  <svg className={className} viewBox="0 0 20 20" aria-hidden="true">
    <path d="m7.5 4 6 6-6 6" />
  </svg>
);

export type RowTone = "blue" | "green" | "orange" | "deep" | "gray";

/** A grouped row's glyph tile, the one More's rows carry. */
export function RowIcon({ name, tone = "blue" }: { name: VectorName; tone?: RowTone }) {
  return (
    <span className={`more-row-icon is-${tone}`} aria-hidden="true">
      <VectorIcon name={name} size={20} />
    </span>
  );
}

/** A row's glyph on a phone only (a switch's label), nothing in a window. */
export function PhoneRowIcon(props: { name: VectorName; tone?: RowTone }) {
  return useCompact() ? <RowIcon {...props} /> : null;
}

/** A checkbox in a window; on a phone, where it is drawn as a switch, it is announced as one. */
export function SwitchInput(input: Omit<ComponentProps<"input">, "type" | "role">) {
  const compact = useCompact();
  return <input type="checkbox" {...input} {...(compact && { role: "switch", "aria-checked": Boolean(input.checked) })} />;
}

/** Calls `fit` when one of `boxes` changes size. Where the fit itself changes their sizes, they are watched again only from
 * the next frame: resized while they are watched, they would be undelivered in this one, which the browser reports as a
 * loop. Returns the stop. */
function watchBoxes(boxes: readonly Element[], fit: () => void): () => void {
  let frame = 0;
  const sizes = () =>
    boxes
      .map((box) => {
        const { width, height } = box.getBoundingClientRect();
        return `${width} ${height}`;
      })
      .join();
  const seen = new ResizeObserver(() => {
    const before = sizes();
    fit();
    if (sizes() === before) return;
    seen.disconnect();
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => boxes.forEach((box) => seen.observe(box)));
  });
  boxes.forEach((box) => seen.observe(box));
  return () => {
    cancelAnimationFrame(frame);
    seen.disconnect();
  };
}

/** The smallest a balance is drawn in Home's one-line strip, in px. */
const STRIP_SMALLEST = 11;

/** Home's balances side by side on a short phone (compact-design.css, "a short phone's Home"): where their amounts are
 * wider than the line, all step down together until they fit (`--strip-fit`), so none is cut or drawn over its
 * neighbour; where they would get too small to read, the last one takes a line of its own (`data-wraps`). */
export function useStripFit(strip: RefObject<HTMLElement | null>, drawn: boolean) {
  // What the last fit was for: with the same words in the same room it still holds, and measuring again would unwrap the
  // strip for a moment, which can move a page scrolled to its end.
  const fitted = useRef("");
  useLayoutEffect(() => {
    const el = strip.current;
    if (!el || !drawn || typeof ResizeObserver === "undefined") return;
    const fit = () => {
      const now = [el.clientWidth, getComputedStyle(el).fontSize, getComputedStyle(el).flexDirection, el.childElementCount, el.textContent].join("|");
      if (now === fitted.current && el.scrollWidth <= el.clientWidth) return;
      fitted.current = now;
      el.style.removeProperty("--strip-fit");
      delete el.dataset.wraps;
      if (getComputedStyle(el).flexDirection !== "row") return;
      const full = el.querySelector(".breakdown-amount");
      const most = full ? parseFloat(getComputedStyle(full).fontSize) : 0;
      const fits = () => el.scrollWidth <= el.clientWidth;
      for (let size = most - 1; !fits() && size >= STRIP_SMALLEST; size--) el.style.setProperty("--strip-fit", String(size / most));
      if (fits()) return;
      el.style.removeProperty("--strip-fit");
      el.dataset.wraps = "";
    };
    fit();
    return watchBoxes([el, ...el.children], fit);
  });
}

/** The smallest a shortcut's name is drawn on a phone, in px. */
const TITLE_SMALLEST = 11;

/** How much larger two lines must let a row's names be, in px, to be worth more than one. */
const TITLE_WORTH_WRAPPING = 2;

/** A phone's row of shortcuts, each name on one line under its glyph: where one is wider than its tile, the row's names
 * step down together until all are whole (`--title-fit`). Where that makes them too small, or much smaller than two lines
 * would, they may take a second line, at a space or a syllable (`data-wraps="words"`). Only a word too long for both is
 * broken anywhere (`"anywhere"`): no shipped name is. */
export function useTitleFit(row: RefObject<HTMLElement | null>, drawn: boolean) {
  const fitted = useRef("");
  useLayoutEffect(() => {
    const el = row.current;
    if (!el || !drawn || typeof ResizeObserver === "undefined") return;
    const titles = [...el.querySelectorAll<HTMLElement>(".shortcut-title")];
    // Laid-out sizes, in fractions of a px: a tile is seldom a whole number wide, and a slot being dragged is drawn larger.
    const px = (value: string) => parseFloat(value) || 0;
    const fits = () =>
      titles.every((title) => {
        const tile = getComputedStyle(title.parentElement!);
        const room = px(tile.width) - px(tile.paddingInlineStart) - px(tile.paddingInlineEnd) - px(tile.borderInlineStartWidth) - px(tile.borderInlineEndWidth);
        const { width, height, lineHeight } = getComputedStyle(title);
        return px(width) <= room + 0.1 && px(height) < 2.5 * px(lineHeight);
      });
    const fit = () => {
      const now = [el.clientWidth, getComputedStyle(document.documentElement).fontSize, ...titles.map((title) => title.textContent)].join("|");
      if (titles.length === 0 || (now === fitted.current && fits())) return;
      fitted.current = now;
      el.style.removeProperty("--title-fit");
      delete el.dataset.wraps;
      const most = parseFloat(getComputedStyle(titles[0]).fontSize);
      /** The largest size at which all fit, as the row now lays them out; `null` where none does. */
      const largest = () => {
        el.style.removeProperty("--title-fit");
        for (let size = most; ; size = Math.max(size - 1, TITLE_SMALLEST)) {
          if (size < most) el.style.setProperty("--title-fit", String(size / most));
          if (fits()) return size;
          if (size <= TITLE_SMALLEST) return null;
        }
      };
      const one = largest();
      if (one === most) return;
      el.dataset.wraps = "words";
      const two = largest();
      if (one !== null && (two === null || two - one <= TITLE_WORTH_WRAPPING)) {
        delete el.dataset.wraps;
        el.style.setProperty("--title-fit", String(one / most));
      } else if (two === null) el.dataset.wraps = "anywhere";
    };
    fit();
    return watchBoxes([el, ...titles], fit);
  });
}

/** How much smaller a row's name is drawn, at most, to keep its longest word whole. */
const NAME_SMALLEST = 0.85;

/** Nothing in a row gives way to its name: where the name's longest word is wider than the room beside the icon and the
 * control or arrow, the name is drawn that much smaller (`data-long-name`, `--name-fit`); where that would be too small,
 * its words may break, at a syllable where the system knows the language's (`data-breaks`). */
function fitName(row: HTMLElement, name: HTMLElement) {
  const width = (style: Partial<CSSStyleDeclaration>) => {
    Object.assign(name.style, style);
    const drawn = name.getBoundingClientRect().width;
    name.removeAttribute("style");
    return drawn;
  };
  const room = width({ flex: "1 1 0", minWidth: "0" });
  // As wide as what no line can break: a word, or in a script without spaces a character.
  const longest = () => width({ flex: "none", width: "min-content", overflowWrap: "normal" });
  if (room <= 0) return;
  // Letters do not shrink evenly (whole pixels on some screens), so each size is measured too.
  let ratio = 1;
  for (let word = longest(); word > room; word = longest()) {
    row.setAttribute("data-long-name", "");
    ratio = Math.floor(((ratio * (room - 0.5)) / word) * 1000) / 1000;
    if (ratio < NAME_SMALLEST) {
      row.style.removeProperty("--name-fit");
      row.setAttribute("data-breaks", "");
      return;
    }
    row.style.setProperty("--name-fit", String(ratio));
  }
}

/** The share of a row's width a value beside its title may take: compact-list.css's `max-width: 55%`. */
const VALUE_BESIDE = 0.55;

/** A phone row's text at large sizes (C2-32), from its title's and value's own text (so the choice
 * never flips back): a value that does not fit beside its title, or is wider than the 55% of the row
 * a value beside it may take (compact-list.css), goes under it, whole (`data-value-under`); a name too
 * long for its line is fitted (`fitName`); a row taller than one line keeps its glyph on the title's
 * first line (`data-tall`). `most`: the share a value may take, where the row's list gives it another. */
export function useRowFit(row: RefObject<HTMLElement | null>, drawn: boolean, most = VALUE_BESIDE) {
  useLayoutEffect(() => {
    const el = row.current;
    if (!el || !drawn || typeof ResizeObserver === "undefined") return;
    const pen = document.createElement("canvas").getContext("2d");
    const textWidth = (node: Element) => {
      if (!pen) return 0;
      const s = getComputedStyle(node);
      pen.font = `${s.fontStyle} ${s.fontWeight} ${s.fontSize} ${s.fontFamily}`;
      return pen.measureText(node.textContent ?? "").width;
    };
    const check = () => {
      const title = el.querySelector<HTMLElement>(":scope > .ph-item-title");
      if (!title) return;
      el.style.removeProperty("--name-fit");
      el.removeAttribute("data-long-name");
      el.removeAttribute("data-breaks");
      const value = el.querySelector(":scope > .ph-item-value");
      const s = getComputedStyle(el);
      const gap = parseFloat(s.columnGap) || 0;
      let under = false;
      if (value) {
        const others = [...el.children].filter((c) => c !== title && c !== value).reduce((w, c) => w + c.getBoundingClientRect().width + gap, 0);
        const content = el.clientWidth - parseFloat(s.paddingInlineStart) - parseFloat(s.paddingInlineEnd);
        // An address gives way to the name, shortened in its middle, down to a third of the row.
        const wide = value.querySelector(".address-line") ? content / 3 : textWidth(value);
        under = textWidth(title) + wide > content - others - gap + 0.5 || wide > content * most + 0.5;
      }
      if (under !== el.hasAttribute("data-value-under")) el.toggleAttribute("data-value-under", under);
      if (under || !value) fitName(el, title);
      const words = title.classList.contains("ph-stack") ? (title.firstElementChild ?? title) : title;
      const tall = under || words.getBoundingClientRect().height > parseFloat(getComputedStyle(words).lineHeight) * 1.5;
      if (tall !== el.hasAttribute("data-tall")) el.toggleAttribute("data-tall", tall);
    };
    let live = true;
    // A script's letters load only once it is drawn, and its words are wider or narrower then.
    const checkText = () => {
      check();
      const { fontWeight, fontSize, fontFamily } = getComputedStyle(el);
      const letters = document.fonts?.load(`${fontWeight} ${fontSize} ${fontFamily}`, el.textContent ?? "");
      letters?.then(() => live && check()).catch(() => undefined);
    };
    checkText();
    const unwatch = watchBoxes([el], check);
    // A new value (another language, another choice) in a row of the same size.
    const edits = new MutationObserver(checkText);
    edits.observe(el, { childList: true, characterData: true, subtree: true });
    return () => {
      live = false;
      unwatch();
      edits.disconnect();
    };
  }, [row, drawn, most]);
}

/** An on/off setting: a checkbox in a window, a switch on a phone, named by its row's words. */
export function SwitchRow({
  icon,
  tone,
  rowTestId,
  children,
  ...input
}: Omit<ComponentProps<"input">, "type" | "children" | "role"> & {
  icon?: VectorName;
  tone?: RowTone;
  rowTestId?: string;
  children: ReactNode;
}) {
  const name = useId();
  const row = useRef<HTMLLabelElement>(null);
  useRowFit(row, useCompact());
  return (
    <label ref={row} className="checkbox-row ph-item ph-row" data-testid={rowTestId}>
      <SwitchInput aria-labelledby={input["aria-label"] ? undefined : name} {...input} />
      {icon && <PhoneRowIcon name={icon} tone={tone} />}
      <span id={name} className="ph-item-title">
        {children}
      </span>
    </label>
  );
}

/**
 * A button that is a grouped-list row on a phone.
 *
 *   <ActionOnPhone icon="key" variant="tintedBlue" data-testid="…" onClick={…}>Show recovery phrase</ActionOnPhone>
 *
 * In a window: the DashButton it is given, exactly as before. On a phone: one row with the glyph
 * tile, its name (`label` where the window's words do not suit a row, an ellipsis say), the value
 * and a chevron. A plainRed button is a destructive row: red, with no glyph and no chevron.
 */
export function ActionOnPhone({
  icon,
  tone,
  label,
  value,
  chevron = true,
  link = false,
  ...button
}: Omit<ComponentProps<typeof DashButton>, "value"> & {
  icon?: VectorName;
  tone?: RowTone;
  label?: ReactNode;
  value?: ReactNode;
  /** False for a row whose action is done in place. */
  chevron?: boolean;
  /** A phone's row that acts in place with no glyph: its name in the link colour, so it reads as an action. */
  link?: boolean;
}) {
  const compact = useCompact();
  const row = useRef<HTMLButtonElement>(null);
  useImperativeHandle(button.ref, () => row.current as HTMLButtonElement);
  useRowFit(row, compact);
  if (!compact) return <DashButton {...button} ref={row} />;
  const { variant, size: _size, fill: _fill, why: _why, whyId: _whyId, className: _className, children, ...rest } = button;
  const destructive = variant === "plainRed";
  return (
    <button type="button" {...rest} ref={row} className={`settings-row choice-row settings-action ph-item ph-row${destructive ? " is-destructive" : link ? " is-link" : ""}`}>
      {icon && !destructive && <RowIcon name={icon} tone={tone} />}
      <span className="choice-row-title ph-item-title">{label ?? children}</span>
      {value !== undefined && value !== null && <span className="choice-row-value ph-item-value">{value}</span>}
      {chevron && !destructive && <Chevron className="choice-row-chevron ph-item-chevron" />}
    </button>
  );
}

export interface Choice<T> {
  value: T;
  label: string;
  testId?: string;
  lang?: string;
  dir?: "ltr" | "rtl";
}

/**
 * A setting with a few named values.
 *
 *   <ChoiceOnPhone title="Appearance" choices={…} current={theme} onPick={…} testId="settings-theme-row">
 *     {the window's control: a segmented row, a select}
 *   </ChoiceOnPhone>
 *
 * In a window: its children, exactly as before. On a phone: one grouped-list row (name, current
 * value, chevron) that opens a sheet of the values, the chosen one checked, and `note` (what the
 * setting does, in full) under them; a pick saves and closes.
 */
export function ChoiceOnPhone<T>({
  title,
  choices,
  current,
  onPick,
  testId,
  value,
  note,
  disabled = false,
  icon,
  tone,
  searchable = false,
  children,
}: {
  title: string;
  choices: readonly Choice<T>[];
  current: T;
  onPick: (value: T) => void;
  testId: string;
  /** What the row shows for the current value, when it is not the choice's own label. */
  value?: string;
  note?: ReactNode;
  disabled?: boolean;
  /** The row's glyph tile, where its group's rows carry one. */
  icon?: VectorName;
  tone?: RowTone;
  /** A long list: the sheet takes the whole height, with a search at its top. */
  searchable?: boolean;
  children: ReactNode;
}) {
  const compact = useCompact();
  const [open, setOpen] = useState(false);
  const row = useRef<HTMLButtonElement>(null);
  const chosen = choices.find((c) => Object.is(c.value, current));
  useRowFit(row, compact);
  if (!compact) return <>{children}</>;
  return (
    <>
      <button
        ref={row}
        type="button"
        className="settings-row choice-row ph-item ph-row"
        data-testid={testId}
        aria-haspopup="dialog"
        disabled={disabled}
        onClick={() => {
          device.haptic("selection");
          setOpen(true);
        }}
      >
        {icon && <RowIcon name={icon} tone={tone} />}
        <span className="choice-row-title ph-item-title">{title}</span>
        <span className="choice-row-value ph-item-value">{value ?? chosen?.label}</span>
        <Chevron className="choice-row-chevron ph-item-chevron" />
      </button>
      {open && <ChoiceSheet title={title} choices={choices} current={current} onPick={onPick} note={note} searchable={searchable} testId={`${testId}-sheet`} onClose={() => setOpen(false)} />}
    </>
  );
}

/** The sheet of a choice's values: the chosen one checked; a pick closes it, then saves a new value. */
export function ChoiceSheet<T>({
  title,
  choices,
  current,
  onPick,
  note,
  searchable = false,
  testId,
  onClose,
}: {
  title: string;
  choices: readonly Choice<T>[];
  current: T;
  onPick: (value: T) => void;
  note?: ReactNode;
  /** The whole height, with a search at the top: the chosen value first, the rest as they come. */
  searchable?: boolean;
  testId: string;
  onClose: () => void;
}) {
  const t = useT();
  const [query, setQuery] = useState("");
  const q = query.trim().toLocaleLowerCase();
  const chosen = choices.filter((c) => Object.is(c.value, current));
  const listed = searchable ? [...chosen, ...choices.filter((c) => !Object.is(c.value, current))] : choices;
  const shown = q ? listed.filter((c) => c.label.toLocaleLowerCase().includes(q) || (typeof c.value === "string" && c.value.toLocaleLowerCase().includes(q))) : listed;
  return (
    <Sheet title={title} width="small" testId={testId} slideOut onClose={onClose}>
      {searchable && <SheetSearch value={query} onChange={setQuery} testId={`${testId}-search`} />}
      {searchable && (
        <p className="choice-empty" role="status">
          {shown.length === 0 ? t("components.choices.noMatch") : ""}
        </p>
      )}
      <div className={searchable ? "choice-list sheet-fill" : "choice-list"} role="radiogroup" aria-label={title}>
        {shown.map((c) => {
          const on = Object.is(c.value, current);
          return (
            <button
              key={String(c.value)}
              type="button"
              role="radio"
              aria-checked={on}
              className="choice-option"
              data-testid={c.testId}
              data-autofocus={on || undefined}
              onClick={() => {
                device.haptic("selection");
                onClose();
                if (!on) onPick(c.value);
              }}
            >
              <span className="choice-option-label">
                {c.lang || c.dir ? (
                  <bdi lang={c.lang} dir={c.dir ?? "auto"}>
                    {c.label}
                  </bdi>
                ) : (
                  c.label
                )}
              </span>
              <svg className="choice-option-check" viewBox="0 0 20 20" aria-hidden="true">
                <path d="M4.5 10.5 8 14l7.5-8" />
              </svg>
            </button>
          );
        })}
      </div>
      {note && <p className="choice-note">{note}</p>}
    </Sheet>
  );
}

/** The search at the top of a full-height sheet of choices: it stays put while the list scrolls. */
export function SheetSearch({ value, onChange, testId }: { value: string; onChange: (value: string) => void; testId: string }) {
  const t = useT();
  return (
    <div className="sheet-search">
      <SearchField testId={testId} label={t("components.choices.search")} value={value} onChange={onChange} />
    </div>
  );
}

/**
 * A whole number in a small range. In a window: its children (the text field), exactly as before.
 * On a phone: a row with its name, one line of `note`, and − value + buttons of at least 44 pt.
 */
export function StepperOnPhone({ children, ...stepper }: StepperProps & { children: ReactNode }) {
  return useCompact() ? <Stepper {...stepper} /> : <>{children}</>;
}

interface StepperProps {
  title: string;
  note?: string;
  value: number;
  min: number;
  max: number;
  onChange: (value: number) => void;
  testId: string;
  disabled?: boolean;
}

/** `StepperOnPhone`'s row, in a window too. */
export function Stepper({ title, note, value, min, max, onChange, testId, disabled = false }: StepperProps) {
  const t = useT();
  const row = useRef<HTMLDivElement>(null);
  useRowFit(row, useCompact());
  const shown = Number.isFinite(value) ? value : min;
  const move = (by: number) => {
    device.haptic("selection");
    onChange(Math.min(max, Math.max(min, shown + by)));
  };
  return (
    <div ref={row} className="settings-row stepper-row ph-item ph-row" data-testid={testId} role="group" aria-label={title}>
      <span className="stepper-row-text ph-item-title ph-stack">
        <span className="stepper-row-title">{title}</span>
        {note && <span className="stepper-row-note ph-item-note">{note}</span>}
      </span>
      <span className="stepper">
        <button type="button" className="stepper-button" data-testid={`${testId}-less`} aria-label={t("components.stepper.less", { name: title })} disabled={disabled || shown <= min} onClick={() => move(-1)}>
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M5 10h10" />
          </svg>
        </button>
        <output className="stepper-value" data-testid={`${testId}-value`} aria-live="polite">
          {shown.toLocaleString(formatLocale(undefined))}
        </output>
        <button type="button" className="stepper-button" data-testid={`${testId}-more`} aria-label={t("components.stepper.more", { name: title })} disabled={disabled || shown >= max} onClick={() => move(1)}>
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M5 10h10M10 5v10" />
          </svg>
        </button>
      </span>
    </div>
  );
}

export function FoldOnPhone({
  title,
  value,
  note,
  testId,
  disabled = false,
  icon,
  tone,
  rowRef,
  returnFocus,
  children,
}: {
  title: string;
  /** The row itself, for focus to come back to. */
  rowRef?: Ref<HTMLElement>;
  /** Where focus goes instead as the choice closes (`Sheet`). */
  returnFocus?: () => HTMLElement | null;
  /** What is chosen now, on the row's end. */
  value?: ReactNode;
  /** A line under the row's title (what the options hold). */
  note?: ReactNode;
  testId: string;
  disabled?: boolean;
  /** The row's glyph tile, where its group's rows carry one. */
  icon?: VectorName;
  tone?: RowTone;
  /** Or a function of `close`, for a child that ends the choice. */
  children: ReactNode | ((close: () => void) => ReactNode);
}) {
  const compact = useCompact();
  const [open, setOpen] = useState(false);
  const close = () => setOpen(false);
  const body = typeof children === "function" ? children(close) : children;
  if (!compact) return <>{body}</>;
  return (
    <>
      <button
        ref={rowRef as Ref<HTMLButtonElement> | undefined}
        type="button"
        className="fold-row ph-item ph-row"
        data-testid={testId}
        aria-haspopup="dialog"
        disabled={disabled}
        onClick={() => {
          device.haptic("selection");
          setOpen(true);
        }}
      >
        {icon && <RowIcon name={icon} tone={tone} />}
        <span className="fold-row-text ph-item-title ph-stack">
          <span className="fold-row-title">{title}</span>
          {note && <span className="fold-row-note ph-item-note">{note}</span>}
        </span>
        {value && <span className="fold-row-value ph-item-value">{value}</span>}
        <Chevron className="fold-row-chevron ph-item-chevron" />
      </button>
      {open && (
        <Sheet title={title} width="small" testId={`${testId}-sheet`} returnFocus={returnFocus} onClose={close}>
          <div className="fold-sheet">{body}</div>
        </Sheet>
      )}
    </>
  );
}
