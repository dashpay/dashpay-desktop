// Fields for a recovery phrase or a key are emptied when the app locks: a field given this ref is emptied as it
// leaves the page, whatever takes it away. A page that is only hidden (KeptPage) shows it again as it was, from the
// text its own state holds.

import { useCallback, useLayoutEffect, useRef, type RefCallback, type RefObject } from "react";
import { subscribeWalletGate, walletGateClosed } from "../api/lockGate";

type Field = HTMLInputElement | HTMLTextAreaElement;
/** How a field stood as it was emptied, without its text. */
type Left = Pick<Field, "selectionStart" | "selectionEnd" | "selectionDirection"> & { markup: boolean };

const empty = (field: Field) => {
  field.value = "";
  field.defaultValue = "";
};

/** Fields off the page: the lock empties those of hidden pages too. */
const away = new Set<WeakRef<Field>>();
let watching = false;
function watchLock() {
  if (watching) return;
  watching = true;
  subscribeWalletGate(() => {
    if (!walletGateClosed()) return;
    setTimeout(() => {
      for (const ref of away) {
        const field = ref.deref();
        if (field) empty(field);
      }
      away.clear();
    });
  });
}

/** The ref of a field that shows `value` (none: it holds its own text). `also` is a ref the view itself uses. */
export function useEmptied<E extends Field>(value?: string, also?: RefObject<E | null>): RefCallback<E> {
  const held = useRef<{ field: E | null; left: Left | null; scroll: number }>({ field: null, left: null, scroll: 0 });
  // A hidden page's layout effects run again as it shows, after its refs and before it is drawn.
  useLayoutEffect(() => {
    const { field, left, scroll } = held.current;
    if (!field || !left) return;
    held.current.left = null;
    if (value === undefined) return;
    if (left.markup) field.defaultValue = value;
    field.value = value;
    if (left.selectionStart !== null) field.setSelectionRange(left.selectionStart, left.selectionEnd, left.selectionDirection ?? undefined);
    field.scrollTop = scroll;
  });
  return useCallback(
    (field: E | null) => {
      if (!field) return;
      watchLock();
      const known = new WeakRef<Field>(field);
      for (const ref of away) if (ref.deref() === field) away.delete(ref);
      held.current.field = field;
      if (also) also.current = field;
      // A field already out of the document says 0.
      const scrolled = () => void (held.current.scroll = field.scrollTop);
      field.addEventListener("scroll", scrolled, { passive: true });
      return () => {
        field.removeEventListener("scroll", scrolled);
        const { selectionStart, selectionEnd, selectionDirection } = field;
        held.current.field = null;
        held.current.left = { selectionStart, selectionEnd, selectionDirection, markup: field.defaultValue !== "" };
        if (also) also.current = null;
        empty(field);
        away.add(known);
      };
    },
    [also],
  );
}
