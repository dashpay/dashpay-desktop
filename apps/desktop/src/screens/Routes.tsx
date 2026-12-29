// The routes the shell opens (DASHPAY §4). Those later tasks build render their page with a
// placeholder, which U-02, U-04..U-06 and the DashPay tasks replace; Pay ▸ To an address is
// U-03's (screens/pay). What a link or a menu put on a
// route (Pay's prefill, Add contact's prefill, a Tools tab) is shown here already, so links
// route end to end.

import { useId, type ReactNode } from "react";
import type { NetworkInfo } from "../api/generated/types";
import { useCompact } from "../app/layout";
import { useUi, type Route } from "../app/ui";
import { useT } from "../i18n";
import { WalletTokens } from "./dashpay/TokensCard";
import { Pay } from "./pay/Pay";
import { PaymentRequestPay } from "./pay/PaymentRequestPay";
import { UpgradeReplayNotice } from "./UpgradeReplayNotice";

/** How wide a page's column grows: `form` for one focused form, `content` for a reading column,
 * `page` (the default) for lists and panes. The column centres in the window at that width. */
export type PageWidth = "form" | "content" | "page";

export function Page({
  route,
  title,
  actions,
  actionsTestId,
  width = "page",
  fill = false,
  children,
}: {
  route: Route;
  title?: string;
  actions?: ReactNode;
  actionsTestId?: string;
  width?: PageWidth;
  /** The content below the header fills the window's height (list and detail panes). */
  fill?: boolean;
  children?: ReactNode;
}) {
  const t = useT();
  const column = ["page-column", width !== "page" && `page-width-${width}`, fill && "page-fill"].filter(Boolean).join(" ");
  return (
    <main className={`page page-${route}${fill ? " page-filled" : ""}`} data-testid={`page-${route}`}>
      <div className={column}>
        <header className="top-intro" data-testid="page-header">
          <h1 className="top-intro-title">
            {title ?? t(`routes.${route}`)}
          </h1>
          {actions && <div className="top-intro-actions" data-testid={actionsTestId}>{actions}</div>}
        </header>
        {fill ? <div className="page-fill-body">{children}</div> : children}
      </div>
    </main>
  );
}

export function NotYet({ testId, children }: { testId: string; children: ReactNode }) {
  return (
    <p className="placeholder card-l1" data-testid={testId}>
      {children}
    </p>
  );
}

export interface Tab<T extends string> {
  id: T;
  title: string;
}

/** The tab a key moves to from tab `i` of `n`, or `null`: ArrowRight goes to the tab drawn on the
 * right, which in a right-to-left tablist is the previous one. */
export function tabTarget(key: string, i: number, n: number, rtl: boolean): number | null {
  const step = rtl ? -1 : 1;
  const to: Record<string, number> = { ArrowRight: i + step, ArrowLeft: i - step, Home: 0, End: n - 1 };
  return key in to ? (to[key] + n) % n : null;
}

/** Tabs (WAI-ARIA tabs pattern): arrow keys move between them, in the tablist's direction.
 * `pushedOnPhone`: a phone hides the strip and opens each tab as a page its top bar names (Settings,
 * Tools), so the panel is a plain section there, not a tab panel named after a tab no one sees. */
export function Tabs<T extends string>({
  label,
  tabs,
  current,
  onSelect,
  testId,
  pushedOnPhone = false,
  head,
  children,
}: {
  label: string;
  tabs: Tab<T>[];
  current: T;
  onSelect: (t: T) => void;
  testId: string;
  pushedOnPhone?: boolean;
  /** Between the strip and its panel: the open tab's own actions, read after the tabs. */
  head?: ReactNode;
  children: ReactNode;
}) {
  const id = useId();
  const pushed = useCompact() && pushedOnPhone;
  const onKeyDown = (e: React.KeyboardEvent<HTMLElement>) => {
    const i = tabs.findIndex((t) => t.id === current);
    const to = tabTarget(e.key, i, tabs.length, getComputedStyle(e.currentTarget).direction === "rtl");
    if (to === null) return;
    e.preventDefault();
    const next = tabs[to].id;
    onSelect(next);
    document.getElementById(`${id}-${next}`)?.focus();
  };
  return (
    <>
      <div className="tabs" role="tablist" aria-label={label} data-testid={testId} onKeyDown={onKeyDown}>
        {tabs.map((t) => (
          <button
            key={t.id}
            id={`${id}-${t.id}`}
            type="button"
            role="tab"
            className="tab"
            data-testid={`${testId}-${t.id}`}
            aria-selected={t.id === current}
            aria-controls={`${id}-panel`}
            tabIndex={t.id === current ? 0 : -1}
            onClick={() => onSelect(t.id)}
          >
            {t.title}
          </button>
        ))}
      </div>
      {head}
      <section {...(pushed ? {} : { id: `${id}-panel`, role: "tabpanel", "aria-labelledby": `${id}-${current}` })} className="tab-panel">
        {children}
      </section>
    </>
  );
}

export function PayPage({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const prefill = useUi((s) => s.payPrefill);
  const links = useUi((s) => s.payLinks);
  const coins = useUi((s) => s.payCoins);
  const request = useUi((s) => s.payRequest);
  // A phone's Send keeps tokens in its Options, not a row of their own over the form (B2-26).
  const compact = useCompact();
  return (
    <Page route="pay" actions={!request && !coins && !compact && <WalletTokens walletId={walletId} network={network} />}>
      <UpgradeReplayNotice walletId={walletId} />
      {request ? (
        <PaymentRequestPay key={`${network.dirName}:${walletId}:${links}`} link={request} opened={links} walletId={walletId} network={network} />
      ) : (
        <Pay key={`${network.dirName}:${walletId}:${links}`} prefill={prefill} coins={coins} walletId={walletId} network={network} />
      )}
    </Page>
  );
}
