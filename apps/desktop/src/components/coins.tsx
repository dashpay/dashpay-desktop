// The coin table and the selection's summary (U-03 D7, U-05 D19): Pay's coin control and
// Tools ▸ Coin Selection render these, over the same `txid:vout` selection. Coin Selection adds
// dash-qt's columns, sortable headers, the tree by address and a cell of row actions.

import { useId, useLayoutEffect, useMemo, type CSSProperties, type ReactNode } from "react";
import { useCompact } from "../app/layout";
import { DataList, type DataColumn } from "./DataList";
import type { CoinSelectionSummary, Utxo } from "../api/generated/types";
import type { Display } from "../format/display";
import { shortAddress } from "../format/tx";
import { formatLocale, t as tNow, useT } from "../i18n";
import { bulkSelectable, notSelectable, outpointKey } from "../screens/pay/model";
import { coinLabel, coinStatus, columnTitle, type CoinColumn, type CoinGroup, type CoinSort, type CoinSortColumn } from "../tools/coins";
import { AmountText, drawsGlyph } from "./basics";

/** Coin Selection's view of the table. */
export interface CoinTableDetail {
  sort: CoinSort;
  onSort: (column: CoinColumn) => void;
  /** Tree mode: the coins under one row per address. */
  groups: CoinGroup[] | null;
  onToggleGroup: (g: CoinGroup) => void;
  actions: (u: Utxo) => ReactNode;
}

interface Props {
  coins: Utxo[];
  /** The display settings (U-04 D4): the unit and its name. */
  shown: Display;
  selected: ReadonlySet<string>;
  onToggle: (key: string, on: boolean) => void;
  sort?: { column: CoinSortColumn; ascending: boolean; onSort: (column: CoinSortColumn) => void };
  detail?: CoinTableDetail;
  /** Why the list can't take a coin, which then can't be ticked: what the payment that chooses from it refuses. */
  why?: (u: Utxo) => string | null;
}

const coinDate = (u: Utxo) => (u.timestamp === null ? "—" : new Date(u.timestamp * 1000).toLocaleString(formatLocale(undefined), { dateStyle: "short", timeStyle: "short" }));
/** The length of the longest of `coins`' figures as `full` writes them: the largest coin's, as a
 * figure only grows with its value (a wallet's whole list: compared one by one, never spread into one
 * call, and one figure written). */
export function longestFigure(coins: readonly Utxo[], full: (duffs: number) => string): number {
  if (coins.length === 0) return 0;
  let most = coins[0].amount;
  for (const u of coins) if (u.amount > most) most = u.amount;
  return full(most).length;
}

/** Where any row of a table is too narrow for its figure, its unit, its date and its chevron side by
 * side, every row is drawn cramped (`data-cramped`): a written-out unit (mDASH, μDASH, duffs) goes
 * under its figure and the date takes a line of its own, so the figures keep one column, left to right
 * and right to left, and every row stays inside its card. Checked as the table is drawn, when its
 * figures are drawn anew, and when the list's width or the text size changes, a frame later: what it
 * watches (the list's width and a figure's height) never changes by the rows growing, so a check never
 * sets off another, and nothing is checked at rest. `key` is what else changes the answer (the unit,
 * the longest figure, the number of rows). */
function useCrampedRows(figures: string, on: boolean, key: string) {
  useLayoutEffect(() => {
    if (!on || typeof ResizeObserver === "undefined") return;
    const all = () => [...document.querySelectorAll<HTMLElement>(`[data-figures="${figures}"]`)];
    const check = () => {
      const each = all();
      for (const f of each) f.removeAttribute("data-cramped");
      const cramped = each.some((f) => {
        const main = f.closest<HTMLElement>(".data-list-main");
        const row = f.closest<HTMLElement>(".data-list-row");
        const date = main?.querySelector(".data-list-trailing")?.getBoundingClientRect();
        if (!main || !row || !date) return false;
        const amount = f.getBoundingClientRect();
        const over = (e: HTMLElement) => e.scrollWidth > e.clientWidth + 0.5;
        return over(main) || over(row) || (amount.left < date.right - 0.5 && date.left < amount.right - 0.5);
      });
      for (const f of each) f.toggleAttribute("data-cramped", cramped);
    };
    check();
    const now = () => {
      const first = all()[0];
      return `${first?.closest(".data-list")?.clientWidth ?? 0} ${first?.querySelector(".amount-number")?.getBoundingClientRect().height ?? 0}`;
    };
    let seen = now();
    let frame = 0;
    const again = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const at = now();
        if (at === seen) return;
        seen = at;
        check();
      });
    };
    const watch = new ResizeObserver(again);
    const observeFirst = () => {
      watch.disconnect();
      const first = all()[0];
      const list = first?.closest(".data-list");
      const number = first?.querySelector(".amount-number");
      if (list) watch.observe(list);
      if (number) watch.observe(number);
    };
    observeFirst();
    // Figures drawn anew (List and Tree, a coin swapped for another) carry no decision: decided again.
    const selector = `[data-figures="${figures}"]`;
    const holds = (n: Node) => n instanceof Element && (n.matches(selector) || n.querySelector(selector) !== null);
    const redrawn = new MutationObserver((records) => {
      if (!records.some((r) => [...r.addedNodes, ...r.removedNodes].some(holds))) return;
      observeFirst();
      seen = now();
      check();
    });
    redrawn.observe(document.body, { childList: true, subtree: true });
    // A web font that arrives after the table is drawn changes its widths without changing a size
    // watched here: checked once more then.
    let live = true;
    void document.fonts?.ready.then(() => live && check());
    return () => {
      live = false;
      cancelAnimationFrame(frame);
      watch.disconnect();
      redrawn.disconnect();
    };
  }, [figures, on, key]);
}

/** A date's day and its time, cut from `text` (the formatter's string) where `parts` (its
 * `formatToParts`) put the separator before the time: the day with the separator's own characters,
 * the space the line may break at, and the time with its day period. Joined, they are `text`.
 * `null` where the time does not follow the day across a plain space, one a line may break at (the
 * caller draws `text` as it is). */
export function dayAndTime(parts: Intl.DateTimeFormatPart[], text: string): [string, string, string] | null {
  const at = parts.findIndex((p) => p.type === "hour" || p.type === "dayPeriod");
  if (at < 2 || parts[at - 1].type !== "literal" || parts.reduce((n, p) => n + p.value.length, 0) !== text.length) return null;
  const sep = parts[at - 1].value;
  const start = parts.slice(0, at - 1).reduce((n, p) => n + p.value.length, 0);
  const gap = /^([^ ]*)( +)$/u.exec(text.slice(start, start + sep.length));
  if (!gap) return null;
  const day = start + gap[1].length;
  const time = start + sep.length;
  return [text.slice(0, day), text.slice(day, time), text.slice(time)];
}

/** A coin's date as the app words dates on a phone ("Oct 6, 5:45 AM"; the year when not this one).
 * Its day and its time each stay whole, so a narrow row breaks it only between them. */
const coinPhoneDate = (u: Utxo): ReactNode => {
  if (u.timestamp === null) return "—";
  const at = new Date(u.timestamp * 1000);
  const year = at.getFullYear() === new Date().getFullYear() ? undefined : "numeric";
  const format = new Intl.DateTimeFormat(formatLocale(undefined), { year, month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
  const text = format.format(at);
  const split = dayAndTime(format.formatToParts(at), text);
  if (!split) return text;
  return (
    <>
      <span className="coin-date-part">{split[0]}</span>
      {split[1]}
      <span className="coin-date-part">{split[2]}</span>
    </>
  );
};

function CoinCheck({ u, shown, selected, onToggle, why }: { u: Utxo; shown: Display; selected: ReadonlySet<string>; onToggle: (key: string, on: boolean) => void; why: (u: Utxo) => string | null }) {
  const t = useT();
  const heldId = useId();
  const key = outpointKey(u.outpoint);
  const reason = why(u);
  const on = selected.has(key);
  const held = u.pendingUnproven && reason === notSelectable(u) ? t("components.coins.pendingUnproven.text") : null;
  return (
    <>
      <input
        type="checkbox"
        aria-label={t("components.coins.use", { amount: shown.exact(u.amount), unit: shown.name, party: u.label || shortAddress(u.address) })}
        checked={on}
        disabled={reason !== null && !on}
        aria-describedby={held ? heldId : undefined}
        onChange={(e) => onToggle(key, e.target.checked)}
      />
      {held && (
        <span id={heldId} hidden>
          {held}
        </span>
      )}
    </>
  );
}

function GroupCheck({ g, selected, detail }: { g: CoinGroup; selected: ReadonlySet<string>; detail: CoinTableDetail }) {
  const t = useT();
  const selectable = g.coins.filter(bulkSelectable);
  const all = selectable.length > 0 && selectable.every((u) => selected.has(outpointKey(u.outpoint)));
  return (
    <input
      type="checkbox"
      aria-label={t("components.coins.useAll", { address: shortAddress(g.address) })}
      checked={all}
      disabled={selectable.length === 0}
      onChange={() => detail.onToggleGroup(g)}
    />
  );
}

function GroupRow({ g, shown, selected, detail }: { g: CoinGroup; shown: Display; selected: ReadonlySet<string>; detail: CoinTableDetail }) {
  const t = useT();
  return (
    <tr className="coin-group" data-testid={`coin-group-${g.address}`}>
      <td>
        <GroupCheck g={g} selected={selected} detail={detail} />
      </td>
      <td className="num">
        <bdi dir="ltr">{shown.exact(g.total)}</bdi>
      </td>
      <td>{g.label}</td>
      <td className="mono" title={g.address}>
        {shortAddress(g.address)}
      </td>
      <td colSpan={5}>{t("components.coins.count", { count: g.coins.length })}</td>
    </tr>
  );
}

/** A phone's header over one address's coins: its own checkbox, the address and the total. */
function GroupHeader({ g, shown, selected, detail }: { g: CoinGroup; shown: Display; selected: ReadonlySet<string>; detail: CoinTableDetail }) {
  const t = useT();
  return (
    <div className="coin-group-header" data-testid={`coin-group-${g.address}`}>
      <span className="data-list-lead">
        <GroupCheck g={g} selected={selected} detail={detail} />
      </span>
      <span className="coin-group-name">
        {g.label} <bdi className="mono">{shortAddress(g.address)}</bdi>
      </span>
      <span className="coin-group-total">
        <AmountText className="coin-amount-exact" text={shown.full(g.total)} unitName={shown.name} glyph={drawsGlyph(shown.name)} /> · {t("components.coins.count", { count: g.coins.length })}
      </span>
    </div>
  );
}

export function CoinTable({ coins, shown, selected, onToggle, sort, detail, why = notSelectable }: Props) {
  const t = useT();
  const unit = shown.name;
  const amount = (u: Utxo) => <bdi dir="ltr">{shown.exact(u.amount)}</bdi>;
  // Coin control is where the exact figure is the point: every coin on a phone shows all its
  // decimals and the unit, each figure ending where the longest one ends, so their decimal points line up.
  const compact = useCompact();
  const longest = useMemo(() => (compact ? longestFigure(coins, shown.full) : 0), [compact, coins, shown]);
  const figure = useMemo(() => ({ "--coin-figure": `${longest}ch` }) as CSSProperties, [longest]);
  const figures = useId();
  useCrampedRows(figures, compact, `${shown.name} ${longest} ${coins.length}`);
  const phoneAmount = (u: Utxo) => (
    <span className="coin-figure" data-figures={figures} style={figure}>
      <AmountText className="coin-amount-exact" text={shown.full(u.amount)} unitName={shown.name} glyph={drawsGlyph(shown.name)} />
    </span>
  );
  const heldText = (u: Utxo) => (why(u) !== notSelectable(u) ? undefined : u.pendingUnproven ? t("components.coins.pendingUnproven.text") : u.receivedUnconfirmed && why(u) === null ? t("components.coins.notLocked.text") : undefined);
  const check: DataColumn<Utxo> = {
    id: "select",
    header: t("components.coins.select"),
    headerHidden: true,
    cell: (u) => <CoinCheck u={u} shown={shown} selected={selected} onToggle={onToggle} why={why} />,
    phone: "lead",
  };
  const conf: DataColumn<Utxo> = { id: "confirmations", header: t("tools.coins.columns.confirmations"), numeric: true, cell: (u) => u.confirmations, sortable: true };
  const statusColumn: DataColumn<Utxo> = { id: "status", header: t("components.coins.status"), cell: (u) => coinStatus(u, why), cellProps: (u) => ({ title: heldText(u) }), phone: "subtitle" };
  const columns: DataColumn<Utxo>[] = detail
    ? [
        check,
        { id: "amount", header: `${columnTitle("amount")} (${unit})`, label: columnTitle("amount"), numeric: true, cell: amount, phoneCell: phoneAmount, phone: "title", sortable: true },
        // A change coin whose status already says "Change" does not say it twice; a locked, reserved
        // or unspendable change coin keeps its "(change)" beside that status.
        { id: "label", header: columnTitle("label"), cell: coinLabel, phoneCell: (u) => (coinStatus(u) === tNow("components.coins.change") ? "" : coinLabel(u)), phone: "subtitle", sortable: true },
        { id: "address", header: columnTitle("address"), className: "mono", cellProps: (u) => ({ title: u.address }), cell: (u) => shortAddress(u.address), sortable: true },
        { id: "rounds", header: columnTitle("rounds"), numeric: true, cell: (u) => u.coinjoinRounds ?? "—", sortable: true },
        { id: "date", header: columnTitle("date"), cell: coinDate, phoneCell: coinPhoneDate, phone: "trailingSub", sortable: true },
        conf,
        statusColumn,
        { id: "actions", header: t("tools.coins.columns.actions"), headerHidden: true, className: "coin-actions", cell: (u) => detail.actions(u), phone: "none" },
      ]
    : [
        check,
        { id: "amount", header: t("components.coins.amount", { unit }), label: t("tools.coins.columns.amount"), numeric: true, cell: amount, phoneCell: phoneAmount, phone: "title", sortable: true },
        {
          id: "party",
          header: t("components.coins.party"),
          className: (u) => (u.label ? undefined : "verbatim"),
          cellProps: (u) => ({ title: u.address }),
          cell: (u) => u.label || shortAddress(u.address),
          phone: "subtitle",
          sortable: true,
        },
        { ...conf, sortable: true },
        // On a phone the status ("Not locked yet") has the row's right side to itself: never cut off by the address.
        { ...statusColumn, phone: "trailingSub", sortable: true },
      ];
  const tableSort = detail ? { ...detail.sort, onSort: (column: CoinSortColumn) => detail.onSort(column as CoinColumn) } : sort;
  return (
    <DataList
      testId="coin-table"
      className={detail ? "coin-table coin-table-detail" : "coin-table"}
      caption={t("components.coins.caption")}
      rows={coins}
      columns={columns}
      rowKey={(u) => outpointKey(u.outpoint)}
      rowTestId={(u) => `coin-${u.outpoint.txid.slice(0, 8)}-${u.outpoint.vout}`}
      rowProps={detail?.groups ? () => ({ className: "coin-child" }) : undefined}
      detailTitle={(u) => (
        <>
          {amount(u)} {unit}
        </>
      )}
      detailActions={detail && ((u) => <div className="coin-actions">{detail.actions(u)}</div>)}
      sort={tableSort && { column: tableSort.column, ascending: tableSort.ascending, onSort: (c) => tableSort.onSort(c as CoinSortColumn), testIdPrefix: "coin-sort-" }}
      groups={detail?.groups?.map((g) => ({
        key: g.address,
        row: <GroupRow key={g.address} g={g} shown={shown} selected={selected} detail={detail} />,
        header: <GroupHeader g={g} shown={shown} selected={selected} detail={detail} />,
        rows: g.coins,
      }))}
    />
  );
}

/** dash-qt's coin control summary; estimates carry "≈". `unseen`: its room is kept, empty, until there is one to show. */
export function CoinSummary({ summary: s, shown, unseen = false }: { summary: CoinSelectionSummary; shown: Display; unseen?: boolean }) {
  const t = useT();
  const amount = (duffs: number) => <AmountText text={shown.exact(duffs)} unitName={shown.name} glyph={false} />;
  return (
    <dl className="coin-summary" data-testid="coin-summary" data-unseen={unseen || undefined} aria-live="polite">
      <div>
        <dt>{t("components.coins.quantity")}</dt>
        <dd>{s.quantity}</dd>
      </div>
      <div>
        <dt>{t("tools.coins.columns.amount")}</dt>
        <dd>{amount(s.amount)}</dd>
      </div>
      <div>
        <dt>{t("components.coins.fee")}</dt>
        <dd>≈ {amount(s.fee)}</dd>
      </div>
      <div>
        <dt>{t("components.coins.afterFee")}</dt>
        <dd>≈ {amount(s.afterFee)}</dd>
      </div>
      <div>
        <dt>{t("components.coins.bytes")}</dt>
        <dd>≈ {s.bytes}</dd>
      </div>
      <div>
        <dt>{t("components.coins.summaryChange")}</dt>
        <dd>≈ {amount(s.change)}</dd>
      </div>
    </dl>
  );
}
