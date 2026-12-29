import { overpays, useMarketPrice, ValueNote } from "../../fiat/market";
import { duffsToMinor, formatMinor } from "../../format/fiat";
import { useT } from "../../i18n";

/** What an order's DASH price is worth at the wallet's own rate, and a warning when that is over the
 * card's value. `worth`: that value in the currency's minor units, `null` when it is not known. */
export function CardMarketPrice({ duffs, worth, currency = "USD" }: { duffs: number; worth: bigint | null; currency?: string }) {
  const t = useT();
  const price = useMarketPrice(currency);
  const market = price === null ? null : duffsToMinor(duffs, price, currency);
  if (market === null) return null;
  const over = worth !== null && overpays(market, worth);
  return (
    <ValueNote over={over} testId="gift-market-price">
      {t(over ? "giftCards.overFaceValue" : "giftCards.marketPrice", { market: formatMinor(market, currency) })}
    </ValueNote>
  );
}
