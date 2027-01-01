import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { RefObject } from "react";

/** A Cancel that is over at once says nothing. */
export const CANCEL_WAITS_MS = 1_000;

/** Whether a Cancel has waited for another payment long enough to say so in place of the text in `ref`, which keeps the
 * height it had: the buttons below it stay where they are. */
export function useCancelWaits<E extends HTMLElement>(waiting: boolean): { says: boolean; ref: RefObject<E | null>; minHeight: number | undefined } {
  const [says, setSays] = useState(false);
  const ref = useRef<E | null>(null);
  const height = useRef<number | undefined>(undefined);
  useLayoutEffect(() => {
    if (!says) height.current = ref.current?.getBoundingClientRect().height;
  });
  useEffect(() => {
    if (!waiting) return setSays(false);
    const later = setTimeout(() => setSays(true), CANCEL_WAITS_MS);
    return () => clearTimeout(later);
  }, [waiting]);
  return { says: waiting && says, ref, minHeight: waiting && says ? height.current : undefined };
}
