import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import type { NetworkInfo, MarketplaceName } from "../../api/generated/types";
import { creditsToDuffs } from "../../api/pending";
import { keys, mainIdentityOf, useBackend } from "../../api/queries";
import { DashButton, Icon } from "../../components/basics";
import { EmptyState, LoadingState } from "../../components/history";
import { initials } from "../../contacts/model";
import { useIdentityList } from "../../dashpay/identityQueries";
import { useMarketplaceSearch, useMarketplaceTrade } from "../../dashpay/marketplace";
import { budgetOf, CHECK_STEP, checkMore, checkState, isSearch, marketplaceList, readsOn, type CheckState, type CheckTarget, type MarketplaceView } from "../../dashpay/marketplaceList";
import { useDisplay } from "../../format/display";
import { useCompact } from "../../app/layout";
import { useSubPage } from "../../app/navigation";
import { useKeysFirst } from "../../app/useKeysFirst";
import { useT } from "../../i18n";
import { Avatar } from "../contacts/Avatar";
import { Page } from "../Routes";
import { MarketplaceDetail } from "./MarketplaceDetail";
import { SellUsername } from "./SellUsername";

function NameCard({ name, network, selected, yours, onSelect }: { name: MarketplaceName; network: NetworkInfo; selected: boolean; yours: boolean; onSelect: () => void }) {
  const t = useT();
  const fmt = useDisplay(network);
  const priced = name.price !== null;
  return (
    <li>
      <button
        type="button"
        className={`marketplace-card${priced ? "" : " is-unpriced"}${selected ? " is-selected" : ""}`}
        aria-current={selected || undefined}
        data-testid={`marketplace-name-${name.normalizedLabel}`}
        onClick={onSelect}
      >
        <span className="marketplace-card-head">
          {priced && <Avatar letters={initials(name.label)} />}
          <span className="marketplace-card-label">{name.label}</span>
          {yours && <span className="chip chip-neutral marketplace-card-yours">{t("marketplace.yours")}</span>}
        </span>
        {priced ? (
          <span className="marketplace-card-price">
            {fmt.brief(creditsToDuffs(name.price!))} {fmt.name}
          </span>
        ) : (
          <span className="marketplace-card-note">{t("marketplace.notForSale")}</span>
        )}
      </button>
    </li>
  );
}

/** How far the reads are. The live region stays put and is busy while reading, so a screen reader
 * hears where the reads stopped, not every page. */
function CheckLine({ state, checked, reached, quiet, onMore }: { state: CheckState; checked: number; reached: string | null; quiet: boolean; onMore: () => void }) {
  const t = useT();
  return (
    <div className="marketplace-check" data-testid="marketplace-check">
      {/* Seen: a spinner while it reads, and More where it stopped. The count is for a screen reader. */}
      <p role="status" aria-busy={state === "checking"} data-state={state}>
        {state === "checking" && <span className="spinner" aria-hidden="true" />}
        <span className="sr-only">
          {quiet
            ? null
            : state === "checking"
              ? t("marketplace.check.checking", { count: checked })
              : state === "paused"
                ? t("marketplace.check.paused", { count: checked, reached: reached ?? "" })
                : t("marketplace.check.done", { count: checked })}
        </span>
      </p>
      {state === "paused" && (
        <DashButton variant="tintedBlue" size="small" onClick={onMore} data-testid="marketplace-check-more">
          {t("marketplace.check.more")}
        </DashButton>
      )}
    </div>
  );
}

export function MarketplacePage({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const t = useT();
  const b = useBackend();
  const [prefix, setPrefix] = useState("");
  const [view, setView] = useState<MarketplaceView>("forSale");
  const [target, setTarget] = useState<CheckTarget>({ query: "", names: CHECK_STEP });
  const [selling, setSelling] = useState(false);
  const [selected, setSelected] = useState<MarketplaceName | null>(null);
  const { read, query } = useMarketplaceSearch(walletId, prefix);
  const pages = read.data?.pages ?? [];
  const list = useMemo(() => marketplaceList(pages, query, view), [pages, query, view]);
  const budget = budgetOf(target, query);
  const hasMore = read.hasNextPage;
  const state = checkState(list.checked, budget, hasMore);
  const status = useQuery({ queryKey: keys.dashpayStatus(walletId), queryFn: () => b.dashpayStatus(walletId) });
  const main = mainIdentityOf(status.data);
  const identities = useIdentityList(walletId);
  const keysFirst = useKeysFirst(walletId);
  const owners = new Set(identities.data?.map((i) => i.identity));
  if (main) owners.add(main);
  const owns = (name: MarketplaceName) => owners.has(name.ownerId);
  // The detail follows the list's latest read of the name: a write patches it, a refusal re-reads it.
  const shown = (selected && pages.flat().find((n) => n.documentId === selected.documentId)) ?? selected;
  const identity = shown && owns(shown) ? shown.ownerId : identities.isPending ? null : main;
  const trade = useMarketplaceTrade(walletId, identity, (name) => setSelected((s) => (s?.documentId === name.documentId ? name : s)));
  const searching = isSearch(prefix);
  const withUnpriced = isSearch(query) || view === "all";
  const nextFailed = read.isFetchNextPageError;
  const failed = read.isError && !read.isFetching;
  const shownId = shown?.documentId ?? null;
  const listRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const refocus = useRef<string | null>(null);
  // In a small window the pane takes the names' place.
  const listHidden = () => listRef.current?.getClientRects().length === 0;
  const compact = useCompact();

  useEffect(() => {
    if (!nextFailed && readsOn(list.checked, budget, hasMore, read.isFetching)) void read.fetchNextPage();
  }, [list.checked, budget, hasMore, read.isFetching, nextFailed, read.fetchNextPage]);

  // Focus follows the pane when it covers the names, and goes back to the name's card when it closes.
  useEffect(() => {
    if (shownId !== null) {
      // A phone hides the pane's own Back: focus goes to the top bar's.
      if (listHidden()) document.querySelector<HTMLElement>(compact ? '[data-testid="compact-back"]' : '[data-testid="marketplace-back"]')?.focus();
      return;
    }
    const label = refocus.current;
    refocus.current = null;
    if (label !== null) (document.querySelector<HTMLElement>(`[data-testid="marketplace-name-${CSS.escape(label)}"]`) ?? searchRef.current)?.focus();
  }, [shownId]);

  const close = () => {
    refocus.current = shown?.normalizedLabel ?? null;
    setSelected(null);
  };
  // On a phone a name opens as a page of its own: the top bar's back closes it (no second Back in the card).
  useSubPage(compact && shown !== null, shown?.label ?? "", close);
  // A search or a view the pane would hide closes it.
  const closeIfCovering = () => {
    if (listHidden()) setSelected(null);
  };
  const readMore = () => setTarget(checkMore(target, query, list.checked));
  const card = (name: MarketplaceName) => (
    <NameCard
      key={name.documentId}
      name={name}
      network={network}
      selected={shown?.documentId === name.documentId}
      yours={owns(name)}
      onSelect={() => setSelected(name)}
    />
  );
  const showAll = (
    <DashButton variant="tintedBlue" size="small" onClick={() => setView("all")} data-testid="marketplace-show-all">
      {t("marketplace.empty.showAll")}
    </DashButton>
  );

  let body;
  if (read.isLoading) body = <LoadingState text={t("marketplace.loading")} testId="marketplace-loading" />;
  else if (!read.data)
    body = (
      <EmptyState
        title={t("marketplace.error")}
        message={t("marketplace.errors.platform")}
        testId="marketplace-error"
        action={
          <DashButton variant="tintedBlue" size="small" onClick={() => read.refetch()}>
            {t("marketplace.retry")}
          </DashButton>
        }
      />
    );
  else if (list.empty === "noMatch") body = <EmptyState art="search" title={t("marketplace.empty.noMatch", { query })} message={t("marketplace.empty.noMatchText")} testId="marketplace-no-match" />;
  else if (list.empty === "noNames") body = <EmptyState art="username" title={t("marketplace.empty.noNames")} testId="marketplace-empty" />;
  else
    body = (
      <>
        {list.forSale.length > 0 && (
          <section className="marketplace-section" aria-labelledby={withUnpriced ? "marketplace-for-sale-title" : undefined}>
            {withUnpriced && (
              <h2 className="history-title" id="marketplace-for-sale-title">
                {t("marketplace.section.forSale")}
              </h2>
            )}
            <ul className="marketplace-grid" data-testid="marketplace-for-sale">
              {list.forSale.map(card)}
            </ul>
          </section>
        )}
        {list.empty === "noneForSale" && state !== "checking" && (
          <EmptyState
            art="username"
            title={t("marketplace.empty.noneForSale")}
            message={t(state === "done" ? "marketplace.empty.noneForSaleAll" : "marketplace.empty.noneForSaleYet")}
            testId="marketplace-none-for-sale"
            action={showAll}
          />
        )}
        {list.notForSale.length > 0 && (
          <section className="marketplace-section" aria-labelledby="marketplace-not-for-sale-title">
            <h2 className="history-title" id="marketplace-not-for-sale-title">
              {t("marketplace.section.notForSale")}
            </h2>
            <ul className="marketplace-grid is-compact" data-testid="marketplace-not-for-sale">
              {list.notForSale.map(card)}
            </ul>
          </section>
        )}
        {failed ? (
          <EmptyState
            plain
            title={t("marketplace.error")}
            message={t("marketplace.errors.platform")}
            testId="marketplace-error"
            action={
              <DashButton variant="tintedBlue" size="small" onClick={() => (nextFailed ? read.fetchNextPage() : read.refetch())}>
                {t("marketplace.retry")}
              </DashButton>
            }
          />
        ) : (
          <CheckLine state={state} checked={list.checked} reached={list.reached} quiet={state === "done" && withUnpriced} onMore={readMore} />
        )}
      </>
    );

  const sell = owners.size > 0 && !(compact && shown) && (
    <DashButton
      variant="filledBlue"
      fill={compact}
      data-testid="marketplace-sell"
      disabled={keysFirst !== null}
      why={keysFirst}
      onClick={() => {
        trade?.clear();
        setSelling(true);
      }}
    >
      {t("marketplace.sell.title")}
    </DashButton>
  );
  return (
    <Page route="marketplace" actions={sell}>
      {selling && (
        <SellUsername walletId={walletId} network={network} identities={identities} ownedResults={pages.flat().filter(owns)} onClose={() => setSelling(false)} />
      )}
      <div className="marketplace-layout" data-testid="marketplace">
        <div className="marketplace-toolbar">
          <label className="search-field">
            <Icon id="searchMagnifyingGlass" size={16} className="search-icon" />
            <input
              ref={searchRef}
              type="search"
              placeholder={t("marketplace.searchPlaceholder")}
              aria-label={t("marketplace.searchPlaceholder")}
              value={prefix}
              onChange={(e) => {
                setPrefix(e.target.value);
                closeIfCovering();
              }}
              onKeyDown={(e) => {
                if (e.key === "Escape" && prefix !== "") {
                  e.preventDefault();
                  setPrefix("");
                  closeIfCovering();
                }
              }}
              className="verbatim"
              data-testid="marketplace-search"
            />
          </label>
          {!searching && (
            <div className="segmented" role="group" aria-label={t("marketplace.view.label")} data-testid="marketplace-view">
              {(["forSale", "all"] as const).map((v) => (
                <button
                  key={v}
                  type="button"
                  className="segment"
                  aria-pressed={view === v}
                  data-testid={`marketplace-view-${v}`}
                  onClick={() => {
                    setView(v);
                    closeIfCovering();
                  }}
                >
                  {t(`marketplace.view.${v}`)}
                </button>
              ))}
            </div>
          )}
        </div>
        <div className={`marketplace-body${shown ? " has-detail" : ""}`}>
          <div className="marketplace-list" ref={listRef} data-testid="marketplace-names">
            {body}
          </div>
          {shown && (
            <MarketplaceDetail
              walletId={walletId}
              network={network}
              name={shown}
              identity={identity}
              identityPending={status.isPending || identities.isPending}
              trade={trade}
              onClose={close}
            />
          )}
        </div>
      </div>
    </Page>
  );
}
