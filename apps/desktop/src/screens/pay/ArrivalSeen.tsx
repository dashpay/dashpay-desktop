import { useEffect, useRef } from "react";
import { isAppError } from "../../api/backend";
import { SHIELDED_CODES } from "../../api/pending";
import { useBackend } from "../../api/queries";
import { isShellCovered } from "../../app/returnCover";
import { exposedNow } from "../../components/exposed";

/** The payment that the refusal `error` says arrived after all. */
export const arrivedAfterAll = (error: unknown): string | null => (isAppError(error) && error.code === SHIELDED_CODES.earlierArrived && error.data?.kind === "txid" ? error.data.txid : null);

const MODIFIERS = ["Shift", "Control", "Alt", "AltGraph", "Meta"];

/** Within the text that says so: once the user goes on with it before them, the engine needn't say again that the
 * earlier payment `txid` arrived. On screen alone is not enough: they may be elsewhere. A press or a key while the page
 * is hidden, or under a dialog, a lock or a phone's return cover, is not meant for it. */
export function ArrivalSeen({ walletId, txid }: { walletId: string; txid: string | null }) {
  const b = useBackend();
  const mark = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (txid === null) return;
    // Once more in the next frame: a sheet has put its place back by then, after an approval.
    const show = () => mark.current?.closest('[role="alert"], [role="status"]')?.scrollIntoView({ block: "nearest" });
    show();
    const frame = requestAnimationFrame(show);
    const goesOn = new AbortController();
    const went = (event: Event) => {
      // A modifier alone may be the way to another window. A click of its own comes from assistive technology; the
      // others follow a press or a key, which counted.
      if (event instanceof KeyboardEvent ? event.repeat || MODIFIERS.includes(event.key) : event.type === "click" && (event as MouseEvent).detail > 0) return;
      if (!exposedNow(mark.current) || document.visibilityState !== "visible" || isShellCovered()) return;
      goesOn.abort();
      void b.answerEarlierPayment(walletId, txid, true).catch(() => undefined);
    };
    for (const type of ["pointerdown", "keydown", "click"]) window.addEventListener(type, went, { capture: true, signal: goesOn.signal });
    return () => {
      cancelAnimationFrame(frame);
      goesOn.abort();
    };
  }, [b, walletId, txid]);
  return <span ref={mark} hidden />;
}
