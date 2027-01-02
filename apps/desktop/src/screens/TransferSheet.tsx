// Transfer (transfer/model.ts): one sheet for the moves between the wallet's own balances. The form
// picks From and To, takes the amount (Max fills it from the route's own quotes) and shows the fee
// line; Continue goes to the route's own confirmation, and from there each route's steps are its own
// sheet's (ShieldedSheet.tsx, PlatformFundSheet.tsx, PlatformMoveSheet.tsx), unchanged.

import { useCallback, useEffect, useId, useLayoutEffect, useRef, type ReactNode, type RefObject } from "react";
import { useCoinJoinAsked } from "../app/coinJoinAsked";
import { revealRow, useCompact } from "../app/layout";
import { handlingUserEvent, takesText } from "../app/userGesture";
import { useQuery } from "@tanstack/react-query";
import type { HomePools, NetworkInfo, ShieldedStatus } from "../api/generated/types";
import { CREDITS_PER_DUFF, creditsToDuffs } from "../api/pending";
import { assetLockBalance, shieldedMostRest, shieldedMostShort, useShieldedMost, useBackend, useBalance, useConfirmedPlainSpendable, useKeyless, usePlainSpendable, usePendingPlatformFunds, usePlatformActivity, usePlatformAddresses, usePlatformMoveQuote, usePoolBalances, useShieldedStatus, useShieldedSyncInfo, useSyncStatus, useUtxos } from "../api/queries";
import { isAppError } from "../api/backend";
import { heldForRescan } from "../app/rescanHold";
import { openActivity, useUi } from "../app/ui";
import { AmountInput, useKeepsKeypad, useKeypad } from "../components/AmountInput";
import { Chip, DashButton, drawsGlyph, Glyph, Icon, VisuallyHidden } from "../components/basics";
import { FiatLine, useFiat } from "../fiat/rates";
import { phoneFee, phoneFeeAtMost } from "./pay/form";
import { SheetErrorBoundary } from "../components/ErrorBoundary";
import { StayingActions } from "../components/pinnedFoot";
import { Sheet } from "../components/sheet";
import { useDismiss, useMeasure } from "../components/sheetPopover";
import { fieldAmount, useDisplay } from "../format/display";
import { pendingCoreDuffs, pendingShortfall } from "../format/spendable";
import { useCoreGap, useCoreHeld } from "../payments/coreGap";
import { MovedGuard } from "../components/movedGuard";
import { CoinJoinFree, useCoinJoinFree } from "../components/CoinJoinFree";
import type { CoreGapPart } from "../format/spendable";
import { t, useT } from "../i18n";
import { CompactOnly, SwitchInput } from "../components/adaptive";
import { Dropdown, DropdownChevron, type DropdownOption } from "../components/Dropdown";
import { VectorIcon } from "../components/icons/vector";
import { POOL_ICON } from "../components/poolIcon";
import { InfoTip } from "../components/InfoTip";
import { corePools, known } from "../format/homeBalance";
import { isSyncing } from "../format/sync";
import { useModel } from "../onboarding/model";
import { FROM_PLATFORM_COPY } from "../dashpay/topupSource";
import { FUND_COPY, fundErrorText, fundRowView } from "../platform/fund";
import { addressSendsOff, MAINNET_OFF_COPY, platformAddressSendsDisabledInSettings } from "../platform/mainnetOff";
import { heldExitOps, MOVE_COPY, moveErrorText, moveFeeEstimate, moveReviewRows, type MoveBlock } from "../platform/move";
import { PLATFORM_SHIELD_COPY, platformShieldErrorText } from "../platform/shield";
import { useKeptPools } from "../app/lastPools";
import { SHIELDED_COPY, shieldedClosedReason, shieldedErrorText } from "../shielded/flow";
import { SHIELDED_SPENDS_COPY, shieldedSpendsOff } from "../shielded/spends";
import { SHIELDED_SYNC_COPY, shieldedWait, syncingRefusal } from "../shielded/syncing";
import { shieldedPool, useReadAgain } from "../transfer/lastKnown";
import {
  canSwap,
  coreUnavailable,
  defaultRoute,
  feeText,
  heldExitRest,
  isCoreRoute,
  listedPools,
  mainnetOff,
  noRouteText,
  offeredAsSource,
  platformChip,
  platformToCoreOff,
  ROUTES,
  routeActive,
  routeWaits,
  routeWhy,
  HOLDS_LIMIT,
  shieldedLimit,
  shieldedRest,
  shieldedRoute,
  transferFor,
  TRANSFER_COPY as T,
  type AmountRouteId,
  type Pool,
  type Pools,
  QUOTE_ON_CONTINUE,
  type RouteId,
  type TransferModel,
  unsupportedText,
  withMixedPools,
} from "../transfer/model";
import { MIX_AMOUNT_COPY, mixCore } from "../coinjoin/mixAmount";
import { useCoinJoinSettings, useCoinJoinStatus, useMixingAction } from "../coinjoin/queries";
import { moveMixedFor, moveShieldWait, returnToCoreFor } from "../coinjoin/move";
import { MixAmountForm } from "./coinjoin/MixAmountForm";
import { MoveMixedSheet } from "./coinjoin/MoveMixedSheet";
import { ReturnToCoreSheet } from "./coinjoin/ReturnToCoreSheet";
import { FundBody } from "./PlatformFundSheet";
import { MoveBody, usePlatformHold } from "./PlatformMoveSheet";
import { PlatformShieldBody } from "./PlatformShieldBody";
import { ShieldedBody } from "./ShieldedSheet";
import { GrantSheet } from "./tools/common";
import { platformHoldText } from "../api/platformHold";
import { RescanHoldAction } from "./RescanHoldAction";
import { useLongWait } from "../components/useLongWait";
import { useQuoteAgain } from "../transfer/reviewHolds";

/** A balance read again takes a moment: one that takes longer makes its figure the last known one. */
const SLOW_READ_MS = 1_500;

/** The balances the sheet shows and checks, from the reads Home's cards use. */
export function useTransferPools(walletId: string, network: NetworkInfo, hold: ReturnType<typeof usePlatformHold>, keepMixing = false): Pools {
  const spendable = usePlainSpendable(walletId);
  const coins = useUtxos(walletId, true);
  const coinjoinSettingsRead = useCoinJoinSettings();
  const coinjoin = useCoinJoinStatus(walletId).data;
  const statusRead = useShieldedStatus(walletId);
  const status = statusRead.isError ? null : statusRead.data;
  const pools = usePoolBalances(walletId);
  const info = useShieldedSyncInfo(walletId).data;
  const kept = useKeptPools(network.dirName, walletId);
  const slow = useLongWait(statusRead.isFetching, SLOW_READ_MS);
  const behind = useLongWait(info?.syncing === true || info?.lastPassFailed === true, SLOW_READ_MS);
  useReadAgain(coins);
  useReadAgain(statusRead, info?.active === true && shieldedClosedReason(statusRead.error) === null);
  const addressesRead = usePlatformAddresses(walletId);
  const addresses = addressesRead.data;
  useReadAgain(addressesRead);
  const prefs = useUi((s) => s.prefs);
  const fmt = useAmount(network);
  const sync = useSyncStatus().data;
  const coinRows = coins.isError ? undefined : coins.data;
  const balance = useBalance(walletId).data;
  const confirmedSpendable = useConfirmedPlainSpendable(walletId);
  const split = balance ? corePools(balance, coinjoin, confirmedSpendable) : null;
  const rescanHold = heldForRescan(coins.error, spendable.error);
  const core = rescanHold ? 0 : (assetLockBalance(coinRows) ?? null);
  // Home's Dash figure, as Overview draws it (a phone folds CoinJoin into Dash while it is idle).
  const gapParts = useCoreGap(walletId, network, rescanHold ? null : core);
  const phone = useCompact();
  const asked = useCoinJoinAsked(walletId);
  const spends = !!status?.active && status.ready && !shieldedSpendsOff(status);
  const mostCore = useShieldedMost(walletId, "core", spends);
  const mostPlatform = useShieldedMost(walletId, "platform", spends);
  return {
    core,
    coreFailed: coins.isError && !rescanHold,
    // On a phone what is in CoinJoin is said apart, beside the action that frees it.
    coreGapText: captionText(gapParts, phone),
    coreGapCoinJoin: phone ? (gapParts?.find((p) => p.kind === "coinjoin")?.text ?? null) : null,
    coreCoins: coins.isError ? undefined : (coins.data?.filter((c) => !c.reserved && !c.dustLocked && (!c.userLocked || (c.confirmations === 0 && !c.instantLocked && c.excluded === null))).reduce((n, c) => n + c.amount, 0) ?? null),
    coreCoinRows: coinRows,
    coreBalance: split?.core,
    corePending: pendingCoreDuffs(balance),
    mixCore: rescanHold ? 0 : mixCore(balance, coinjoin, confirmedSpendable),
    mixed: typeof split?.mixed === "number" ? {
      // Home's Mixed figure; the move takes the CoinJoin account's coins worth one (`movable`), said beside it.
      duffs: split.mixed,
      movable: coinjoin?.balances.coinjoinMovable ?? 0,
      held: coinjoin?.balances.heldReturnable ?? 0,
      mixing: !!coinjoin && coinjoin.state !== "idle",
    } : undefined,
    mixing: { duffs: typeof split?.mixing === "number" ? split.mixing : 0 },
    toMixing: transferToMixing(phone, asked, coinjoinSettingsRead, keepMixing),
    shielded: shieldedPool(statusRead, info, kept, { slow, behind }),
    shieldedMost: { core: mostCore.data === undefined ? undefined : shieldedMostShort(mostCore.data, false), platform: mostPlatform.data === undefined ? undefined : shieldedMostShort(mostPlatform.data, false) },
    shieldedRest: { core: shieldedMostRest(mostCore.data), platform: shieldedMostRest(mostPlatform.data) },
    platform:
      !known(pools.platform)
        ? pools.platform === "absent"
          ? null
          : platformKept(kept, hold, pools.platform === "failed")
        : {
            duffs: pools.platform,
            dust: BigInt(pools.platformDust) > 0n,
            dustText: MOVE_COPY.card.dust(fmt(creditsToDuffs(pools.platformDust))),
            block: hold.block,
            waitingText: hold.waitingText,
            behind: addressesRead.isError,
            mainnet: addressSendsOff(addresses) ? mainnetOff(addresses?.credits ?? "0", heldExitOps(hold.activity.data).length, fmt, !platformAddressSendsDisabledInSettings(prefs, network)) : undefined,
          },
    coreSyncing: sync !== undefined && isSyncing(sync),
    rescanHold,
  };
}

/** The Platform balance while it is read again: its last figure, held back from every move until the read answers. */
function platformKept(kept: HomePools | undefined, hold: ReturnType<typeof usePlatformHold>, failed: boolean): Pools["platform"] {
  const duffs = kept?.platform ?? null;
  if (duffs === null && !failed) return undefined;
  return { duffs, dust: false, dustText: "", block: hold.block ?? "checking", waitingText: hold.waitingText, updating: true, failed };
}

/** What a balance being read says of itself: its figure is the last one read here; or there is none, as it was never read
 * here, and the read is out, or failed and is made again. `null`: it is as it was just read. */
type Reading = "updating" | "reading" | "failed";
/** From's line that says so, which also says why Max is off meanwhile. */
const READING_ID = "transfer-from-reading";
const READING: Record<Reading, () => string> = {
  updating: () => t("transfer.updating"),
  reading: () => t("transfer.stillReading"),
  failed: () => t("transfer.readFailed"),
};

function beingRead(pool: Pool, pools: Pools): Reading | null {
  if (pool === "core") return pools.core !== null ? null : pools.coreFailed ? "failed" : "reading";
  if (pool !== "shielded" && pool !== "platform") return null;
  const p = pools[pool];
  if (p === undefined) return "reading";
  if (!p?.updating) return p?.behind ? "updating" : null;
  return p.duffs !== null ? "updating" : p.failed ? "failed" : "reading";
}

export function transferToMixing(phone: boolean, asked: boolean, read: { data?: { enabled: boolean }; isError: boolean }, keepMixing = false): boolean | undefined {
  if (phone && !asked && !keepMixing) return false;
  if (read.data) return read.data.enabled;
  return undefined;
}

/** An amount in the display unit to the duff, masked in discreet mode. */
function useAmount(network: NetworkInfo) {
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  return (duffs: number) => (discreet ? shown.masked() : `${shown.exact(duffs)} ${shown.name}`);
}

/** A transaction amount chosen by the user. Discreet mode hides wallet-held balances, while the
 * amount, fee and result of an action remain visible for its confirmation. */
function useTransactionAmount(network: NetworkInfo) {
  const shown = useDisplay(network);
  return (duffs: number) => shown.briefWithUnit(duffs);
}

/** The ends' balances, in the short form, as Home shows them. */
function useBalanceAmount(network: NetworkInfo) {
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  return (duffs: number) => (discreet ? shown.masked() : shown.briefWithUnit(duffs));
}

function balanceOf(pool: Pool, pools: Pools): number | null {
  if (pool === "core") return pools.coreBalance ?? pools.core;
  return pools[pool]?.duffs ?? null;
}

/** The Running lines: another route's call that runs, or whose result has not been seen. */
function RunningLines({ t, here }: { t: TransferModel; here: RouteId | null }) {
  const { shielded, fund, move, platformShield } = t.flows;
  const lines: { key: string; text: string; show: () => void }[] = [];
  const s = shieldedRoute(shielded.kind);
  if ((shielded.running || shielded.unseen) && s !== here)
    lines.push({
      key: s,
      text: shielded.running ? T.running(T.routeNames[s]) : SHIELDED_COPY.unseen,
      show: () => {
        if (s !== "send") return t.start(s);
        t.close();
        shielded.begin("send");
      },
    });
  if ((fund.running || fund.unseen) && here !== "coreToPlatform") lines.push({ key: "coreToPlatform", text: fund.running ? T.running(T.routeNames.coreToPlatform) : FUND_COPY.unseen, show: () => t.start("coreToPlatform") });
  if ((move.running || move.unseen) && here !== "platformToCore") lines.push({ key: "platformToCore", text: move.running ? T.running(T.routeNames.platformToCore) : MOVE_COPY.unseen, show: () => t.start("platformToCore") });
  if ((platformShield.running || platformShield.unseen) && here !== "platformToShielded") lines.push({ key: "platformToShielded", text: platformShield.running ? T.running(T.routeNames.platformToShielded) : MOVE_COPY.unseen, show: () => t.start("platformToShielded") });
  return lines.map((l) => (
    <p key={l.key} className="field-hint transfer-running" data-testid="transfer-running" data-route={l.key}>
      {l.text}{" "}
      <DashButton variant="tintedBlue" size="small" data-testid="transfer-running-show" onClick={l.show}>
        {T.show}
      </DashButton>
    </p>
  ));
}

/** An end's balance as Home shows it. */
const endBalance = (pool: Pool, pools: Pools) => (pool === "core" ? pools.core : balanceOf(pool, pools));


function End({ t, end, pools, fmt, transactionFmt, receive = null }: { t: TransferModel; end: "from" | "to"; pools: Pools; fmt: (d: number) => string; transactionFmt: (d: number) => string; receive?: number | null }) {
  const tr = useT();
  const pickerId = useId();
  const anchor = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  const open = t.picking === end;
  const dismiss = useCallback(() => {
    if (t.picking === end) t.togglePicker(end);
  }, [t, end]);
  const compact = useCompact();
  // The window's anchored list; a phone's dropdown closes itself.
  useDismiss(open && !compact, dismiss, anchor, toggle);
  const movesId = useId();
  const pendingId = useId();
  const pool = t[end];
  const fromMixed = end === "from" && pool === "mixed";
  const balance = endBalance(pool, pools);
  const pending = end === "from" && pool === "core" ? pools.corePending ?? 0 : 0;
  // Lower than Home's Dash: what it leaves out, said under the figure, on a line the row holds anyway.
  const gap = end !== "from" || pool !== "core" ? null : pools.coreGapText ?? null;
  // The figure is the last one read, or still to come: said on that same line, so nothing moves as it arrives.
  const reading = beingRead(pool, pools);
  // To's second line is what arrives once an amount is typed, and the pool's own balance until then: two lines in
  // both states, so nothing moves and the row's words stay centred on its label.
  const shown = end === "to" && receive !== null ? `+${transactionFmt(receive)}` : balance === null ? T.unknownBalance : fmt(balance);
  const keypad = useKeypad();
  const keepsKeypad = useKeepsKeypad();
  const options = listedPools(pools, end, t.from, compact, pools.toMixing === true).map((p): DropdownOption<Pool> => {
    const amount = endBalance(p, pools);
    return {
      value: p,
      text: T.pools[p],
      testId: `transfer-picker-${p}`,
      icon: <VectorIcon name={POOL_ICON[p]} size={20} />,
      disabled: end === "from" && !offeredAsSource(p, pools),
      content: (
        <>
          <span className="transfer-end-pool">{T.pools[p]}</span>
          {p === "platform" && platformChip(pools, end, t.from, t.mainnet) && (
            <span data-testid="transfer-picker-platform-chip">
              <Chip>{pools.platform?.mainnet?.mainnet === false ? tr("settings.experimental.disabledShort") : MAINNET_OFF_COPY.chip}</Chip>
            </span>
          )}
          <span className="transfer-end-balance">
            <bdi dir="ltr">{amount === null ? T.unknownBalance : fmt(amount)}</bdi>
          </span>
          {/* The Dash wallet's difference from Home's figure, here too, beside the choice it explains. */}
          {compact && end === "from" && p === "core" && (pools.coreGapText || pools.coreGapCoinJoin) && (
            <span className="field-hint transfer-picker-gap" data-testid="transfer-picker-core-gap">
              {[pools.coreGapText, pools.coreGapCoinJoin].filter(Boolean).join(tr("home.core.separator"))}
            </span>
          )}
          {end === "from" && p === "mixed" && <MixedMoves pools={pools} fmt={fmt} testId="transfer-picker-mixed-moves" />}
        </>
      ),
    };
  });
  const describedBy = gap !== null || pending > 0 ? pendingId : fromMixed && mixedMovesShown(pools) ? movesId : undefined;
  // The end's words: the same in a window's anchored list and in a phone's dropdown.
  // Accessible name comes from visible content so WCAG 2.5.3 label-in-name always holds (#1779).
  const body = (
    <>
      <span className="transfer-end-label">{T[end]}</span>
      <span className="transfer-end-pool">{T.pools[pool]}</span>
      <span className="transfer-end-balance" data-updating={(reading !== null && !(end === "to" && receive !== null)) || undefined}>
        {shown === T.unknownBalance ? (
          <>
            <span aria-hidden="true">{shown}</span>
            <span className="sr-only">{tr("transfer.balanceNotKnown")}</span>
          </>
        ) : (
          <bdi dir="ltr">{shown}</bdi>
        )}
      </span>
      {gap !== null ? (
        <span className="field-hint transfer-from-gap" id={pendingId} data-testid="transfer-from-gap">
          {gap}
        </span>
      ) : (
        pending > 0 && <span className="sr-only" id={pendingId}>{tr("common.pendingAmount", { amount: fmt(pending) })}</span>
      )}
      {/* From keeps the line the Dash wallet's difference takes, so nothing moves as From changes. */}
      {gap === null && end === "from" && reading !== null && (
        <span className="field-hint transfer-from-gap" id={READING_ID} data-testid="transfer-from-reading" data-state={reading}>
          {READING[reading]()}
        </span>
      )}
      {gap === null && end === "from" && reading === null && !(fromMixed && pools.mixed?.mixing) && (
        <span className={`field-hint transfer-from-gap ${pools.coreGapText ? "is-held" : "is-empty"}`} aria-hidden="true">
          {pools.coreGapText ?? "\u00a0"}
        </span>
      )}
      {end === "to" && reading !== null && <span className="sr-only">{READING[reading]()}</span>}
      {fromMixed && pools.mixed?.mixing && (
        <span className="field-hint" data-testid="transfer-mixing">{tr("home.mixed.mixing")}</span>
      )}
      {fromMixed && <MixedMoves pools={pools} fmt={fmt} testId="transfer-from-mixed-moves" id={movesId} />}
    </>
  );
  // A phone: the app's dropdown over the sheet. A window: main's list anchored under the end, inside
  // the dialog however short it is.
  if (compact)
    return (
      <Dropdown
        className={`transfer-end-menu transfer-end-menu-${end}`}
        open={t.picking === end}
        onOpenChange={(open) => t.setPicking(open ? end : null)}
        value={pool}
        options={options}
        onPick={(p) => t.pick(end, p, pools)}
        label={T.pick[end]}
        testId="transfer-picker"
        align={end === "from" ? "start" : "end"}
        holdFocus={keypad}
        pressProps={keepsKeypad}
        triggerProps={{
          className: "transfer-end",
          "data-testid": `transfer-${end}`,
          "data-pool": pool,
          "aria-describedby": describedBy,
        }}
        trigger={
          <>
            {body}
            <DropdownChevron className="transfer-end-chevron" />
          </>
        }
      />
    );
  return (
    <div ref={anchor} className="transfer-end-anchor">
      <button
        ref={toggle}
        type="button"
        className="transfer-end"
        data-testid={`transfer-${end}`}
        data-pool={pool}
        aria-expanded={open}
        aria-controls={open ? pickerId : undefined}
        aria-describedby={describedBy}
        onClick={() => t.togglePicker(end)}
      >
        {body}
      </button>
      {open && <Picker t={t} end={end} pools={pools} fmt={fmt} id={pickerId} />}
    </div>
  );
}

/** From's caption: the gap's parts, but on a phone what is in CoinJoin, which is said apart beside its action. */
function captionText(parts: CoreGapPart[] | null, phone: boolean): string | null {
  const said = (parts ?? []).filter((p) => !phone || p.kind !== "coinjoin");
  return said.length ? said.map((p) => p.text).join(t("home.core.separator")) : null;
}

/** The Mixed source shows Home's Mixed figure; its move takes the whole CoinJoin account, coins
 * still mixing too, so that figure is said when it differs. */
const mixedMovesShown = (pools: Pools) => !!pools.mixed && pools.mixed.movable > 0 && pools.mixed.movable !== pools.mixed.duffs;

function MixedMoves({ pools, fmt, testId, id }: { pools: Pools; fmt: (d: number) => string; testId: string; id?: string }) {
  const tr = useT();
  if (!pools.mixed || !mixedMovesShown(pools)) return null;
  return (
    <span className="field-hint" data-testid={testId} id={id}>
      {tr("transfer.mixedMoves", { amount: fmt(pools.mixed.movable) })}
    </span>
  );
}

function Picker({ t, end, pools, fmt, id }: { t: TransferModel; end: "from" | "to"; pools: Pools; fmt: (d: number) => string; id: string }) {
  const tr = useT();
  const list = useRef<HTMLUListElement>(null);
  const measure = useCallback(() => {
    const el = list.current;
    const body = el?.closest(".sheet-body");
    if (el && body) el.style.setProperty("--room", `${body.getBoundingClientRect().bottom - el.getBoundingClientRect().top}px`);
  }, []);
  useMeasure(measure, list);
  return (
    <ul ref={list} className="transfer-picker" id={id} data-testid="transfer-picker" aria-label={T.pick[end]}>
      {listedPools(pools, end, t.from, false, pools.toMixing === true).map((pool) => {
        // Each balance with its amount, in both lists.
        const amount = endBalance(pool, pools);
        return (
          <li key={pool}>
            <button type="button" className="transfer-picker-item" data-testid={`transfer-picker-${pool}`} aria-pressed={t[end] === pool} disabled={end === "from" && !offeredAsSource(pool, pools)} onClick={() => t.pick(end, pool, pools)}>
              <span className="transfer-end-pool">{T.pools[pool]}</span>
              {pool === "platform" && platformChip(pools, end, t.from, t.mainnet) && (
                <span data-testid="transfer-picker-platform-chip">
                  <Chip>{pools.platform?.mainnet?.mainnet === false ? tr("settings.experimental.disabledShort") : MAINNET_OFF_COPY.chip}</Chip>
                </span>
              )}
              <span className="transfer-end-balance">
                <bdi dir="ltr">{amount === null ? T.unknownBalance : fmt(amount)}</bdi>
              </span>
              {end === "from" && pool === "mixed" && <MixedMoves pools={pools} fmt={fmt} testId="transfer-picker-mixed-moves" />}
            </button>
          </li>
        );
      })}
    </ul>
  );
}

export function TransferEndpoints({ t, pools, fmt, transactionFmt = fmt, maskedTransactionFmt = transactionFmt, discreet = false, receive }: { t: TransferModel; pools: Pools; fmt: (d: number) => string; transactionFmt?: (d: number) => string; maskedTransactionFmt?: (d: number) => string; discreet?: boolean; receive: number | null }) {
  useModel(t);
  const mix = useModel(t.flows.mix);
  const route = t.route;
  const amountRoute = route !== null && route !== "unsupported" && route !== "platformToCore" && route !== "coreToMixing" ? route as AmountRouteId : null;
  const maxHidden = discreet && route !== null && route !== "unsupported" && (route === "platformToCore" || (route === "coreToMixing" && mix.text !== "" && mix.maxText === mix.text) || (amountRoute !== null && t.maskText[amountRoute] !== undefined));
  const shownTransactionFmt = maxHidden ? maskedTransactionFmt : transactionFmt;
  return (
    <div className="transfer-ends">
      <End t={t} end="from" pools={pools} fmt={fmt} transactionFmt={shownTransactionFmt} />
      <button type="button" className="transfer-swap" data-testid="transfer-swap" aria-label={T.swap} title={T.swap} disabled={!canSwap(t.from, t.to, t.mainnet) || !offeredAsSource(t.to, pools)} onClick={() => t.swap()}>
        <Icon id="transfer" size={20} />
      </button>
      <End t={t} end="to" pools={pools} fmt={fmt} transactionFmt={shownTransactionFmt} receive={receive} />
    </div>
  );
}

/** Adds locked earlier that this version can't finish: said where Add to Platform is offered, or off. */
function StuckAdds({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const fmt = useAmount(network);
  const pending = usePendingPlatformFunds(walletId).data;
  return (pending ?? [])
    .map((p) => ({ p, row: fundRowView(p, fmt) }))
    .filter(({ row }) => row.kind === "stuck")
    .map(({ p, row }) => (
      <p key={p.txid} className="field-hint" data-testid="platform-fund-stuck" data-state={p.state}>
        {row.text}
      </p>
    ));
}

/** The figure From shows that bounds a move before its quote, or `null` where only the quote can say: the Dash wallet's;
 * Shielded's once it has settled (while it syncs, the wait for it is the reason, not a stale figure); never Platform's,
 * whose figure is what a withdrawal can take, not what a Shield can (each keeps back its own fee, and only a
 * withdrawal is capped). */
export function sourceBound(from: Pool, pools: Pools): number | null {
  if (from === "core") return pools.core;
  if (from === "shielded") return pools.shielded && !pools.shielded.syncing && !pools.shielded.wait && !pools.shielded.updating ? pools.shielded.duffs : null;
  return null;
}

/** The amount as typed, read in the display unit: `undefined` while it is being read. */
function useParsed(walletText: string, network: NetworkInfo): number | null | undefined {
  const b = useBackend();
  const shown = useDisplay(network);
  const text = walletText.trim();
  const parsed = useQuery({ queryKey: ["parseAmount", shown.unit, text], queryFn: () => b.parseAmount(text, shown.unit), enabled: text !== "", staleTime: Infinity });
  if (text === "") return null;
  if (parsed.isPending) return undefined;
  return typeof parsed.data === "number" && parsed.data > 0 ? parsed.data : null;
}

const INTRO: Record<RouteId, { readonly text: string; testId?: string }> = {
  coreToMixing: {
    get text() {
      return MIX_AMOUNT_COPY.introTransfer;
    },
  },
  coreToShielded: {
    get text() {
      return SHIELDED_COPY.form.add;
    },
  },
  shieldedToCore: {
    get text() {
      return SHIELDED_COPY.form.out;
    },
  },
  shieldedToPlatform: {
    get text() {
      return SHIELDED_COPY.form.toPlatform;
    },
  },
  coreToPlatform: {
    get text() {
      return FUND_COPY.form.intro;
    },
    testId: "platform-fund-intro",
  },
  platformToCore: {
    get text() {
      return T.platformToCoreIntro;
    },
  },
  platformToShielded: {
    get text() {
      return PLATFORM_SHIELD_COPY.intro;
    },
    testId: "platform-shield-intro",
  },
};

/** How a route's move works, behind a phone's ⓘ: the intro there says only what it is for. */
const HOW: Partial<Record<RouteId, () => string>> = {
  coreToShielded: () => t("transfer.how.coreToShielded"),
  coreToPlatform: () => t("transfer.how.coreToPlatform"),
};

/** A phone sheet that cannot show everything over the keypad lays out tighter, one step at a time (CSS `data-tight`): 1
 * closes the gaps, gives To its own two lines and the foot 8 px; 2 also gives the amount's box only the room its digits
 * need; 3 also closes the form's gaps and the space over Continue to 6 px. Every amount route lays out alike, so the step
 * the first one takes holds for all of them. Raised, never lowered, while the sheet is open, so nothing goes back and
 * forth. `false`: no tighter step left (the last ones are `lastStep`'s). */
function tighten(body: HTMLElement, most = 3): boolean {
  const sheet = body.closest<HTMLElement>('[data-testid="transfer-sheet"]');
  const level = Number(sheet?.dataset.tight ?? 0);
  if (!sheet || level >= most) return false;
  sheet.dataset.tight = String(level + 1);
  return true;
}

/** The sheets that have weighed the last steps, once each while open. */
const weighedLast = new WeakSet<HTMLElement>();

/** The last steps, only where one makes everything fit. First From's caption on one line (`data-caption`), at the loosest
 * step that holds it: a second line never makes the sheet tighter than one did. Then `data-tight="4"`, the amount's value
 * in money under its digits goes (the fee line and the review still say money); 5, From's caption too (what of Home's Dash
 * it leaves out; a refusal still says it). Where neither does, the sheet stays a step looser, both kept, and stops on a
 * row's edge. 4 and 5 are weighed once per open, before the sheet is painted, so neither line comes and goes afterwards. */
function lastStep(body: HTMLElement, over: () => number): boolean {
  const sheet = body.closest<HTMLElement>('[data-testid="transfer-sheet"]');
  if (!sheet || sheet.dataset.tight !== "3" || weighedLast.has(sheet)) return false;
  const fits = (steps: string[]) => steps.some((step) => ((sheet.dataset.tight = step), over() <= 1));
  const whole = sheet.dataset.caption === undefined;
  sheet.dataset.caption = "line";
  if (whole && fits(["1", "2", "3"])) return true;
  weighedLast.add(sheet);
  if (fits(["4", "5"])) return true;
  sheet.dataset.tight = "3";
  if (whole) delete sheet.dataset.caption;
  return false;
}

/** How tall each phone sheet's content last was on an amount route (the room added round the amount aside): Mixing's
 * step, picked from one, keeps it. Content, not the body's box, so the keypad going and coming as the route changes
 * does not change it. */
const formHeights = new WeakMap<HTMLElement, number>();

/** How tall `body`'s content is, to the fraction of a pixel (`scrollHeight` rounds): its children's extent and its foot. */
function contentHeight(body: HTMLElement): number {
  const top = body.getBoundingClientRect().top - body.scrollTop;
  const bottom = Math.max(0, ...[...body.children].map((child) => child.getBoundingClientRect().bottom - top));
  return bottom + (parseFloat(getComputedStyle(body).paddingBottom) || 0);
}

/** Calls `resized` when one of `boxes` changes size (the laid-out box, as a ResizeObserver sees it), before the frame
 * that shows it is painted, and never from a ResizeObserver callback: a fit there resizes the sheet, a box another
 * observer of that frame was already given, and its notice is left undelivered ("ResizeObserver loop"). It looks after
 * every change inside the sheet's scrim and to <html>'s attributes, on a window or visual viewport resize, as fonts load,
 * and on each frame while sizes still change; a ResizeObserver callback only starts that frame-by-frame look. Only in
 * the phone layout: leaving it, the sheet's fits are about to be torn down. Returns its teardown. */
function watchSizes(boxes: HTMLElement[], resized: () => void): () => void {
  const sizes = () =>
    boxes
      .map((el) => {
        const style = getComputedStyle(el);
        return `${style.width} ${style.height}`;
      })
      .join(",");
  let last = sizes();
  const phone = () => document.documentElement.dataset.layout === "compact";
  const changed = () => {
    if (!phone() || sizes() === last) return false;
    resized();
    last = sizes();
    return true;
  };
  let frame = 0;
  let quiet = 0;
  const tick = () => {
    quiet = changed() ? 0 : quiet + 1;
    frame = quiet < 3 ? requestAnimationFrame(tick) : 0;
  };
  const watch = () => {
    quiet = 0;
    if (!frame) frame = requestAnimationFrame(tick);
  };
  const look = () => {
    changed();
    watch();
  };
  const scrim = boxes[0]?.closest(".sheet-scrim");
  const page = new MutationObserver(look);
  page.observe(scrim ?? document.documentElement, { subtree: true, childList: true, attributes: true, characterData: true });
  if (scrim) page.observe(document.documentElement, { attributes: true });
  // <html> only for its depth: delivered as the window resizes, it lets what the keypad's own observer resizes in that
  // frame (its keys shrink below 700 tall) be delivered again in the same frame, not left undelivered.
  const boxesSeen = new ResizeObserver(watch);
  for (const el of [document.documentElement, ...boxes]) boxesSeen.observe(el);
  addEventListener("resize", look);
  visualViewport?.addEventListener("resize", look);
  document.fonts?.addEventListener("loadingdone", look);
  return () => {
    cancelAnimationFrame(frame);
    page.disconnect();
    boxesSeen.disconnect();
    removeEventListener("resize", look);
    visualViewport?.removeEventListener("resize", look);
    document.fonts?.removeEventListener("loadingdone", look);
  };
}

/** Marks the From/To card `data-swap-covered` while the sheet's header covers the swap: it sits on the line between From
 * and To, so scrolled to or past that line, the header covers half of it. */
function swapCover(body: HTMLElement, ends: HTMLElement): () => void {
  const swap = ends.querySelector<HTMLElement>(".transfer-swap");
  return () => {
    const covered = !!swap && swap.getBoundingClientRect().top < body.getBoundingClientRect().top - 0.5;
    if (covered !== ends.hasAttribute("data-swap-covered")) ends.toggleAttribute("data-swap-covered", covered);
  };
}

/** A phone too short to keep From in view with the keypad up (B2-06): the sheet's body stops scrolling only on a
 * row's edge (the card's top, the line between From and To, the card's bottom), never through a row, and the room
 * that takes goes round the amount row, centring it between the card and the fee line, so the limit, the fee and
 * Continue still end just over the keypad. Measured when the body or the card changes size (the keypad coming up, a route), never on a key. */
function useWholeRows(form: RefObject<HTMLFormElement | null>, row: RefObject<HTMLDivElement | null>, on: boolean) {
  useLayoutEffect(() => {
    const el = form.current;
    const amount = row.current;
    const body = el?.closest<HTMLElement>(".sheet-body");
    const ends = body?.querySelector<HTMLElement>(".transfer-ends");
    const from = ends?.querySelector<HTMLElement>('[data-testid="transfer-from"]');
    if (!on || !el || !amount || !body || !ends || !from) return;
    const fee = el.querySelector<HTMLElement>('[data-testid="transfer-fee"]');
    const limit = el.querySelector<HTMLElement>('[data-testid="transfer-limit"]');
    const fit = () => {
      const added = (name: string) => parseFloat(el.style.getPropertyValue(name)) || 0;
      const slack = added("--transfer-slack-above") + added("--transfer-slack-below");
      const at = (n: Element) => n.getBoundingClientRect().top - body.getBoundingClientRect().top + body.scrollTop;
      // How far the body can scroll, without the room added: any reveal (the amount row's, the keypad's) stops there at
      // most, so with the room added that is a row's edge, never a row cut. The foot under pinned Continue counts: a
      // foot scrolled into would pull Continue up over it, and drop it back as the keypad goes.
      const reach = Math.max(0, body.scrollHeight - body.clientHeight - slack);
      const fits = reach <= 1;
      const card = at(ends);
      // Not in view: tighter first, and only then a row's edge. Tighter for the sheet's own rows and held lines, not for
      // a reason longer than the lines held for it: what is typed never takes a line away.
      const grown = [fee, limit].reduce((sum, line) => sum + (line ? Math.max(0, line.offsetHeight - (parseFloat(getComputedStyle(line).minHeight) || 0)) : 0), 0);
      if (reach - grown > 1 && reach - grown > card + 1 && (tighten(body) || lastStep(body, () => body.scrollHeight - body.clientHeight - slack - grown))) return fit();
      const stop = fits || reach <= card + 1 ? null : ([card + from.offsetHeight, card + ends.offsetHeight].find((edge) => edge >= reach) ?? reach);
      const room = stop === null ? 0 : stop - reach;
      // A reveal made before the sheet tightened may have scrolled into the foot: everything fits, so back to the top.
      if (fits && body.scrollTop > 0) body.scrollTop = 0;
      // The amount row centred between the card and the fee line, as laid out now less the room added round it.
      const box = amount.getBoundingClientRect();
      const over = box.top - ends.getBoundingClientRect().bottom - added("--transfer-slack-above");
      const under = fee ? fee.getBoundingClientRect().top - box.bottom - added("--transfer-slack-below") : over;
      const above = Math.min(room, Math.max(0, (room + under - over) / 2));
      if (Math.abs(room - slack) > 0.5) {
        el.style.setProperty("--transfer-slack-above", `${above}px`);
        el.style.setProperty("--transfer-slack-below", `${room - above}px`);
      }
      if (stop !== null && body.scrollTop < stop - 0.5) body.scrollTop = stop;
      formHeights.set(body, contentHeight(body) - room);
    };
    const cover = swapCover(body, ends);
    fit();
    cover();
    const unwatch = watchSizes([body, ends], () => (fit(), cover()));
    body.addEventListener("scroll", cover, { passive: true });
    return () => {
      unwatch();
      body.removeEventListener("scroll", cover);
      el.style.removeProperty("--transfer-slack-above");
      el.style.removeProperty("--transfer-slack-below");
      ends.removeAttribute("data-swap-covered");
    };
  }, [form, row, on]);
}

/** The form of a route funded by an amount (every route but Platform → Dash wallet and Mixing). */
function AmountForm({ t, route, pools, why, network, walletId, status }: { t: TransferModel; route: AmountRouteId; pools: Pools; why: string | null; network: NetworkInfo; walletId: string; status: ShieldedStatus | null }) {
  // The row in view as the route's form lays out, before it is painted: the keypad's reveal then finds it
  // shown, and nothing scrolls after the first frame.
  const amountRow = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (amountRow.current) revealRow(amountRow.current);
  }, [route]);
  const form = useRef<HTMLFormElement>(null);
  useWholeRows(form, amountRow, useKeypad());
  const tr = useT();
  const id = useId();
  const keepsKeypad = useKeepsKeypad();
  const phone = useCompact();
  const shown = useDisplay(network);
  const fmt = useAmount(network);
  const transactionFmt = useTransactionAmount(network);
  const flow = t.flowOf(route);
  useModel(flow);
  const line = useModel(t.lineOf(route));
  const pending = usePendingPlatformFunds(walletId).data;
  const platformActivity = usePlatformActivity(walletId).data;
  const discreet = useUi((s) => s.discreet);
  const fiat = useFiat();
  const own = t.begunRoute === route;
  const text = own ? flow.text : "";
  // Pool limits remain masked in discreet mode. A Max-filled amount is the source balance, so it stays masked
  // until the user edits it or reaches the review step.
  const mask = shown.masked();
  const hidden = discreet && text !== "" && t.maskText[route] === text;
  const amount = useParsed(text, network);
  const blocked = why !== null || flow.running;
  // Once it could be typed in, the amount stays so though the route has to wait: nothing typed gets lost, and Continue waits.
  const typable = useRef(false);
  if (own && (!blocked || routeWaits(route, pools))) typable.current = true;
  const from = ROUTES[route].from;
  const probe = from === "core" ? pools.core : balanceOf(from, pools);
  // A Core Max is offered while the Dash wallet holds any coin not locked or reserved: its refusal says why it
  // moves none.
  const coins = isCoreRoute(route) && pools.coreCoins !== undefined ? pools.coreCoins : probe;
  const coreCoinRows = isCoreRoute(route) ? pools.coreCoinRows : undefined;
  // A move from Shielded that can't take the whole balance at once says the most it can, under the amount.
  const limit = from === "shielded" ? shieldedLimit(pools, ROUTES[route].to) : null;
  // What bounds Max's figure beside the source balance (`null` while not read): from the Dash wallet the coins a Core
  // Max takes, from Shielded the most one move takes ("null": every note). Max holds while it and the balance stay.
  const to = ROUTES[route].to;
  const most = from === "shielded" && (to === "core" || to === "platform") ? pools.shieldedMost?.[to] : undefined;
  const maxBound = coreCoinRows ? coreCoinRows.filter((c) => c.assetLockSpendable).map((c) => `${c.outpoint.txid}:${c.outpoint.vout}`).sort().join(",") : most === undefined ? null : String(most);
  // Nor from a figure that is only the last known: Max is of what the balance holds.
  const updating = pools.shielded?.updating === true;
  const reading = beingRead(from, pools);
  const canMax = !!coins && probe !== null && !(from === "shielded" && updating);
  const unavailable = why === null && isCoreRoute(route) ? coreUnavailable(pools, discreet ? () => mask : shown.withUnit) : null;
  // The fee line follows the amount once it is read, and the source balance; nothing is quoted while
  // the route can't run.
  useEffect(() => {
    if (amount !== undefined) t.typed(route, blocked ? null : amount, probe, maxBound);
  }, [t, route, amount, blocked, probe, text]);
  // A change in what bounds Max alone leaves the line, and a Max being quoted, as they are.
  useEffect(() => t.bounded(route, maxBound), [t, route, maxBound]);
  useEffect(() => line.clearWholeRefusal(), [line, coreCoinRows]);
  useEffect(() => () => line.set(null), [line]);
  // Amounts said as From's line says them: the short figure, cut down, so typing it back passes.
  const briefly = useBalanceAmount(network);
  // More than From holds, where From's figure bounds the move before its quote: said with that figure; the Dash wallet's
  // coins still confirming first.
  const bound = sourceBound(from, pools);
  const shortfall = amount != null && bound !== null && amount > bound
    ? (isCoreRoute(route) ? pendingShortfall(amount, bound, pools.corePending ?? 0, fmt) : null) ??
      tr("transfer.moreThanBalance", { pool: T.pools[from], amount: briefly(bound) })
    : null;
  const amountProblem = text.trim() !== "" && amount === null ? T.invalidAmount : shortfall;
  const mixing = useCoinJoinStatus(walletId).data;
  const pause = useMixingAction(walletId, network);
  const b = useBackend();
  // Max from the Dash wallet is the engine's Core Max while the field holds what it filled.
  const coreMax = isCoreRoute(route) && t.isMax(route);
  const mixedInMax = isCoreRoute(route) ? t.mixedInMax(route) : 0;
  const mixedStays = isCoreRoute(route) && t.includeMixed && t.isMax(route) && mixedInMax === 0;
  // Mixed coins included: `pools` here already counts the whole movable CoinJoin account in the Dash
  // wallet's figure. A typed amount above what the Dash wallet alone holds can only move as a Max:
  // the mixed leg takes the whole account, in its own step first.
  const mixedMovable = t.includeMixed && isCoreRoute(route) ? (pools.mixed?.movable ?? 0) : 0;
  const mixedProblem =
    mixedMovable > 0 && !coreMax && amount != null && bound !== null && amount > bound - mixedMovable
      ? tr("transfer.includeMixedMaxOnly", { amount: briefly(bound - mixedMovable) })
      : null;
  const maxRefused = line.state.kind === "refused" && (line.state.whole === true || coreMax);
  const fromMax = hidden || maxRefused || (line.state.kind === "refused" && line.state.max);
  const masks = { chain: shown.chain, balance: discreet ? mask : undefined, needed: discreet && fromMax ? mask : undefined };
  const credits = (c: string) => shown.withUnit(creditsToDuffs(c));
  // Shielded is read by the engine before it can be quoted: no refusal of this amount, which is quoted again once it is.
  const unread = updating && line.state.kind === "refused" && isAppError(line.state.error) && syncingRefusal(line.state.error.code, updating);
  useEffect(() => {
    if (!updating) line.again();
  }, [line, updating]);
  const refusal =
    line.state.kind !== "refused" || (unread && !maxRefused)
      ? null
      : (platformHoldText(line.state.error, false) ??
        (route === "coreToPlatform"
          ? fundErrorText(line.state.error, credits, shown.withUnit, { request: maxRefused ? { kind: "add", duffs: 0, all: true } : null, pending }, masks)
          : route === "platformToShielded"
          ? platformShieldErrorText(line.state.error, credits, platformActivity, masks)
          : shieldedErrorText(line.state.error, credits, shown.withUnit, route === "coreToShielded" ? "add" : "out", shieldedWait(status), maxRefused, shieldedSpendsOff(status), shown.phone, masks)));
  // What arrives reads as the balances do; a phone says the fee in money.
  const fee = unread
    ? SHIELDED_SYNC_COPY.wait("syncing")
    : QUOTE_ON_CONTINUE.has(route)
    ? T.feeOnNextStep
    : shown.phone
      ? feeText(route, line.state, transactionFmt, (duffs) =>
        route === "platformToShielded" ? phoneFeeAtMost(duffs, shown) : phoneFee(duffs, shown, fiat.text),
        hidden ? () => mask : transactionFmt,
      )
      : feeText(route, line.state, transactionFmt, undefined, hidden ? () => mask : transactionFmt);
  // A refusal of this very amount: Continue would only meet it again.
  const refusedHere = line.state.kind === "refused" && !unread && line.state.amount === amount;
  const ready = !blocked && amount != null && amountProblem === null && mixedProblem === null && !refusedHere;
  // Max's own refusal says why it moved nothing ahead of the typed amount's problem, until the amount is edited.
  const read = maxRefused && refusal !== null ? refusal : (amountProblem ?? mixedProblem ?? refusal);
  // While a new amount is being read, the line says what it said for the last one read: no refusal of an earlier
  // amount shows under this one, so the line keeps its words and its height until this amount's own come.
  const said = useRef<string | null>(null);
  if (amount !== undefined) said.current = read;
  const problem = amount === undefined ? said.current : read;
  const continueWhy = why ?? problem ?? (amount == null ? T.why.amount : null);
  // A reason longer than the fee line's two held lines grows the sheet: up above the pinned actions as it lands.
  const feeLine = useRef<HTMLParagraphElement>(null);
  const sentBack = flow.notice === "changed";
  useLayoutEffect(() => {
    if ((problem || sentBack) && feeLine.current) revealRow(feeLine.current);
  }, [problem, sentBack]);
  const maxOff = blocked || !own || !canMax || line.maxing;
  const takeMax = () =>
    probe !== null &&
    void t.max(
      route,
      probe,
      (duffs) => flow.setText(fieldAmount(shown, duffs)),
      (duffs) => fieldAmount(shown, duffs),
      maxBound,
    );
  const limitAmount = limit === null ? "" : discreet ? mask : `${shown.brief(limit)} ${shown.name}`;
  // Max is on exactly while it holds, as Continue reads it: the field holds what Max filled on this route, for the
  // source balance and bound it read. An edit, or a change in what Max would fill, leaves the amount as it is and
  // turns Max off; Max again fills the new maximum.
  const maxOn = own && t.holdsMax(route, flow.text, probe, maxBound);
  // With what one move takes filled, the limit's line says what later moves would take of the rest.
  const rest = from === "shielded" ? shieldedRest(pools, to, maxOn) : null;
  return (
    <form
      ref={form}
      className="topup-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (!ready || amount == null) return;
        // A mixed Max moves its mixed leg first, in its own step: to Shielded directly, or to the
        // Dash wallet on the way to Platform, where the next Max then includes those coins.
        if (mixedInMax > 0) {
          t.close();
          moveMixedFor(b, walletId).begin(route === "coreToShielded" ? "shielded" : "wallet");
          return;
        }
        if (route === "coreToPlatform") t.flows.fund.next(amount, coreMax);
        else if (route === "platformToShielded") void t.flows.platformShield.next(t.platformAmount(amount));
        else if (route === "coreToShielded") t.flows.shielded.next(coreMax ? { kind: "add", duffs: amount, all: true } : { kind: "add", duffs: amount });
        else t.flows.shielded.next({ kind: route === "shieldedToPlatform" ? "toPlatform" : "out", credits: String(BigInt(amount) * CREDITS_PER_DUFF) });
      }}
    >
      <p className="sheet-text" data-testid={INTRO[route].testId}>
        {INTRO[route].text}
        {HOW[route] && (
          <CompactOnly>
            {" "}
            <InfoTip label={tr("transfer.how.label")} title={tr("transfer.how.title")} testId="transfer-how">
              <p className="sheet-text" data-testid="transfer-how-text">{HOW[route]!()}</p>
            </InfoTip>
          </CompactOnly>
        )}
      </p>
      {why && (
        <p className="field-hint" role="status" id={`${id}-why`} data-testid="transfer-unavailable">
          {why}
        </p>
      )}
      {route === "coreToPlatform" && <StuckAdds walletId={walletId} network={network} />}
      <div className="transfer-amount-row ph-amount-row" ref={amountRow}>
        <label className="form-field ph-amount-track">
          {tr("transfer.amountIn", { unit: shown.name })}
          <AmountInput
            data-testid="transfer-amount"
            unit={drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name}
            data-autofocus
            placeholder={shown.placeholder}
            value={text}
            mask={hidden ? mask : undefined}
            disabled={!own || flow.running || (why !== null && !typable.current)}
            aria-invalid={amountProblem !== null}
            aria-describedby={why ? `${id}-why ${id}-fee` : `${id}-fee`}
            onValue={(next) => {
              if (line.maxing || hidden) line.set(null);
              line.clearWholeRefusal();
              t.edited(route);
              flow.setText(next);
            }}
          />
        </label>
        <DashButton
          {...keepsKeypad}
          variant="tintedBlue"
          size="medium"
          className="ph-amount-max"
          data-testid="transfer-max"
          aria-pressed={phone ? maxOn : undefined}
          aria-busy={line.maxing}
          disabled={maxOff}
          why={why ?? (reading !== null ? READING[reading]() : probe === null || coins === null ? T.loading : null)}
          title={line.maxing ? T.why.max : undefined}
          whyId={why ? `${id}-why` : reading !== null ? READING_ID : undefined}
          onClick={takeMax}
        >
          {T.max}<span className="spinner" aria-hidden="true" style={{ visibility: line.maxing ? "visible" : "hidden" }} />
        </DashButton>
        <CompactOnly>
          <FiatLine fiat={fiat} duffs={amount ?? 0} hidden={hidden} className="transfer-fiat ph-amount-sub" testId="transfer-amount-fiat" />
        </CompactOnly>
      </div>
      {isCoreRoute(route) && (pools.mixed?.movable ?? 0) > 0 && (
        <>
          <label className="checkbox-row">
            <SwitchInput data-testid="transfer-include-mixed" checked={t.includeMixed} onChange={(e) => t.setIncludeMixed(e.target.checked)} />
            {tr("transfer.includeMixed")}
          </label>
          {/* Said with the switch off too, so turning it on moves nothing on the sheet. */}
          <p className="field-hint" data-testid="transfer-include-mixed-note">
            {tr("transfer.includeMixedNote")}
            {/* A mixed Max's Continue moves only the mixed coins: said here, before the move takes over the sheet. */}
            {mixedInMax > 0 && <> {tr("transfer.maxMixed", { amount: briefly(mixedInMax) })}</>}
            {mixedStays && <> {tr("transfer.mixedStay")}</>}
          </p>
        </>
      )}
      {/* A phone holds the limit's line on every route, empty where there is none, so picking a route never moves the sheet. */}
      {(phone || HOLDS_LIMIT.has(route)) && (
        <p className="transfer-limit ph-slot field-hint" data-testid="transfer-limit" aria-live="polite">
          {limit !== null && (
            // One press in both wordings, so a press that fills the amount keeps its focus as the words change.
            <button type="button" className="transfer-limit-take" data-testid="transfer-limit-take" {...keepsKeypad} disabled={maxOff} onClick={takeMax} aria-label={rest !== null ? undefined : tr("transfer.limitFill", { amount: limitAmount })}>
              {rest !== null ? (
                <span data-testid="transfer-limit-rest">{tr("transfer.limitRest", { amount: discreet ? mask : `${shown.brief(rest)} ${shown.name}` })}</span>
              ) : (
                tr("transfer.limitPerMove", { amount: limitAmount })
              )}
            </button>
          )}
        </p>
      )}
      <p className={`transfer-fee ph-slot ${problem || sentBack ? "form-problem" : "field-hint"}`} id={`${id}-fee`} role="status" data-testid="transfer-fee" ref={feeLine}>
        {/* Sent back from the review: said until the amount is edited, ahead of what the amount itself has against it. */}
        {sentBack ? <span data-testid="transfer-changed">{tr("transfer.changed")}</span> : (problem ?? unavailable ?? fee ?? "")}
      </p>
      {pools.rescanHold && isCoreRoute(route) && <RescanHoldAction before={() => t.close()} />}
      {route === "coreToPlatform" && mixing && mixing.state !== "idle" && <div className="card-actions"><DashButton variant="tintedBlue" size="small" data-testid="transfer-pause-mixing" disabled={pause.busy} onClick={() => void pause.run("stop")}>{tr("transfer.pauseMixing")}</DashButton></div>}
      {pause.problem && <p className="form-problem" role="alert">{pause.problem}</p>}
      <StayingActions className="transfer-amount-actions">
        <DashButton variant="tintedGray" size="large" type="button" data-testid="transfer-cancel" onClick={() => t.close()}>
          {T.cancel}
        </DashButton>
        <DashButton variant="filledBlue" size="large" type="submit" data-testid="transfer-continue" disabled={!ready} why={continueWhy} whyId={why ? `${id}-why` : problem ? `${id}-fee` : undefined}>
          {T.continue}
        </DashButton>
      </StayingActions>
    </form>
  );
}

/** Platform → Dash wallet: its whole balance, read once when the route is picked (as the move's own
 * sheet read it when it opened); Continue shows the move's confirmation, which keeps that quote. */
function WholeBalanceForm({ t, pools, why, network, walletId }: { t: TransferModel; pools: Pools; why: string | null; network: NetworkInfo; walletId: string }) {
  const tr = useT();
  const id = useId();
  const shown = useDisplay(network);
  const fmt = useAmount(network);
  const transactionFmt = useTransactionAmount(network);
  const move = useModel(t.flows.move);
  const discreet = useUi((s) => s.discreet);
  const activity = usePlatformActivity(walletId);
  const blocked = why !== null || move.running;
  const quote = usePlatformMoveQuote(walletId, !blocked);
  const q = quote.isError ? undefined : quote.data;
  // Everything follows the balance: its figures are worked out again once that changed, and once a review was sent back.
  const sentBack = move.notice === "changed";
  const quoteAgain = quote.refetch;
  useQuoteAgain(usePlatformAddresses(walletId).data?.movableCredits, blocked, quoteAgain);
  useEffect(() => {
    if (sentBack && !blocked) void quoteAgain();
  }, [sentBack, blocked, quoteAgain]);
  const credits = (c: string) => fmt(creditsToDuffs(c));
  const fiat = useFiat();
  // A fee reserve above the estimate counts in full, as the confirmation does, so the fee and what arrives add
  // up to what leaves. A phone says only the fee, in money, as the amount routes do: To says what arrives.
  const moveFeeLine = (quoted: NonNullable<typeof q>) => {
    const fees = BigInt(quoted.credits) - BigInt(quoted.withdrawalCredits) > BigInt(quoted.feeCredits) ? moveReviewRows(quoted).fees : moveFeeEstimate(quoted);
    if (shown.phone) return T.feePhone(phoneFee(creditsToDuffs(fees), shown, fiat.text));
    return T.fee(transactionFmt(creditsToDuffs(fees)), discreet ? shown.masked() : transactionFmt(quoted.expectedDuffs));
  };
  const movable = pools.platform?.duffs ?? null;
  const whole = discreet ? shown.masked() : q ? fieldAmount(shown, creditsToDuffs(moveReviewRows(q).taken)) : movable !== null ? fieldAmount(shown, movable) : "";
  const refusal = quote.isError ? (platformHoldText(quote.error, false) ?? moveErrorText(quote.error, credits, activity.data)) : null;
  const ready = !blocked && !!q && !quote.isError;
  const p = pools.platform;
  // A move Platform has not confirmed holds this route: Activity shows it.
  const waiting = why !== null && (move.pending || p?.block === "pending");
  const rest = p?.mainnet?.held && q ? heldExitRest(p.mainnet, q.credits, fmt) : null;
  return (
    <form
      className="topup-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (ready) t.review();
      }}
    >
      {p?.mainnet?.held ? (
        <p className="sheet-text" data-testid="transfer-mainnet-exit">
          {p.mainnet.text}
          {rest && (
            <>
              {" "}
              <span data-testid="transfer-mainnet-rest">{rest}</span>
            </>
          )}
        </p>
      ) : (
        <p className="sheet-text">{INTRO.platformToCore.text}</p>
      )}
      {why && (
        <p className="field-hint" role="status" id={`${id}-why`} data-testid="transfer-unavailable">
          {why}
        </p>
      )}
      {waiting && (
        <div className="card-actions">
          <DashButton
            variant="tintedBlue"
            size="small"
            data-testid="platform-move-view"
            onClick={() => {
              t.close();
              openActivity();
            }}
          >
            {MOVE_COPY.waiting.action}
          </DashButton>
        </div>
      )}
      {p?.dust && why !== p.dustText && (
        <p className="field-hint" data-testid="transfer-dust">
          {p.dustText}
        </p>
      )}
      <div className="transfer-amount-row ph-amount-row">
        <label className="form-field ph-amount-track">
          {tr("transfer.amountIn", { unit: shown.name })}
          <AmountInput
            data-testid="transfer-amount"
            unit={whole && (drawsGlyph(shown.name) ? <Glyph factor={0.78} /> : shown.name)}
            readOnly
            aria-readonly="true"
            aria-describedby={`${id}-whole`}
            value={whole}
            onValue={() => undefined}
          />
        </label>
        <DashButton variant="tintedBlue" size="medium" className="ph-amount-max" data-testid="transfer-max" aria-pressed="true" disabled why={T.wholeBalance} whyId={`${id}-whole`}>
          {T.max}
        </DashButton>
      </div>
      <p className="field-hint" id={`${id}-whole`} data-testid="transfer-whole">
        {T.wholeBalance}
      </p>
      <p className={refusal || sentBack ? "form-problem" : "field-hint"} id={`${id}-fee`} role="status" data-testid="transfer-fee">
        {sentBack && <span data-testid="transfer-changed">{tr("transfer.changedWhole")}</span>}
        {sentBack && refusal && " "}
        {blocked ? "" : (refusal ?? (sentBack ? "" : q ? moveFeeLine(q) : T.quoting))}
      </p>
      <StayingActions>
        <DashButton variant="tintedGray" size="large" type="button" data-testid="transfer-cancel" onClick={() => t.close()}>
          {T.cancel}
        </DashButton>
        <DashButton variant="filledBlue" size="large" type="submit" data-testid="transfer-continue" disabled={!ready} why={why ?? refusal ?? T.quoting} whyId={why ? `${id}-why` : refusal ? `${id}-fee` : undefined}>
          {p?.mainnet?.held ? FROM_PLATFORM_COPY.held.action : T.continue}
        </DashButton>
      </StayingActions>
    </form>
  );
}

/** What To says arrives: `null` (To shows its own balance) while nothing is typed, and while the amount is refused or
 * is more than From holds, so To never promises what will not happen. */
function useTransferReceive(t: TransferModel, route: RouteId | "unsupported" | null, pools: Pools, walletId: string, network: NetworkInfo): number | null {
  const amountRoute = route === "unsupported" || route === "platformToCore" || route === "coreToMixing" ? null : route;
  const flow = amountRoute ? t.flowOf(amountRoute) : t.flows.mix;
  const { text } = useModel(flow);
  const line = useModel(t.lines[amountRoute ?? "coreToShielded"]);
  const move = usePlatformMoveQuote(walletId, false);
  const parsed = useParsed(route && route === t.begunRoute ? text : "", network);
  // Mixing: what its own form's check accepts, and nothing else.
  if (route === "coreToMixing") return parsed != null && t.flows.mix.accepted === text.trim() ? parsed : null;
  if (route === "platformToCore") return move.isError ? null : (move.data?.expectedDuffs ?? null);
  if (amountRoute === null || parsed === null) return null;
  const from = ROUTES[amountRoute].from;
  // A balance with no figure yet may hold less: nothing is promised of it.
  if (from === "shielded" && pools.shielded?.updating && pools.shielded.duffs === null) return null;
  const bound = sourceBound(from, pools);
  if (line.state.kind === "refused" || (parsed !== undefined && bound !== null && parsed > bound)) return null;
  if (line.state.kind !== "quoted") return parsed ?? null;
  const q = line.state.quote;
  return "expectedDuffs" in q ? q.expectedDuffs ?? creditsToDuffs(q.credits) : creditsToDuffs(q.credits);
}

function TransferForm({ t, pools, network, walletId, status }: { t: TransferModel; pools: Pools; network: NetworkInfo; walletId: string; status: ShieldedStatus | null }) {
  const balanceFmt = useBalanceAmount(network);
  const transactionFmt = useTransactionAmount(network);
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const compact = useCompact();
  const tr = useT();
  const keyless = useKeyless(walletId);
  const free = useCoinJoinFree(walletId, network, { moveInPlace: pools.mixed && pools.mixed.movable > 0 ? () => t.pick("from", "mixed", pools) : undefined, sheetsMounted: true });
  const routeNow = t.route;
  const receivePools = routeNow && routeNow !== "unsupported" && isCoreRoute(routeNow) ? withMixedPools(pools, t.includeMixed) : pools;
  const receive = useTransferReceive(t, routeNow, receivePools, walletId, network);
  if (t.awaitingDefault)
    return (
      <>
        <p className="sheet-text" role="status" data-testid="transfer-loading">
          {T.loading}
        </p>
        <div className="sheet-actions">
          <DashButton variant="tintedGray" size="large" data-testid="transfer-cancel" onClick={() => t.close()}>
            {T.cancel}
          </DashButton>
        </div>
      </>
    );
  if (defaultRoute(pools) === null && !pools.mixed)
    return (
      <>
        <p className="sheet-text" role="status" data-testid="transfer-unavailable">
          {noRouteText(pools)}
        </p>
        <div className="sheet-actions">
          <DashButton variant="filledBlue" size="large" data-testid="transfer-cancel" onClick={() => t.close()}>
            {SHIELDED_COPY.close}
          </DashButton>
        </div>
      </>
    );
  const route = t.route;
  const why = keyless ? tr("home.keysFirst") : route && route !== "unsupported" ? routeWhy(route, pools, t.flows) : null;
  const off = route === "platformToCore" && !routeActive(route, t.flows) ? platformToCoreOff(pools) : null;
  // On a route from the Dash wallet with mixed coins included, From and Max read both sets together.
  const shownPools = route && route !== "unsupported" && isCoreRoute(route) ? withMixedPools(pools, t.includeMixed) : pools;
  return (
    <>
      <TransferEndpoints t={t} pools={shownPools} fmt={balanceFmt} transactionFmt={transactionFmt} maskedTransactionFmt={() => shown.masked()} discreet={discreet} receive={receive} />
      {/* What is in CoinJoin, beside the action that frees it in place (free coins: From becomes Mixed). */}
      {compact && t.from === "core" && shownPools.coreGapCoinJoin && <CoinJoinFree text={shownPools.coreGapCoinJoin} onFree={keyless ? null : free.run} testId="transfer-coinjoin-free" />}
      {t.from === "mixed" ? (
        <MixedTransfer t={t} pools={pools} walletId={walletId} status={status} keyless={keyless} />
      ) : route === "unsupported" ? (
        <p className="field-hint" role="status" data-testid="transfer-unavailable">
          {unsupportedText(t.from, t.to, pools.shielded?.spendsOff)}
        </p>
      ) : off ? (
        <p className="field-hint" role="status" data-testid="transfer-mainnet-off">
          {off}
        </p>
      ) : route === "platformToCore" ? (
        <WholeBalanceForm t={t} pools={pools} why={why} network={network} walletId={walletId} />
      ) : route === "platformToShielded" && pools.shielded?.spendsOff ? (
        <p className="field-hint" role="status" data-testid="transfer-unavailable">
          {unsupportedText(t.from, t.to, true)}
        </p>
      ) : route === "coreToMixing" ? (
        <MixingStep>
          <MixAmountForm flow={t.flows.mix} walletId={walletId} network={network} coreDuffs={pools.mixCore ?? null} pending={pools.corePending} intro={MIX_AMOUNT_COPY.introTransfer} onStarted={t.closeAfterMixing()} onCancel={() => t.close()} />
        </MixingStep>
      ) : route ? (
        <AmountForm key={route} t={t} route={route} pools={shownPools} why={why} network={network} walletId={walletId} status={status} />
      ) : null}
    </>
  );
}

/** Keys that scroll what has focus: one pressed in the Mixing step's body outside its field is the user's scroll. */
const SCROLL_KEYS: ReadonlySet<string> = new Set(["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End", " "]);

/** The Mixing step. On a phone its Start is pinned over the keypad, as Continue is, so the Mix form's line under the
 * amount (what the mix may take, or why it cannot) is brought up over Start whenever it would be under it: as the step
 * lays out, as the keypad comes up and as the line changes, whatever height the line takes. */
function MixingStep({ children }: { children: ReactNode }) {

  const host = useRef<HTMLDivElement>(null);
  const keypad = useKeypad();
  useLayoutEffect(() => {
    const root = host.current;
    const body = root?.closest<HTMLElement>(".sheet-body");
    const line = root?.querySelector<HTMLElement>('[data-testid="mix-amount-line"]');
    const actions = root?.querySelector<HTMLElement>(".topup-form > .sheet-actions");
    const ends = root?.closest('[data-testid="transfer-body"]')?.querySelector<HTMLElement>(".transfer-ends");
    const from = ends?.querySelector<HTMLElement>('[data-testid="transfer-from"]');
    const row = root?.querySelector<HTMLElement>(".transfer-amount-row");
    if (!keypad || !root || !body || !line || !actions || !ends || !from || !row) return;
    // Picked from an amount route, the sheet keeps that route's height: the form is held that tall (CSS, so a line that
    // empties for a frame shrinks nothing), the room going over Start, and the line takes it as it grows, before the
    // sheet grows.
    const form = actions.parentElement!;
    const added = (name: string) => parseFloat(root.style.getPropertyValue(name)) || 0;
    const extra = (formHeights.get(body) ?? 0) - contentHeight(body);
    if (extra > 0.01) root.style.setProperty("--transfer-mix-form", `${form.getBoundingClientRect().height + extra}px`);
    const fit = () => {
      // Never held taller than the body can be (the keypad up since): where the hold is what makes the form that tall,
      // what would scroll comes off it. A line grown past it scrolls as it would.
      // To the fraction of a pixel: `scrollHeight` rounds, and a hold taken off a fraction too far shrinks the sheet.
      const over = contentHeight(body) - body.getBoundingClientRect().height;
      const held = added("--transfer-mix-form");
      if (over > 1 && held > 0 && form.getBoundingClientRect().height <= held + 0.5) root.style.setProperty("--transfer-mix-form", `${Math.max(0, held - over)}px`);
      const slack = added("--transfer-slack-above");
      const top = body.getBoundingClientRect().top;
      const at = (n: Element) => n.getBoundingClientRect().top - top + body.scrollTop;
      // How far the body scrolls for the line to end over pinned Start (the room between the body's top and Start's),
      // without the room added: as on the amount routes it stops only on a row's edge, never through From or To, and
      // the room that takes goes over the amount row.
      const want = Math.max(0, at(line) + line.offsetHeight - slack - (actions.getBoundingClientRect().top - top));
      const card = at(ends);
      // Tighter only as far as the amount routes go before their last step: the last takes From's caption, which must not
      // go as the Mix form's line grows.
      if (want > card + 1 && tighten(body, 3)) return fit();
      const stop = want <= card + 1 ? want : ([card + from.offsetHeight, card + ends.offsetHeight].find((edge) => edge >= want) ?? want);
      const room = stop - want;
      if (Math.abs(room - slack) > 0.5) root.style.setProperty("--transfer-slack-above", `${room}px`);
      if (Math.abs(body.scrollTop - stop) > 0.5) {
        body.scrollTop = stop;
        // Not laid out that far yet (a refusal's words still arriving): again on the next frame. Not for a stop between
        // two whole pixels, which WebKit cannot scroll to: asked again each frame, it never would.
        if (stop > body.scrollHeight - body.clientHeight + 0.5) {
          cancelAnimationFrame(frame);
          frame = requestAnimationFrame(fit);
        }
      }
    };
    let frame = 0;
    // A line that empties and refills within a frame (a new amount's words) can pull the body back with no size
    // change left to see: a scroll the user did not make fits again. One they make (a finger, a wheel, the body's
    // scroll bar, a scrolling key) stands until one of the step's boxes changes size, for as little as one change to the
    // page (the line under the amount empties and refills as an amount is read again).
    let user = false;
    const resized = () => {
      user = false;
      fit();
    };
    const touched = (e: Event) => {
      if (e.type === "pointerdown" && e.target !== body) return;
      if (e instanceof KeyboardEvent && (!SCROLL_KEYS.has(e.key) || (e.target instanceof Element && takesText(e.target)))) return;
      user = true;
    };
    const scrolled = () => {
      if (user) return;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(fit);
    };
    const inputs = ["pointerdown", "wheel", "touchmove", "keydown"] as const;
    const cover = swapCover(body, ends);
    fit();
    cover();
    // The form is held by CSS, and the scroll listener below fits again if the body is pulled back.
    const unwatch = watchSizes([line, actions, row, body, ends], () => (resized(), cover()));
    for (const type of inputs) body.addEventListener(type, touched, { passive: true });
    body.addEventListener("scroll", scrolled, { passive: true });
    body.addEventListener("scroll", cover, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      unwatch();
      for (const type of inputs) body.removeEventListener(type, touched);
      body.removeEventListener("scroll", scrolled);
      body.removeEventListener("scroll", cover);
      ends.removeAttribute("data-swap-covered");
      root.style.removeProperty("--transfer-slack-above");
      root.style.removeProperty("--transfer-mix-form");
    };
  }, [keypad]);
  if (!keypad) return children;
  return (
    <div ref={host} className="transfer-mixing-step">
      {children}
    </div>
  );
}

function MixedTransfer({ t, pools, walletId, status, keyless }: { t: TransferModel; pools: Pools; walletId: string; status: ShieldedStatus | null; keyless: boolean }) {
  const tr = useT();
  const b = useBackend();
  const mixed = pools.mixed;
  const shielded = t.to === "shielded";
  const shieldWait = shielded ? moveShieldWait(status) : null;
  const reason = keyless ? tr("home.keysFirst")
    : t.to === "platform" ? tr("transfer.mixedToPlatform")
    : shielded && !pools.shielded?.active ? SHIELDED_COPY.card.inactive
    : shielded && pools.shielded?.spendsOff ? SHIELDED_SPENDS_COPY.shieldIn
    : shieldWait?.why ?? (!mixed || (!mixed.movable && (shielded || !mixed.held)) ? tr("transfer.mixedUnavailable") : null);
  const proceed = () => {
    t.close();
    if (mixed?.movable) moveMixedFor(b, walletId).begin(shielded ? "shielded" : "wallet");
    else returnToCoreFor(b, walletId).begin();
  };
  return (
    <>
      <p className="sheet-text" data-testid={reason ? "transfer-unavailable" : undefined}>{reason ?? tr("transfer.mixedIntro")}</p>
      <StayingActions>
        <DashButton variant="tintedGray" size="large" data-testid="transfer-cancel" onClick={() => t.close()}>{T.cancel}</DashButton>
        <DashButton variant="filledBlue" size="large" data-testid="transfer-continue" disabled={reason !== null} onClick={proceed}>{T.continue}</DashButton>
      </StayingActions>
    </>
  );
}

/** The route above its own steps. */
function RouteHeader({ route }: { route: RouteId }) {
  const t = useT();
  return (
    <p className="transfer-route" data-testid="transfer-route">
      <span>{T.pools[ROUTES[route].from]}</span>
      <span aria-hidden="true"> → </span>
      <VisuallyHidden> {t("transfer.routeTo")} </VisuallyHidden>
      <span>{T.pools[ROUTES[route].to]}</span>
    </p>
  );
}

function Steps({ t, route, walletId, network, status, block }: { t: TransferModel; route: RouteId; walletId: string; network: NetworkInfo; status: ShieldedStatus | null; block: MoveBlock | null }) {
  switch (route) {
    case "coreToShielded":
    case "shieldedToCore":
    case "shieldedToPlatform":
      return <ShieldedBody hideNeeded={t.maskText[route] === t.flows.shielded.text} flow={t.flows.shielded} walletId={walletId} network={network} status={status} />;
    case "coreToPlatform":
      return <FundBody fromMax={t.maskText[route] === t.flows.fund.text} flow={t.flows.fund} walletId={walletId} network={network} />;
    case "platformToCore":
      return <MoveBody flow={t.flows.move} walletId={walletId} network={network} block={block} />;
    case "platformToShielded":
      return <PlatformShieldBody fromMax={t.maskText[route] === t.flows.platformShield.text} flow={t.flows.platformShield} walletId={walletId} network={network} />;
    case "coreToMixing":
      return null;
  }
}

/** The Shielded flow asks before it finishes a payment whose recipient was paid again since. */
const finishReviewed = ({ flows: { shielded } }: TransferModel) => shielded.step === "confirm" && shielded.request?.kind === "resume";

function TransferSheetDialog({
  t,
  pools,
  walletId,
  network,
  status,
  block,
  steps,
  route,
  here,
  stepName,
  body,
  mixing,
}: {
  t: TransferModel;
  pools: Pools;
  walletId: string;
  network: NetworkInfo;
  status: ShieldedStatus | null;
  block: MoveBlock | null;
  steps: RouteId | null;
  route: RouteId | "unsupported" | null;
  here: RouteId | null;
  stepName: string;
  body: React.RefObject<HTMLDivElement | null>;
  mixing: boolean;
}) {
  const tr = useT();
  const held = useCoreHeld(walletId);
  return (
    <Sheet title={finishReviewed(t) ? tr("pay.finish.title") : steps ? T.routeNames[steps] : T.title} width="small" testId="transfer-sheet" grants={[t.flows.fund.grants, t.flows.move.grants, t.flows.platformShield.grants, t.flows.shielded.grants]} onClose={() => t.close()} focusKey={useFocusKey(t, here, stepName)}>
      <div ref={body} className="transfer" data-testid="transfer-body" data-route={here ?? route ?? ""} data-view={steps ? "steps" : "form"}>
        <MovedGuard figure={held} words={pools.coreGapText ?? ""} />
        {!steps && !mixing && <RunningLines t={t} here={here} />}
        {mixing ? <p role="status" className="sheet-text">{tr("coinjoin.starting")}</p> : steps ? (
          <>
            {stepName !== "confirm" && !(steps === "coreToShielded" && t.flows.shielded.request?.kind === "resume" && t.flows.shielded.request.recipient) && <RouteHeader route={steps} />}
            <Steps t={t} route={steps} walletId={walletId} network={network} status={status} block={block} />
          </>
        ) : (
          <TransferForm t={t} pools={pools} network={network} walletId={walletId} status={status} />
        )}
      </div>
    </Sheet>
  );
}

/** The sheet's focus key: focus goes again to the sheet's first control (the amount) on a new route or step, and once
 * the default route is found, unless the user has put focus on the sheet's header (its ×) while it was being found.
 * What the user focused in the body (its Cancel) goes with the loading line, so focus moves on from there. */
function useFocusKey(t: TransferModel, here: RouteId | null, stepName: string): string {
  const waiting = useRef(false);
  const userPut = useRef(false);
  const kept = useRef<RouteId | null | undefined>(undefined);
  if (t.awaitingDefault) {
    waiting.current = true;
    kept.current = undefined;
  } else if (waiting.current) {
    waiting.current = false;
    if (userPut.current) kept.current = here;
  } else if (kept.current !== undefined && kept.current !== here) kept.current = undefined;
  useEffect(() => {
    if (!t.awaitingDefault) return;
    userPut.current = false;
    const sheet = document.querySelector('[data-testid="transfer-sheet"]');
    const put = (e: FocusEvent) => {
      const el = e.target as Element;
      if (sheet?.contains(el)) userPut.current = handlingUserEvent() && !!el.closest(".sheet-header");
    };
    document.addEventListener("focusin", put);
    return () => document.removeEventListener("focusin", put);
  }, [t.awaitingDefault]);
  const held = t.awaitingDefault || (kept.current !== undefined && kept.current === here);
  return `${held ? "default" : (here ?? "")}:${stepName}`;
}

/** How long the sheet waits for the balances that choose its first route. */
const OPENS_WITHIN_MS = 2_000;

/** Home's Transfer sheet; it also carries the passphrase sheets of the Platform routes. */
export function TransferSheet({ walletId, network }: { walletId: string; network: NetworkInfo }) {
  const tr = useT();
  const b = useBackend();
  const t = useModel(transferFor(b, walletId));
  const { shielded, fund, move, platformShield } = t.flows;
  useModel(shielded);
  useModel(fund);
  useModel(move);
  useModel(platformShield);
  const mixing = useModel(t.flows.mix).busy;
  const hold = usePlatformHold(walletId, move);
  const pools = useTransferPools(walletId, network, hold, t.open && t.route === "coreToMixing");
  const status = useShieldedStatus(walletId).data ?? null;
  const { block } = hold;
  // A balance that stays unread holds the sheet back for a moment only: it opens, and the balance's row says so.
  const late = useLongWait(t.awaitingDefault, OPENS_WITHIN_MS);
  const settled = defaultRoute(pools);
  const defaultHere = settled === undefined && late ? "coreToShielded" : settled;
  const mainnet = network.kind === "mainnet";
  useEffect(() => t.setMainnet(mainnet), [t, mainnet]);
  // A remembered or direct Mixing route can outlive the setting that made it available. Once the
  // setting read is definite, leave that vanished destination before rendering its form.
  useLayoutEffect(() => {
    if (pools.toMixing !== false || t.route !== "coreToMixing" || t.flows.mix.busy) return;
    t.leaveMixing(pools);
  }, [pools, t, t.flows.mix.busy, t.route]);
  // Before the sheet is painted: with the balances read, it opens on the route's form, not the loading line.
  useLayoutEffect(() => t.settleDefault(defaultHere), [t, t.awaitingDefault, defaultHere]);
  // After a pick the picked item is gone: focus goes to the amount when the route can run, else back
  // to that end's button (after the sheet's own move to its first control).
  const body = useRef<HTMLDivElement>(null);
  const picked = t.picked;
  useEffect(() => {
    if (!picked) return;
    const el = body.current;
    (el?.querySelector<HTMLElement>("[data-autofocus]:not(:disabled)") ?? el?.querySelector<HTMLElement>(`[data-testid="transfer-${picked.end}"]`))?.focus();
  }, [picked]);
  const grants = (
    <>
      <GrantSheet grants={fund.grants} />
      <GrantSheet grants={move.grants} />
      <GrantSheet grants={platformShield.grants} />
    </>
  );
  // Mounted in the same place whether the sheet shows or not: Return to wallet beside From's CoinJoin figure opens
  // them over the sheet, which keeps what was typed, and a sheet already open stays as it is when Transfer shows or hides.
  const coinJoinSheets = (
    <>
      <MoveMixedSheet flow={moveMixedFor(b, walletId)} network={network} />
      <ReturnToCoreSheet flow={returnToCoreFor(b, walletId)} network={network} />
    </>
  );
  if (!t.shown) return <>{null}{grants}{coinJoinSheets}</>;

  const steps = t.stepFlow();
  const route = t.route;
  const here = steps ?? (route && route !== "unsupported" ? route : null);
  const stepName = steps === null ? "form" : steps === "coreToPlatform" ? fund.step : steps === "platformToCore" ? move.step : steps === "platformToShielded" ? platformShield.step : shielded.displayStep;
  return (
    <>
      <SheetErrorBoundary
        scope="sheet:transfer"
        resetKeys={[walletId, here ?? route ?? "", stepName]}
        message={tr("app.errorBoundary.transferMessage")}
        primaryAction={{
          label: tr("app.errorBoundary.checkActivity"),
          testId: "sheet-error-activity",
          onClick: () => {
            t.hideAfterError();
            openActivity();
          },
        }}
        onReload={null}
        onClose={() => t.hideAfterError()}
      >
        <TransferSheetDialog
          t={t}
          pools={pools}
          walletId={walletId}
          network={network}
          status={status}
          block={block}
          steps={steps}
          route={route}
          here={here}
          stepName={stepName}
          body={body}
          mixing={mixing}
        />
      </SheetErrorBoundary>
      {grants}
      {coinJoinSheets}
    </>
  );
}
