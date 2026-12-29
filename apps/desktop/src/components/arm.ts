// The arm of an action that confirms (QT-059): for a moment after it appears it takes no press, so a
// double tap, a double click or a held Enter that brought it up does not also press it. It looks
// ready all along: no number, no other label, no change of size.

import { useEffect, useState } from "react";

/** How long an action that confirms takes no press after it appears. */
export const ARM_MS = 600;

/** Whether the action has been there `ARM_MS`; again from the start when `key` changes (the same
 * button now confirms another step). Always true when `on` is false. */
export function useArmed(on = true, key: unknown = null): boolean {
  const [ready, setReady] = useState<{ key: unknown } | null>(null);
  useEffect(() => {
    if (!on) return;
    const id = window.setTimeout(() => setReady({ key }), ARM_MS);
    return () => window.clearTimeout(id);
  }, [on, key]);
  return !on || (ready !== null && Object.is(ready.key, key));
}
