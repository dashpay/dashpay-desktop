// What a price is worth at the market, at the wallet's own DASH price (rates.ts), and a line that warns
// once a payment is more than 5% over what it buys.

import type { ReactNode } from "react";
import { useRateCurrencies, useRates } from "./rates";

const MAX_AGE_MS = 30 * 60_000;

/** The wallet's price of a DASH in `currency`; `null` with prices off, or older than 30 minutes. */
export function useMarketPrice(currency: string): string | null {
  const on = useRates().data?.settings.enabled === true;
  const rate = useRateCurrencies(on).data?.find((r) => r.code === currency);
  if (!on || !rate) return null;
  const age = Date.now() - rate.rateAt * 1000;
  return age >= 0 && age <= MAX_AGE_MS ? rate.price : null;
}

/** Paying `paid` for `worth` (one unit for both) is more than 5% over it. */
export const overpays = (paid: bigint, worth: bigint) => paid * 100n > worth * 105n;

export function ValueNote({ over, testId, children }: { over: boolean; testId?: string; children: ReactNode }) {
  return <p className={over ? "fee-warning" : "field-hint"} role={over ? "alert" : undefined} data-testid={testId}>{children}</p>;
}
