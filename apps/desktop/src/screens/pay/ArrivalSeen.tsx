import { useEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { isAppError } from "../../api/backend";
import { SHIELDED_CODES } from "../../api/pending";
import { keys, useBackend } from "../../api/queries";
import { isShellCovered } from "../../app/returnCover";
import { exposedNow } from "../../components/exposed";
import { linesOnTop } from "../../components/onTop";

/** The payment that the refusal `error` says arrived after all. */
export const arrivedAfterAll = (error: unknown): string | null => (isAppError(error) && error.code === SHIELDED_CODES.earlierArrived && error.data?.kind === "txid" ? error.data.txid : null);

const MODIFIERS = ["Shift", "Control", "Alt", "AltGraph", "Meta"];

/** At the end of the text that says so, in its element: once the user goes on with it before them, the engine needn't
 * say again that the earlier payment `txid` arrived. On screen alone is not enough: they may be elsewhere. They saw it
 * once they pressed or typed with its first line in view, and with its last, at once or one after the other (a small
 * screen may not hold both). Not while anything lies over it, the page is hidden, or a phone's return cover is up. */
export function ArrivalSeen({ walletId, txid }: { walletId: string; txid: string | null }) {
  const b = useBackend();
  const client = useQueryClient();
  const mark = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (txid === null) return;
    // Once more in the next frame: a sheet has put its place back by then, after an approval.
    const text = mark.current?.parentElement;
    const show = () => text?.scrollIntoView({ block: "nearest" });
    show();
    const frame = requestAnimationFrame(show);
    const goesOn = new AbortController();
    const saw = { first: false, last: false };
    let told = false;
    const went = (event: Event) => {
      // A modifier alone may be the way to another window. A click of its own comes from assistive technology; the
      // others follow a press or a key, which counted.
      if (event instanceof KeyboardEvent ? event.repeat || MODIFIERS.includes(event.key) : event.type === "click" && (event as MouseEvent).detail > 0) return;
      if (!text || !exposedNow(text) || document.visibilityState !== "visible" || isShellCovered()) return;
      const now = linesOnTop(text);
      saw.first ||= now.first;
      saw.last ||= now.last;
      if (told || !saw.first || !saw.last) return;
      told = true;
      // Not kept, the next press says it again.
      void b.answerEarlierPayment(walletId, txid, true).then(() => {
        goesOn.abort();
        void client.invalidateQueries({ queryKey: keys.earlierPaymentsOf(walletId) });
      }, () => (told = false));
    };
    for (const type of ["pointerdown", "keydown", "click"]) window.addEventListener(type, went, { capture: true, signal: goesOn.signal });
    return () => {
      cancelAnimationFrame(frame);
      goesOn.abort();
    };
  }, [b, client, walletId, txid]);
  return <span ref={mark} hidden />;
}
