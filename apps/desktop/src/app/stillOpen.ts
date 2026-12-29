import { useEffect, useRef, type RefObject } from "react";

/** Whether the component is still mounted: a read it started finds `false` once it is left behind.
 * Set again on every mount, as StrictMode mounts twice in development. */
export function useStillOpen(): RefObject<boolean> {
  const open = useRef(true);
  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);
  return open;
}
