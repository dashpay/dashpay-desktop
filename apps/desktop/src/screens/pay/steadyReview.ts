// The form works a payment out again each time the wallet has news: a sync pass ended, a payment settled. Review would
// be off for that moment, and a press that ends in it makes no click at all.

import { useRef } from "react";

import { QUIET_LOOK_MS } from "./EarlierPayment";
import { useLongWait } from "./shieldedComes";

/** How long a press on Review waits (ms) for what the form still has to know. */
export const PRESS_WAITS_MS = 15_000;

interface Said {
  ready: boolean;
  problem: string | null;
  incomplete: boolean;
  fee: number | null;
  total: number | null;
}

/** What the form says of the payment `of` (`now`). While it is worked out `again` it goes on as it was, for a moment: then
 * it says that it checks. `holds`: whether nothing else stands in the way. */
export function useSteady(now: Said, of: string, holds: boolean): Pick<Said, "ready" | "fee" | "total"> & { again: boolean; /** It takes longer than that. */ checks: boolean } {
  const last = useRef<{ of: string; fee: number | null; total: number | null } | null>(null);
  if (now.ready) last.current = { of, fee: now.fee, total: now.total };
  else if (now.problem !== null || !holds) last.current = null;
  const was = !now.ready && !now.incomplete && last.current?.of === of ? last.current : null;
  const long = useLongWait(was !== null, QUIET_LOOK_MS);
  const again = was !== null && !long;
  if (again) return { ready: true, fee: was.fee, total: was.total, again, checks: false };
  // What it cost before isn't shown as what it costs: the line says that it is checked.
  const checks = was !== null;
  return checks ? { ready: false, fee: null, total: null, again, checks } : { ready: now.ready, fee: now.fee, total: now.total, again, checks };
}
