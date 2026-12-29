// A phone's balance sheet (B-07): Home shortens its figures, so the sheet a balance opens gives the
// total and every balance whole, each with its name, what its figure holds and its value in the
// currency.

import { Fragment } from "react";
import { AmountText } from "../components/basics";
import { FiatLine, type Fiat } from "../fiat/rates";
import type { Display } from "../format/display";
import type { Pool } from "../format/homeBalance";
import { useT } from "../i18n";

export interface ExactEntry {
  pool: Pool;
  title: string;
  /** The row's whole figure; `null` while it is not read (or the read failed, `failed`). */
  duffs: number | null;
  failed: boolean;
  facts: string[];
  current: boolean;
}

/** Where a phone's caption holds an amount: each one is wrapped in this mark, and drawn with the glyph. */
export const AMOUNT_MARK = "\u2063";

/** `f`, its amounts marked for `AmountWords` on a phone, so each carries its unit; a window's captions keep their plain figures. */
export const markAmounts = (phone: boolean, f: (duffs: number) => string) => (phone ? (duffs: number) => `${AMOUNT_MARK}${f(duffs)}${AMOUNT_MARK}` : f);

/** A caption with its marked amounts drawn as amounts, with the glyph. */
export function AmountWords({ text, unitName }: { text: string; unitName: string }) {
  if (!text.includes(AMOUNT_MARK)) return <>{text}</>;
  return (
    <>
      {text.split(AMOUNT_MARK).map((part, i) => (i % 2 === 1 ? <AmountText key={i} text={part} unitName={unitName} /> : <Fragment key={i}>{part}</Fragment>))}
    </>
  );
}

export function ExactBalances({ total, entries, shown, fiat, discreet }: { total: number; entries: ExactEntry[]; shown: Display; fiat: Fiat; discreet: boolean }) {
  const tr = useT();
  const amount = (duffs: number) => <AmountText text={discreet ? shown.masked() : shown.exact(duffs)} unitName={shown.name} />;
  return (
    <dl className="review-fee-sheet-parts exact-balances" data-testid="balance-info-exact">
      <div className="detail-row" data-testid="exact-total">
        <dt className="detail-label">{tr("home.poolInfo.total")}</dt>
        <dd className="detail-value">
          <span className="exact-amount">{amount(total)}</span>
          <FiatLine fiat={fiat} duffs={total} hidden={discreet} className="exact-fiat" testId="exact-total-fiat" />
        </dd>
      </div>
      {entries.map((entry) => (
        <div key={entry.pool} className="detail-row" data-testid={`exact-${entry.pool}`} aria-current={entry.current || undefined}>
          <dt className="detail-label">{entry.title}</dt>
          <dd className="detail-value">
            <span className="exact-amount">{entry.duffs === null ? (entry.failed ? "—" : "…") : amount(entry.duffs)}</span>
            {entry.duffs !== null && <FiatLine fiat={fiat} duffs={entry.duffs} hidden={discreet} className="exact-fiat" testId={`exact-${entry.pool}-fiat`} />}
            {entry.facts.map((fact) => (
              <span key={fact} className="exact-fact">
                <AmountWords text={fact} unitName={shown.name} />
              </span>
            ))}
          </dd>
        </div>
      ))}
    </dl>
  );
}
