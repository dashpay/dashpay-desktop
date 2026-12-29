// Fields for a recovery phrase or a key are emptied when the app locks: a field given this ref is emptied as it
// leaves the page, whatever takes it away. A page that is only hidden (KeptPage) shows it again as it was, from the
// text its own state holds.

import { useCallback, useLayoutEffect, useRef, type RefCallback, type RefObject } from "react";
import { subscribeWalletGate, walletGateClosed } from "../api/lockGate";

type Field = HTMLInputElement | HTMLTextAreaElement;
type Cursor = Pick<Field, "selectionStart" | "selectionEnd" | "selectionDirection">;
/** How a field stood as it was emptied, without its text. */
interface Left {
  field: WeakRef<Field>;
  cursor: Cursor;
  scroll: number;
  markup: boolean;
}

const cursorOf = ({ selectionStart, selectionEnd, selectionDirection }: Field): Cursor => ({ selectionStart, selectionEnd, selectionDirection });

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

/** Puts `cursor` back as the person enters `field`, unless its text changed since or Tab selected it all. Not before: on some systems setting it
 * takes the focus, and a phone's keyboard comes with that. Returns what drops it, with the cursor if it still waits. */
function cursorOnEntry(field: Field, cursor: Cursor, scroll: () => number): () => Cursor | null {
  const { length } = field.value;
  let waits = true;
  const enter = () => {
    waits = false;
    const all = field.selectionStart === 0 && field.selectionEnd === length;
    if (field.value.length !== length || all) return;
    field.setSelectionRange(cursor.selectionStart, cursor.selectionEnd, cursor.selectionDirection ?? undefined);
    // Entering it scrolled to where its cursor was, the end of the text.
    field.scrollTop = scroll();
  };
  field.addEventListener("focus", enter, { once: true });
  return () => {
    field.removeEventListener("focus", enter);
    return waits && field.value.length === length ? cursor : null;
  };
}

/** The ref of a field that shows `value` (none: it holds its own text). `also` is a ref the view itself uses. */
export function useEmptied<E extends Field>(value?: string, also?: RefObject<E | null>): RefCallback<E> {
  const held = useRef<{ field: E | null; left: Left | null; scroll: number; cursor: (() => Cursor | null) | null }>({ field: null, left: null, scroll: 0, cursor: null });
  // A hidden page's layout effects run again as it shows, after its refs and before it is drawn.
  useLayoutEffect(() => {
    const { field, left } = held.current;
    if (!field || !left) return;
    held.current.left = null;
    if (!value) return;
    if (left.markup) field.defaultValue = value;
    field.value = value;
    if (left.cursor.selectionStart !== null) held.current.cursor = cursorOnEntry(field, left.cursor, () => held.current.scroll);
    field.scrollTop = left.scroll;
  });
  return useCallback(
    (field: E | null) => {
      if (!field) return;
      watchLock();
      const known = new WeakRef<Field>(field);
      for (const ref of away) {
        const other = ref.deref();
        if (!other || other === field) away.delete(ref);
      }
      held.current.field = field;
      // Another element than the one emptied: it was drawn with its text.
      if (held.current.left?.field.deref() !== field) Object.assign(held.current, { left: null, scroll: 0 });
      if (also) also.current = field;
      // A field already out of the document says 0.
      const scrolled = () => void (held.current.scroll = field.scrollTop);
      field.addEventListener("scroll", scrolled, { passive: true });
      return () => {
        field.removeEventListener("scroll", scrolled);
        const cursor = held.current.cursor?.() ?? cursorOf(field);
        const { scroll } = held.current;
        Object.assign(held.current, { field: null, cursor: null, left: { field: known, cursor, scroll, markup: field.defaultValue !== "" } });
        if (also) also.current = null;
        const entered = field.ownerDocument.activeElement === field;
        empty(field);
        // Emptying puts a caret in it, and one in nodes that go aborts WebKitGTK's web process (components/sheet.tsx).
        if (entered) field.ownerDocument.getSelection()?.removeAllRanges();
        away.add(known);
      };
    },
    [also],
  );
}
