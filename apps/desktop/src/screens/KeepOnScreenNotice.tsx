import { useLayoutEffect, useRef, useState } from "react";
import { useKeepOnScreen } from "../api/queries";
import { useCompact } from "../app/layout";
import { markRemoved } from "../components/leavingRows";
import { useT } from "../i18n";
import { LeavingNotices, NoticeRow, offerWaits } from "./HomeNotice";

const LIST = "home-keep-on-screen";
const ROW = "keep-on-screen";
const ROWS = [ROW];
const OPEN_MS = 200;

/** Opens the room of a notice that has just come, instead of History jumping by it: History starts where it stood
 * without the notice (the join offer, which gives way to it, may have been there) and moves down as the notice fades in. */
function openRoom(notice: HTMLElement) {
  const tray = notice.parentElement;
  const history = notice.closest(".page-overview")?.querySelector('[data-testid="history-header"]');
  if (!tray || !history || typeof notice.animate !== "function" || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const next = notice.nextSibling;
  const withIt = history.getBoundingClientRect().top;
  tray.removeChild(notice);
  const without = history.getBoundingClientRect().top;
  tray.insertBefore(notice, next);
  const timing = { duration: OPEN_MS, easing: "cubic-bezier(0.2, 0, 0, 1)" };
  notice.animate([{ opacity: 0 }, { opacity: 1 }], timing);
  (notice.nextElementSibling ? notice : tray).animate([{ marginBlockEnd: `${without - withIt}px` }, { marginBlockEnd: "0px" }], timing);
}

/** While a long catch-up runs on a phone or a tablet: it goes on only while the app is on the screen. */
export function KeepOnScreenNotice() {
  const t = useT();
  const compact = useCompact();
  const on = useKeepOnScreen();
  const [shown, setShown] = useState(on);
  const cameLater = useRef(false);
  useLayoutEffect(() => {
    if (on === shown) return;
    if (on) cameLater.current = true;
    else markRemoved(LIST, ROW);
    setShown(on);
  }, [on, shown]);
  useLayoutEffect(() => {
    if (!shown || !cameLater.current || !compact) return;
    const notice = document.querySelector<HTMLElement>(`[data-testid="${ROW}"]`);
    if (notice) openRoom(notice);
  }, [shown]);
  const title = t("home.keepOnScreen.title");
  const text = t("home.keepOnScreen.text");
  if (compact)
    return (
      <LeavingNotices list={LIST} rows={shown ? ROWS : []} keyOf={(row) => row} when={() => !offerWaits()}>
        {(_, leave) => <NoticeRow leave={leave} testId={ROW} icon="sync" tone="accent" title={title} caption={text} captionWraps />}
      </LeavingNotices>
    );
  if (!shown) return null;
  return (
    <section className="protocol-advisory-banner card-l1" data-testid={ROW}>
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 9v5M10 6v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <p className="protocol-advisory-text">{title}</p>
        <p className="protocol-advisory-text mg-muted">{text}</p>
      </div>
    </section>
  );
}
