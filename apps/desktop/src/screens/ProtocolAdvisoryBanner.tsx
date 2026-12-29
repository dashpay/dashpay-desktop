import { useState } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { useBackend, useProtocolCompatibility } from "../api/queries";
import { DashButton } from "../components/basics";
import { markRemoved } from "../components/leavingRows";
import { focusIsLost } from "../components/sheet";
import { LeavingNotices, offerWaits } from "./HomeNotice";
import { useT } from "../i18n";
import {
  dismissProtocolAdvisory,
  shouldShowProtocolAdvisory,
  useProtocolAdvisoryDismissed,
} from "../protocol/advisory";

function isVisibleIn(el: HTMLElement, bounds: Pick<DOMRect, "top" | "bottom" | "left" | "right">): boolean {
  const rect = el.getBoundingClientRect();
  if (rect.width === 0 && rect.height === 0) return false;
  return rect.bottom > bounds.top && rect.top < bounds.bottom && rect.right > bounds.left && rect.left < bounds.right;
}

export function focusHomeAfterDismiss(doc: Document = document) {
  if (!focusIsLost(null, doc)) return;
  const scroller = doc.querySelector<HTMLElement>('[data-testid="home-scroll"]');
  const bounds = scroller?.getBoundingClientRect() ?? { top: 0, left: 0, right: window.innerWidth, bottom: window.innerHeight };
  for (const selector of ['[data-testid="hero-amount"]', '[data-testid="shortcut-receive"]']) {
    const el = doc.querySelector<HTMLElement>(selector);
    if (el && el.tabIndex >= 0 && isVisibleIn(el, bounds)) {
      el.focus({ preventScroll: true });
      return;
    }
  }
  const notices = doc.querySelector<HTMLElement>('[data-testid="home-notices"]');
  // In a notice still there, not one that is leaving: that takes no focus.
  const nextNotice = notices?.querySelector<HTMLElement>(':scope > :not([data-collapsing]) :is(button:not([disabled]), [href], [tabindex]:not([tabindex="-1"]))');
  if (nextNotice) {
    nextNotice.focus({ preventScroll: true });
    return;
  }
  const historyHeading = doc.querySelector<HTMLElement>('[data-testid="history-header"] h2');
  if (historyHeading && isVisibleIn(historyHeading, bounds)) {
    historyHeading.tabIndex = -1;
    historyHeading.focus({ preventScroll: true });
    return;
  }
  const page = doc.querySelector<HTMLElement>('[data-testid="page-home"]');
  if (!page) return;
  page.tabIndex = -1;
  page.focus({ preventScroll: true });
}

/** After the user put away the notice holding `from` (taken at the press: a notice that starts to leave loses its
 * test ids, and two may share them): once it has gone or started to leave (its removal may first wait on the
 * engine, or the re-read it brings), focus lost with it is given Home's place for it. */
export function focusHomeOnceGone(from: Element) {
  const notice = from.closest('[data-testid="home-notices"] > *');
  if (!notice) return;
  let frames = 0;
  const check = () => {
    if (!notice.isConnected || notice.hasAttribute("data-collapsing")) focusHomeAfterDismiss();
    else if (++frames < 600) requestAnimationFrame(check);
  };
  requestAnimationFrame(check);
}

/** The advisory the user dismissed: it collapses out of Home's notices. */
const REMOVED_ADVISORY = "home-advisory";

export function ProtocolAdvisoryBanner({ network }: { network: NetworkInfo }) {
  const backend = useBackend();
  const compat = useProtocolCompatibility();
  const dismissed = useProtocolAdvisoryDismissed(network.dirName);
  const tr = useT();
  const [problem, setProblem] = useState(false);
  const [opening, setOpening] = useState(false);

  const shown = !compat.isError && shouldShowProtocolAdvisory(compat.data, dismissed);

  return (
    <LeavingNotices list={REMOVED_ADVISORY} rows={shown ? [network.dirName] : []} keyOf={(dir) => dir} when={() => !offerWaits()}>
      {(dir, leave) => (
    <section
      className="protocol-advisory-banner card-l1"
      data-testid="protocol-advisory-banner"
      aria-label={tr("home.advisory.label")}
      {...leave}
    >
      <svg className="protocol-advisory-icon" viewBox="0 0 20 20" aria-hidden="true">
        <circle cx="10" cy="10" r="7.5" />
        <path d="M10 6v5M10 13.5v.5" />
      </svg>
      <div className="protocol-advisory-body" role="status">
        <p className="protocol-advisory-text" data-testid="protocol-advisory-text">
          {tr("home.advisory.text")}
        </p>
        {problem && (
          <p className="field-error" role="alert" data-testid="protocol-advisory-error">
            {tr("home.advisory.openFailed")}
          </p>
        )}
      </div>
      <div className="protocol-advisory-actions">
        <button
          type="button"
          className="protocol-advisory-link"
          data-testid="protocol-advisory-link"
          disabled={opening}
          onClick={() => {
            setProblem(false);
            setOpening(true);
            void backend
              .openReleasesPage()
              .catch(() => setProblem(true))
              .finally(() => setOpening(false));
          }}
        >
          {tr("home.advisory.link")}
        </button>
        <DashButton
          variant="tintedGray"
          size="small"
          data-testid="protocol-advisory-dismiss"
          onClick={(e) => {
            markRemoved(REMOVED_ADVISORY, dir);
            dismissProtocolAdvisory(dir);
            focusHomeOnceGone(e.currentTarget);
          }}
        >
          {tr("home.advisory.dismiss")}
        </DashButton>
      </div>
    </section>
      )}
    </LeavingNotices>
  );
}
