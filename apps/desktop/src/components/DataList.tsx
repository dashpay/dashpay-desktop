// DataList: one table, two shapes. In a window it is the data table it always was (`data-table`,
// a caption, a header row, one row per item). In the compact layout the same columns become tappable
// list rows: each column says where it goes in a row (`phone`), and a row press opens the columns the
// row has no room for in a sheet. Sorting moves from the header cells into a sheet of its own. No
// table scrolls sideways on a phone.
//
//   <DataList
//     testId="peers-table" caption={…} className="peers-table"
//     rows={peers} rowKey={(p) => p.address}
//     columns={[
//       { id: "address", header: "Address", cell: (p) => p.address, phone: "title" },
//       { id: "ping", header: "Ping", cell: (p) => p.ping, numeric: true, phone: "trailing" },
//       { id: "sent", header: "Sent", cell: (p) => p.sent, numeric: true },   // in the row's sheet
//     ]}
//   />

import { useState, type HTMLAttributes, type ReactNode } from "react";
import { useCompact } from "../app/layout";
import { useT } from "../i18n";
import { DetailRow } from "./detail";
import { Leaving, useLeavingRows, type LeavingProps } from "./leavingRows";
import { Sheet } from "./sheet";

/** Where a column shows in a phone row. `detail` (the default) is in the row's sheet only. */
export type PhoneSlot = "lead" | "title" | "subtitle" | "trailing" | "trailingSub" | "detail" | "none";

export interface DataColumn<R> {
  id: string;
  /** The header cell's content in a window. */
  header: ReactNode;
  /** The column's name as plain text: the row sheet's labels and the sort sheet's options. Defaults to
   * `header` when that is a string. */
  label?: string;
  /** The header cell is for assistive tech only (a checkbox or actions column). */
  headerHidden?: boolean;
  cell: (row: R) => ReactNode;
  /** A different rendering for the phone row (plain text where the window has a button, a shortened
   * id); the row's sheet shows `cell`. */
  phoneCell?: (row: R) => ReactNode;
  numeric?: boolean;
  /** The body cell's class, besides `num`. */
  className?: string | ((row: R) => string | undefined);
  /** The body cell's other attributes (a `title`, a test id). */
  cellProps?: (row: R) => HTMLAttributes<HTMLTableCellElement> & { "data-testid"?: string };
  phone?: PhoneSlot;
  /** Header and sort sheet can sort by it (needs `sort` on the list). */
  sortable?: boolean;
}

export interface DataListSort {
  column: string;
  ascending: boolean;
  onSort: (column: string) => void;
  /** Each sortable header button's test id is `${testIdPrefix}${column}`. */
  testIdPrefix?: string;
}

/** Rows in groups: a window draws `row` (a full `<tr>`) above each group's rows, a phone `header`. */
export interface DataListGroup<R> {
  key: string;
  row: ReactNode;
  header: ReactNode;
  rows: readonly R[];
}

export interface DataListProps<R> {
  rows: readonly R[];
  columns: DataColumn<R>[];
  rowKey: (row: R) => string;
  /** The table's caption (read by assistive tech only) and the phone list's name. */
  caption: string;
  testId: string;
  /** The table's classes besides `data-table`. */
  className?: string;
  rowTestId?: (row: R) => string;
  /** Each window row's other attributes (a class, a double-click). */
  rowProps?: (row: R) => HTMLAttributes<HTMLTableRowElement> & Record<`data-${string}`, string | undefined>;
  /** What a phone row press does; without it, a row with `detail` columns opens them in a sheet. */
  onOpen?: (row: R) => void;
  /** The row sheet's title; defaults to the `title` column's cell. */
  detailTitle?: (row: R) => ReactNode;
  /** Buttons at the foot of the row sheet; `close` closes it. */
  detailActions?: (row: R, close: () => void) => ReactNode;
  sort?: DataListSort;
  groups?: readonly DataListGroup<R>[];
  /** On a phone, the list a row the user removed is marked in: it collapses out (components/leavingRows.tsx). */
  removed?: string;
}

const textOf = (c: Pick<DataColumn<unknown>, "id" | "header" | "label">) => c.label ?? (typeof c.header === "string" ? c.header : c.id);

export function DataList<R>(props: DataListProps<R>) {
  return useCompact() ? <PhoneList {...props} /> : <DataTable {...props} />;
}

function DataTable<R>({ rows, columns, rowKey, caption, testId, className, rowTestId, rowProps, sort, groups }: DataListProps<R>) {
  const row = (r: R) => (
    <tr key={rowKey(r)} data-testid={rowTestId?.(r)} {...rowProps?.(r)}>
      {columns.map((c) => {
        const extra = typeof c.className === "function" ? c.className(r) : c.className;
        const cls = [c.numeric && "num", extra].filter(Boolean).join(" ") || undefined;
        return (
          <td key={c.id} className={cls} {...c.cellProps?.(r)}>
            {c.cell(r)}
          </td>
        );
      })}
    </tr>
  );
  return (
    <table className={className ? `data-table ${className}` : "data-table"} data-testid={testId}>
      <caption className="sr-only">{caption}</caption>
      <thead>
        <tr>
          {columns.map((c) => {
            const current = sort?.column === c.id;
            return (
              <th key={c.id} scope="col" className={c.numeric ? "num" : undefined} aria-sort={sort && c.sortable && current ? (sort.ascending ? "ascending" : "descending") : undefined}>
                {c.headerHidden ? (
                  <span className="sr-only">{c.header}</span>
                ) : sort && c.sortable ? (
                  <button type="button" className="sort-header" data-testid={sort.testIdPrefix && `${sort.testIdPrefix}${c.id}`} onClick={() => sort.onSort(c.id)}>
                    {c.header}
                    {current && <span aria-hidden="true">{sort.ascending ? " ▲" : " ▼"}</span>}
                  </button>
                ) : (
                  c.header
                )}
              </th>
            );
          })}
        </tr>
      </thead>
      <tbody>{groups ? groups.flatMap((g) => [g.row, ...g.rows.map(row)]) : rows.map(row)}</tbody>
    </table>
  );
}

function PhoneList<R>({ rows, columns, rowKey, caption, testId, className, rowTestId, onOpen, detailTitle, detailActions, sort, groups, removed }: DataListProps<R>) {
  const t = useT();
  const leaving = useLeavingRows(removed ?? "", removed ? rows : [], rowKey);
  const [open, setOpen] = useState<string | null>(null);
  const [sorting, setSorting] = useState(false);
  const all = groups ? groups.flatMap((g) => g.rows) : rows;
  const openRow = open === null ? undefined : all.find((r) => rowKey(r) === open);
  const slot = (s: PhoneSlot) => columns.filter((c) => (c.phone ?? "detail") === s);
  const lead = slot("lead");
  const titles = slot("title");
  const subtitles = slot("subtitle");
  const trailing = slot("trailing");
  const trailingSub = slot("trailingSub");
  const show = (c: DataColumn<R>, r: R) => (c.phoneCell ?? c.cell)(r);
  // The title columns head the sheet unless it has a title of its own.
  const inSheet = columns.filter((c) => c.phone !== "lead" && c.phone !== "none" && !c.headerHidden && (detailTitle !== undefined || c.phone !== "title"));
  const opens = onOpen !== undefined || slot("detail").length > 0 || detailActions !== undefined;
  const sortable = sort ? columns.filter((c) => c.sortable) : [];
  const current = sortable.find((c) => c.id === sort?.column);
  /** Several columns in one line, " · " between those with something to show. */
  const joined = (cs: DataColumn<R>[], r: R) =>
    cs
      .map((c) => ({ id: c.id, node: show(c, r) }))
      .filter((x) => x.node !== null && x.node !== undefined && x.node !== "" && x.node !== false)
      .map((x, i) => (
        <span key={x.id}>
          {i > 0 && " · "}
          {x.node}
        </span>
      ));
  const title = (r: R) => detailTitle?.(r) ?? titles.map((c) => <span key={c.id}>{show(c, r)}</span>);

  const item = (r: R, leave?: LeavingProps) => {
    const key = rowKey(r);
    const body = (
      <>
        <span className="data-list-text">
          {titles.map((c) => (
            <span key={c.id} className="data-list-title">
              {show(c, r)}
            </span>
          ))}
          {subtitles.length > 0 && <span className="data-list-subtitle">{joined(subtitles, r)}</span>}
        </span>
        {(trailing.length > 0 || trailingSub.length > 0) && (
          <span className="data-list-trailing">
            {trailing.map((c) => (
              <span key={c.id} className={c.numeric ? "data-list-value num" : "data-list-value"}>
                {show(c, r)}
              </span>
            ))}
            {trailingSub.length > 0 && <span className="data-list-subtitle">{joined(trailingSub, r)}</span>}
          </span>
        )}
      </>
    );
    return (
      <li key={key} className="data-list-row" data-testid={rowTestId?.(r)} {...leave}>
        {lead.map((c) => (
          <span key={c.id} className="data-list-lead">
            {show(c, r)}
          </span>
        ))}
        {opens ? (
          <button type="button" className="data-list-main" onClick={() => (onOpen ? onOpen(r) : setOpen(key))}>
            {body}
            <svg viewBox="0 0 20 20" aria-hidden="true" className="data-list-chevron">
              <path d="m7.5 4.5 5.5 5.5-5.5 5.5" />
            </svg>
          </button>
        ) : (
          <span className="data-list-main">{body}</span>
        )}
      </li>
    );
  };

  return (
    <div className={className ? `data-list ${className}` : "data-list"}>
      {sort && current && (
        <button type="button" className="data-list-sort" data-testid={`${testId}-sort`} onClick={() => setSorting(true)}>
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M6 4v12m0 0-3-3m3 3 3-3M14 16V4m0 0-3 3m3-3 3 3" />
          </svg>
          {t("components.dataList.sortedBy", { column: textOf(current) })}
          <span aria-hidden="true">{sort.ascending ? "↑" : "↓"}</span>
        </button>
      )}
      <ul className="data-list-group" role="list" aria-label={caption} data-testid={testId}>
        {groups
          ? groups.map((g) => (
              <li key={g.key} className="data-list-section">
                <div className="data-list-section-header">{g.header}</div>
                <ul className="data-list-group" role="list">
                  {g.rows.map((r) => item(r))}
                </ul>
              </li>
            ))
          : removed
            ? leaving.shown.map(({ row, key, leaving: going }) => (
                <Leaving key={key} leaving={going} onGone={() => leaving.done(key)}>
                  {(leave) => item(row, leave)}
                </Leaving>
              ))
            : rows.map((r) => item(r))}
      </ul>
      {openRow !== undefined && (
        <Sheet title={title(openRow)} width="medium" testId={`${testId}-detail`} onClose={() => setOpen(null)}>
          <dl className="detail-list data-list-detail">
            {inSheet.map((c) => (
              <DetailRow key={c.id} label={textOf(c)}>
                {c.cell(openRow)}
              </DetailRow>
            ))}
          </dl>
          {detailActions && <div className="data-list-detail-actions">{detailActions(openRow, () => setOpen(null))}</div>}
        </Sheet>
      )}
      {sorting && sort && (
        <Sheet title={t("components.dataList.sortTitle")} width="small" testId={`${testId}-sort-sheet`} onClose={() => setSorting(false)}>
          <div className="data-list-sort-options" role="radiogroup" aria-label={t("components.dataList.sortTitle")}>
            {sortable.map((c) => {
              const on = c.id === sort.column;
              return (
                <button
                  key={c.id}
                  type="button"
                  role="radio"
                  aria-checked={on}
                  className="data-list-sort-option"
                  data-testid={sort.testIdPrefix && `${sort.testIdPrefix}${c.id}`}
                  onClick={() => sort.onSort(c.id)}
                >
                  <span>{textOf(c)}</span>
                  {on && <span className="data-list-sort-dir">{sort.ascending ? t("components.dataList.ascending") : t("components.dataList.descending")}</span>}
                </button>
              );
            })}
          </div>
          <p className="field-hint">{t("components.dataList.sortHint")}</p>
        </Sheet>
      )}
    </div>
  );
}
