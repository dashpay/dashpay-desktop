// A page's frame while its chunk loads (app/lazyScreens.ts), shaped like the page it stands in for:
// Home's balance band and shortcut card over its history, Activity's search and days, DashPay's
// search and people, More's search, profile and rows; any other page a title and a card of rows. It
// is not a `main`: the shell's focus landing waits for the real page.

import { useT } from "../i18n";
import "./page-skeleton.css";

export type SkeletonShape = "page" | "home" | "activity" | "contacts" | "more";

function Rows({ count, round = false, testId }: { count: number; round?: boolean; testId?: string }) {
  return (
    <div className="page-skeleton-card card-l1" data-testid={testId}>
      {Array.from({ length: count }, (_, i) => (
        <span key={i} className="page-skeleton-row">
          <span className={round ? "page-skeleton-dot is-round" : "page-skeleton-dot"} />
          <span className="page-skeleton-text">
            <span className="page-skeleton-line" />
            <span className="page-skeleton-line is-short" />
          </span>
        </span>
      ))}
    </div>
  );
}

const Search = () => <span className="page-skeleton-search" />;

function Home() {
  return (
    <>
      <div className="page-skeleton-hero" data-testid="page-skeleton-hero">
        <span className="page-skeleton-figure" />
        <div className="page-skeleton-pools">
          {[0, 1, 2].map((i) => (
            <span key={i} className="page-skeleton-pool" />
          ))}
        </div>
        <div className="page-skeleton-shortcuts card-l1">
          {[0, 1, 2, 3].map((i) => (
            <span key={i} className="page-skeleton-shortcut" />
          ))}
        </div>
      </div>
      <div className="page-column page-skeleton-under-hero">
        <span className="page-skeleton-title is-small" />
        <Rows count={4} round />
      </div>
    </>
  );
}

export function PageSkeleton({ shape = "page" }: { shape?: SkeletonShape }) {
  const t = useT();
  return (
    <div className="page page-skeleton" data-testid="page-skeleton" data-shape={shape} role="status" aria-busy="true" aria-label={t("common.loading")}>
      {shape === "home" ? (
        <Home />
      ) : (
        <div className="page-column">
          <span className="page-skeleton-title" />
          {shape !== "page" && <Search />}
          {shape === "activity" && (
            <>
              <span className="page-skeleton-chips">
                <span />
                <span />
                <span />
              </span>
              <span className="page-skeleton-title is-small" />
              <Rows count={5} round />
            </>
          )}
          {shape === "contacts" && <Rows count={5} round />}
          {shape === "more" && (
            <>
              <div className="page-skeleton-card card-l1 page-skeleton-profile">
                <span className="page-skeleton-dot is-round is-large" />
                <span className="page-skeleton-text">
                  <span className="page-skeleton-line" />
                  <span className="page-skeleton-line is-short" />
                </span>
              </div>
              <Rows count={5} />
            </>
          )}
          {shape === "page" && <Rows count={5} />}
        </div>
      )}
    </div>
  );
}
