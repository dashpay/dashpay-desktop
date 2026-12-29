// Whether the user left the app: the one seam a phone's Auto-Lock reads. A phone's shell sends
// `presence` (iOS from its plugin: away, covered by a system prompt, front again; Android from the
// window's Suspended/Resumed), keeps Auto-Lock's clock and locks the vault itself before it says
// `front` (dw-app shell/mobile.rs): from its first such event the renderer keeps none. Without a
// shell (a browser) leaving is the page hidden; a surface of our own that the OS draws over the
// app (the share sheet, the scanner, a photo or file picker) is not leaving, even where it hides
// the page.

import type { ShellEvent } from "../api/generated/types";

type Page = Pick<Document, "addEventListener" | "removeEventListener" | "visibilityState">;
type ShellEvents = (listener: (event: ShellEvent) => void) => Promise<() => void>;

let open = 0;
let untilReturn = false;

/** Runs `show`, a surface of ours the OS draws over the app; hiding the page meanwhile is not leaving. */
export async function overOwnSurface<T>(show: () => Promise<T>): Promise<T> {
  open++;
  try {
    return await show();
  } finally {
    open--;
  }
}

/** A surface of ours with no end to wait on (a file input's picker): hiding the page is not
 * leaving until the app is back in front, or the user touches it again. */
export function ownSurfaceUntilReturn() {
  untilReturn = true;
}

const back = () => void (untilReturn = false);

/** `onLeave` when the user leaves the app, `onReturn` when they come back to it after one;
 * `onShellClock` once the shell says it keeps the clock (its first `presence`), after which
 * neither comes again. `shellKeepsClock`: a phone app's shell, which always keeps it: neither
 * comes at all, so no timer of the page's, frozen while the app was away, decides on its return. */
export function watchAppPresence(
  page: Page | null,
  target: EventTarget | null,
  handlers: { onLeave: () => void; onReturn: () => void; onShellClock: () => void },
  shellEvents?: ShellEvents,
  shellKeepsClock = false,
): () => void {
  let away = false;
  let shellClock = shellKeepsClock;
  const changed = () => {
    if (shellClock) {
      if (page?.visibilityState !== "hidden") untilReturn = false;
      return;
    }
    if (page?.visibilityState === "hidden") {
      if (away || open > 0 || untilReturn) return;
      away = true;
      handlers.onLeave();
      return;
    }
    untilReturn = false;
    if (!away) return;
    away = false;
    handlers.onReturn();
  };
  let disposed = false;
  const unlisten = shellEvents?.((event) => {
    if (disposed || event.kind !== "presence" || shellClock) return;
    shellClock = true;
    away = false;
    handlers.onShellClock();
  });
  page?.addEventListener("visibilitychange", changed);
  target?.addEventListener("pointerdown", back, { capture: true, passive: true });
  return () => {
    disposed = true;
    void unlisten?.then((f) => f(), () => undefined);
    page?.removeEventListener("visibilitychange", changed);
    target?.removeEventListener("pointerdown", back, { capture: true });
  };
}
