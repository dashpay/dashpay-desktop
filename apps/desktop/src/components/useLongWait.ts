import { useEffect, useState } from "react";

/** Whether `waits` has been so for longer than `ms`. */
export function useLongWait(waits: boolean, ms: number): boolean {
  const [long, setLong] = useState(false);
  useEffect(() => {
    if (!waits) return setLong(false);
    const timer = setTimeout(() => setLong(true), ms);
    return () => clearTimeout(timer);
  }, [waits, ms]);
  return waits && long;
}
