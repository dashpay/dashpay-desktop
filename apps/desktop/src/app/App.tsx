import { useRatesDefault } from "../fiat/consent";
import { useQueryClient } from "@tanstack/react-query";
import { useReturnCover } from "./returnCover";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { watchPresses, watchScrolled } from "./press";
import { hasCode, type Backend } from "../api/backend";
import { errorMessage } from "../api/errorText";
import type { TxRow, WalletSummary } from "../api/generated/types";
import { useLaunch } from "./launch";
import { askNotificationsOnce } from "./notifyPermission";
import { closeWalletGate, forgetWalletContent, lockGeneration, lockUnconfirmed, useWalletGateClosed, walletGateClosed } from "../api/lockGate";
import { useTrezorPrompt } from "../api/trezorPrompt";
import { isFirstRun, networkOpenAllowed, useBackend, useDashPayShell, useHistoryGapReads, useLockStatus, useNetworkChoice, useOpenNetwork, useRestoreStatus, useSyncStatus, useWalletDashPayInfoMap, useWallets } from "../api/queries";
import { showSyncForWallet } from "../api/syncDisplay";
import { useSyncItems } from "../api/syncItems";
import { DashButton, DashLogo } from "../components/basics";
import { ErrorBoundary, PopoverErrorFallback, ScreenErrorFallback, SheetErrorBoundary } from "../components/ErrorBoundary";
import { EMPTY, walletListGate, walletReadyToOpen } from "../components/emptyStates";
import { EmptyState, LoadingState } from "../components/history";
import { SwitchingCard } from "../components/networkPicker";
import { focusIsLost, placeFocus, SheetLayer, useLayeredSheet } from "../components/sheet";
import { giveWay } from "../components/sheetExit";
import { routeScanned } from "./scanRoute";
import { chipState, Sidebar, sidebarJoins, StatusBar, Toolbar } from "../components/shell";
import { CompactTopBar, MoneySheet, TabBar } from "../components/compactShell";
import { barSync } from "../format/syncItems";
import { useCompact } from "./layout";
import { usePageStack } from "./navigation";
import { DownloadQuestion } from "../components/DownloadQuestion";
import { showShellToast, ToastHost } from "../components/toast";
import { useScanOpen } from "../components/scanOpen";
import { TrezorPromptHost } from "../components/TrezorPrompt";
import { bootAgain, takeSwitchNote } from "../network/switch";
import { LockScreen, UnlockSheet } from "../screens/LockScreen";
import { Onboarding } from "../screens/Onboarding";
import { PreReleaseNotice } from "../screens/PreReleaseNotice";
import { StorageInUseScreen, StoreNotPrivateScreen, StoreRefusalScreen, StoreRestoreScreen, StoreRetryScreen } from "../screens/StoreRefusal";
import { walletConnectNetworkSupported, walletConnectPlatformSupported } from "../walletconnect/model";
import { ReceivedToaster } from "../screens/notifications/Received";
import { unreadReceived, useReceived } from "../payments/received";
import { AboutSheet, OpenUriSheet } from "../screens/ShellDialogs";
import { rowSource } from "../history/sourceRows";
import { useDisplay } from "../format/display";
import { useStatusRegistration } from "../dashpay/queries";
import { useRegistrationAlert } from "../dashpay/alerts";
import { PictureScope, usePictureScopeValue } from "../dashpay/profileQueries";
import { useMasternodesItem } from "../governance/queries";
import { resetMasternodeKeysQueries, resetNotificationsPopoverQueries, resetScreenQueries, resetSyncSheetQueries, resetTxDetailQueries } from "./retryQueries";
import { useSavedLinksOffer } from "./savedLinksOffer";
import { focusPage, useShellBridge } from "./shellBridge";
import { useVaultLockGuard } from "./vaultLockGuard";
import { openFailure, type OpenFailure } from "./openFailure";
import { launchReady, mark } from "./startup";
import { UNLOCK_COVER_MS, useHomeDrawnAt } from "./unlockCover";
import { useDeviceUnlock } from "./useDeviceUnlock";
import {
  preloadScreens,
  AppConnectSheet,
  AppSignSheet,
  CoinJoinPage,
  ContactsPage,
  DexPage,
  ExplorePage,
  ForgotPassphraseSheet,
  GovernanceStatusItem,
  JoinDashPayPage,
  MarketplacePage,
  MasternodeKeysSheet,
  MasternodesPage,
  MorePage,
  MyProfilePage,
  NotificationsPage,
  NotificationsPopover,
  Overview,
  PendingTransfersDriver,
  PayPage,
  ReceivePage,
  RecoveryPhraseSheet,
  SavedLinksSheet,
  ScanScreen,
  SettingsPage,
  SourceDetailSheet,
  StartOverSheet,
  SyncSheet,
  ToolsPage,
  Transactions,
  TxDetailSheet,
  UnsentSheet,
  UpdateRestartNotice,
  WalletConnectPage,
} from "./lazyScreens";
import { useThemeAttribute } from "./theme";
import { useStatusBarAppearance } from "./statusBar";
import { usePhraseBackupMigration } from "./phraseBackup";
import { t, useLanguageAttributes, useT } from "../i18n";
import { savePrefs } from "../settings/prefs";
import { updatesModel, useAutomaticUpdateCheck } from "../settings/updates";
import { useModel } from "../onboarding/model";
import { clearWelcomeIntent } from "../onboarding/welcomeIntent";
import { KeptPage } from "./KeptPage";
import { usePhoneMixingGuard } from "../coinjoin/phoneGuard";
import { navigate, switchWallet, ui, useCapturesOff, useUi, type Route } from "./ui";
import { unsentRead, useUnsent } from "../screens/pay/unsent";
import { LostPinSheet } from "../screens/settings/LostPinSheet";
import { useCtxPaymentRetry } from "../screens/giftCards/useCtxPaymentRetry";

const closeDialog = () => ui.set({ dialog: null, recoveryWallet: null, recoveryBackup: false, mnKeysRole: null });
const closeOnboarding = () => ui.set({ onboarding: false });
const closeForgot = () => ui.set({ forgotPassphrase: false });
const closeStartOver = () => ui.set({ startOver: false });
const closeConnect = () => {
  const { appConnectQueue, appSign, appSignQueue } = ui.get();
  const [nextConnect = null, ...restConnect] = appConnectQueue;
  if (nextConnect) {
    ui.set({ appConnect: nextConnect, appConnectQueue: restConnect });
  } else if (appSign === null && appSignQueue.length > 0) {
    const [nextSign, ...restSign] = appSignQueue;
    ui.set({ appConnect: null, appSign: nextSign, appSignQueue: restSign });
  } else {
    ui.set({ appConnect: null });
  }
};
const closeSign = () => {
  const { appSignQueue, appConnect, appConnectQueue } = ui.get();
  const [nextSign = null, ...restSign] = appSignQueue;
  if (nextSign) {
    ui.set({ appSign: nextSign, appSignQueue: restSign });
  } else if (appConnect === null && appConnectQueue.length > 0) {
    const [nextConnect, ...restConnect] = appConnectQueue;
    ui.set({ appSign: null, appConnect: nextConnect, appConnectQueue: restConnect });
  } else {
    ui.set({ appSign: null });
  }
};

export { LaunchContext, useLaunch } from "./launch";

/** Splash (UX-SPEC §4.2) while the engine opens the network, or its error, with a retry unless the file is from a newer
 * build (DP3-04b D35). A refused store, a restore that stopped the open, an upgrade that stopped on the machine, a
 * data folder others can change and a store still held have their own screens instead. */
function Splash({ error, retrying, onRetry }: { error: OpenFailure | null; retrying: boolean; onRetry: () => void }) {
  const tr = useT();
  if (error?.kind === "notPrivate") return <StoreNotPrivateScreen notPrivate={error.notPrivate} onReopen={onRetry} retrying={retrying} />;
  if (error?.kind === "refused") return <StoreRefusalScreen refusal={error.refusal} onReopen={onRetry} retrying={retrying} />;
  if (error?.kind === "restore") return <StoreRestoreScreen restore={error.restore} onReopen={onRetry} retrying={retrying} />;
  if (error?.kind === "retry") return <StoreRetryScreen retrying={retrying} />;
  if (error?.kind === "inUse") return <StorageInUseScreen retryable={error.retryable} retrying={retrying} onRetry={onRetry} />;
  return (
    <div className="splash" data-testid="splash">
      <DashLogo className="splash-logo" />
      {error ? (
        <>
          <p className="splash-error" role="alert">
            {error.text}
          </p>
          {error.retry && (
            <DashButton variant="tintedBlue" onClick={onRetry}>
              {tr("app.tryAgain")}
            </DashButton>
          )}
        </>
      ) : (
        <>
          <span className="splash-bar" aria-hidden="true" />
          <p className="splash-text" role="status">
            {tr("app.loadingWallet")}
          </p>
        </>
      )}
    </div>
  );
}

type WalletList = ReturnType<typeof useWallets>;

/** The window's wallet as the shell shows it: its pages, toolbar, sidebar, status bar and the
 * transaction sheet. Mounted only while the vault is not locked: the lock screen stands in
 * its place, and what it read goes with it (`forgetWalletContent`). */
function WalletChrome({
  wallets,
  wallet,
  walletsLoading,
  walletsError,
  sheet,
  inert,
  layerInert,
  veiled,
  canLock,
  onLock,
}: {
  wallets: WalletList;
  wallet: WalletSummary | undefined;
  walletsLoading: ReactNode;
  walletsError: ReactNode;
  sheet: boolean;
  inert: boolean;
  layerInert: boolean;
  /** Under the lock screen just after an unlock: drawn, but neither seen, reachable nor read out. */
  veiled: boolean;
  canLock: boolean;
  onLock: () => void;
}) {
  const tr = useT();
  const launch = useLaunch();
  const client = useQueryClient();
  const { network } = launch;
  const unitName = useDisplay(network).name;
  const route = useUi((s) => s.route);
  const activityLinks = useUi((s) => s.activityLinks);
  // Explore (Where to Spend, Gift cards, ATMs, Buy Dash) is always offered. Opening it starts the
  // merchant directory's download and turns on the gift-card providers that need no account, with no
  // question asked, on every platform (owner ruling).
  const explore = true;
  const walletConnect = useUi((s) => walletConnectPlatformSupported() && walletConnectNetworkSupported(network.kind) && s.prefs.walletConnectNetworks.includes(network.dirName));
  const detail = useUi((s) => s.detail);
  const lock = useLockStatus();
  const sync = useSyncStatus();
  useHistoryGapReads(sync.raw?.running === true, (wallets.data ?? []).map((w) => `${w.walletId}:${w.birthHeight}`).join(","));
  const dashpay = useDashPayShell(wallet?.walletId);
  const walletDashPay = useWalletDashPayInfoMap((wallets.data ?? []).map((w) => w.walletId));
  usePhoneMixingGuard((wallets.data ?? []).filter((w) => !w.watchOnly).map((w) => w.walletId));
  const registration = useStatusRegistration(wallet?.walletId, dashpay.status);
  useRegistrationAlert(wallet?.walletId, dashpay.status, dashpay.main?.names);
  useCtxPaymentRetry(wallet?.walletId, network.dirName);
  const open = (row: TxRow) => ui.set({ detail: row.txid });

  const masternodesItem = useMasternodesItem(wallet?.walletId ?? null);
  const syncItems = useSyncItems(wallet?.walletId ?? null);
  useEffect(() => {
    if (route === "masternodes" && masternodesItem.settled && !masternodesItem.shown) navigate("home");
  }, [route, masternodesItem.settled, masternodesItem.shown]);
  useEffect(() => {
    if (route === "walletConnect" && !walletConnect) navigate("home");
  }, [route, walletConnect]);
  const hasWallet = wallet !== undefined;
  const gateClosed = useWalletGateClosed();
  const onboardingOpen = useUi((s) => s.onboarding);
  useEffect(() => {
    if (route === "receive" && hasWallet && !gateClosed && !lockUnconfirmed() && !onboardingOpen) void askNotificationsOnce();
  }, [route, hasWallet, gateClosed, onboardingOpen]);

  const walletsBlocked =
    walletsLoading ??
    (walletsError && (
      <main className="page" data-testid="page-wallets-error">
        <div className="page-column">{walletsError}</div>
      </main>
    ));
  const walletRoute = (r: Route) => r === "home" || r === "activity" || r === "pay" || r === "receive" || r === "swap" || r === "contacts" || r === "notifications" || r === "joinDashPay" || r === "profile" || r === "coinJoin" || r === "masternodes" || r === "explore" || r === "marketplace" || r === "walletConnect";
  const screen = (r: Route): ReactNode => {
    if (r === "tools") return <ToolsPage wallet={wallet ?? null} wallets={wallets.data ?? []} network={network} noWallet={walletsLoading ?? walletsError} />;
    if (r === "settings") return <SettingsPage network={network} activeWalletId={wallet?.walletId ?? null} />;
    if (!walletRoute(r)) return null;
    // What stands in for a wallet page belongs to the shown route only.
    if (walletsBlocked || !wallet) {
      if (r !== route) return null;
      if (walletsBlocked) return walletsBlocked;
      return (
        <main className="page" data-testid="page-no-wallet">
          <div className="page-column">
            <EmptyState testId="no-wallet" art={EMPTY.wallet.art} title={EMPTY.wallet.title} message={EMPTY.wallet.message} />
          </div>
        </main>
      );
    }
    // Wallet pages start over for another wallet: no address, filter or form state of the last one
    // survives a switch (U-03 D24). Pay keys its form inside (Routes.tsx). An entry that opens a fresh
    // Activity starts the whole page over, its scroll position too.
    if (r === "home") return <Overview key={wallet.walletId} walletId={wallet.walletId} network={network} onOpen={open} />;
    if (r === "pay") return <PayPage walletId={wallet.walletId} network={network} />;
    if (r === "receive") return <ReceivePage key={wallet.walletId} walletId={wallet.walletId} network={network} />;
    if (r === "swap") return <DexPage key={`${network.dirName}:${wallet.walletId}`} wallet={wallet} network={network} />;
    if (r === "contacts") return <ContactsPage key={wallet.walletId} walletId={wallet.walletId} network={network} />;
    if (r === "notifications") return <NotificationsPage key={wallet.walletId} walletId={wallet.walletId} network={network} />;
    if (r === "joinDashPay") return <JoinDashPayPage key={wallet.walletId} walletId={wallet.walletId} network={network} />;
    if (r === "profile") return <MyProfilePage key={wallet.walletId} walletId={wallet.walletId} network={network} />;
    if (r === "explore") return <ExplorePage key={`${network.dirName}:${wallet.walletId}`} wallet={wallet} network={network} />;
    if (r === "marketplace") return <MarketplacePage key={wallet.walletId} walletId={wallet.walletId} network={network} />;
    if (r === "walletConnect") return walletConnect ? <WalletConnectPage key={`${network.dirName}:${wallet.walletId}`} wallet={wallet} network={network} /> : null;
    if (r === "coinJoin") return <CoinJoinPage key={wallet.walletId} walletId={wallet.walletId} network={network} />;
    // Hidden while Show Masternodes is Off, or Auto finds nothing (MG-00 D1, D2): the effect above
    // sends a link or a menu that opened it home. The page stays while Auto has no answer yet.
    if (r === "masternodes" && (masternodesItem.shown || !masternodesItem.settled)) return <MasternodesPage key={wallet.walletId} wallet={wallet} network={network} />;
    if (r === "masternodes") return r === route ? <Overview key={wallet.walletId} walletId={wallet.walletId} network={network} onOpen={open} /> : null;
    return <Transactions key={`${wallet.walletId}:${activityLinks}`} walletId={wallet.walletId} network={network} onOpen={open} />;
  };
  // Every page opened stays mounted, hidden, so leaving one and coming back finds it as it was.
  // A page not kept starts over when opened; Pay as it did before pages were kept, with no payee,
  // link or coins.
  const dropPage = (r: Route) => {
    setKept((k) => ({ ...k, routes: k.routes.filter((p) => p !== r) }));
    if (r === "pay") ui.set({ payPrefill: null, payRequest: null, payCoins: null, payContact: null, payWallet: null });
  };
  // Another wallet's pages are not kept (U-03 D24).
  const keptFor = wallet?.walletId ?? null;
  const [kept, setKept] = useState<{ wallet: string | null; routes: Route[] }>({ wallet: keptFor, routes: [] });
  const sameWallet = kept.wallet === keptFor ? kept.routes : kept.routes.filter((r) => !walletRoute(r));
  const pages = sameWallet.includes(route) ? sameWallet : [...sameWallet, route];
  if (pages !== kept.routes || kept.wallet !== keptFor) setKept({ wallet: keptFor, routes: pages });


  // The bell's popover once the main identity is known; before that the bell opens its page.
  const main = dashpay.main?.identity;
  // The bell's badge: DashPay events not seen, and payments that arrived and were not.
  const receivedUnread = unreadReceived(useReceived(wallet?.walletId));
  const unread = receivedUnread > 0 ? (dashpay.unread ?? 0) + receivedUnread : dashpay.unread;
  const bellOwner = wallet && main ? `${wallet.walletId}:${main}` : undefined;
  const bellPanel =
    wallet && main
      ? (id: string, close: (o?: { refocus?: boolean }) => void) => (
          <ErrorBoundary
            scope="popover:notifications"
            resetKeys={[bellOwner]}
            fallback={({ error, componentStack, reset }) => (
              <PopoverErrorFallback
                id={id}
                title={tr("notifications.title")}
                scope="popover:notifications"
                error={error}
                componentStack={componentStack}
                onReload={() => {
                  resetNotificationsPopoverQueries(client, wallet.walletId, main);
                  reset();
                }}
                onClose={close}
              />
            )}
          >
            <NotificationsPopover key={bellOwner} walletId={wallet.walletId} identity={main} network={network} id={id} close={close} />
          </ErrorBoundary>
        )
      : undefined;
  const joined = !sidebarJoins(dashpay.status);
  const [layer, setLayer] = useState<HTMLDivElement | null>(null);
  // Below the compact width a top bar and a tab bar stand in for the toolbar, sidebar and status bar
  // (components/compactShell.tsx); the pages are the same.
  const compact = useCompact();
  const more = useUi((s) => s.more) && compact;
  const pageStackNow = usePageStack();
  const stackDepth = pageStackNow.length;
  // A page opened from More stays in More's tab and keeps the bar, as a tab's pages do on a phone; a
  // flow opened from Home (Send, Receive) has the screen to itself.
  const showsTabBar = stackDepth === 1 || pageStackNow[0] === "more";
  const [money, setMoney] = useState(false);
  const scanning = useUi((s) => s.scanner);
  const backend = useBackend();
  useEffect(() => {
    if (!compact) {
      setMoney(false);
      if (ui.get().scanner) ui.set({ scanner: false });
    }
  }, [compact]);
  // A lock takes the page down: the camera does not come back on its own after the unlock.
  useEffect(() => () => ui.set({ scanner: false }), []);
  // Prices in local currency are on by default (fiat/consent.tsx): saved once, nothing asks.
  useRatesDefault(network, !!wallet);
  const chip = chipState(dashpay.status, dashpay.main, registration);
  const layerRef = useRef<HTMLDivElement | null>(null);
  const layerSet = useCallback((el: HTMLDivElement | null) => {
    layerRef.current = el;
    setLayer(el);
  }, []);
  const slot = useRef<HTMLDivElement | null>(null);
  return (
    <>
      {/* The wallet finishes its transfers on their way, whatever screen shows. */}
      {wallet && <PendingTransfersDriver key={wallet.walletId} walletId={wallet.walletId} />}
      {/* Behind a sheet the shell takes no focus and is hidden from assistive tech. */}
      <div className="app-chrome" inert={inert || veiled} aria-hidden={veiled || undefined} data-veiled={veiled || undefined}>
        <SheetLayer.Provider value={layer}>
          {compact ? (
            <CompactTopBar wallets={wallets.data ?? []} wallet={wallet} chip={chip} walletDashPay={walletDashPay} unread={unread} />
          ) : (
            <Toolbar
              wallets={wallets.data ?? []}
              wallet={wallet}
              chip={chip}
              walletDashPay={walletDashPay}
              unread={unread}
              canLock={canLock}
              onLock={onLock}
              bellPanel={bellPanel}
              bellOwner={bellOwner}
            />
          )}
          <div className="app-body">
            {!compact && <Sidebar trezor={wallet?.trezor} joined={joined} requests={dashpay.requests} masternodes={masternodesItem} explore={explore} walletConnect={walletConnect} />}
            <div className="app-pages" ref={slot} />
            {/* The compact layout's More hub covers the route, which stays kept beneath it. */}
            {more && (
              <div className="app-pages">
                <div className="app-page">
                  <ErrorBoundary
                    scope="screen:more"
                    resetKeys={[wallet?.walletId ?? null]}
                    fallback={({ error, componentStack, reset }) => (
                      <ScreenErrorFallback
                        scope="screen:more"
                        error={error}
                        componentStack={componentStack}
                        onReload={() => {
                          resetScreenQueries(client, route, wallet?.walletId);
                          reset();
                        }}
                        onGoHome={() => {
                          reset();
                          navigate("home");
                        }}
                      />
                    )}
                  >
                    <MorePage
                      wallet={wallet}
                      chip={chip}
                      joined={joined}
                      explore={explore}
                      walletConnect={walletConnect}
                      masternodes={masternodesItem}
                      canLock={canLock}
                      onLock={onLock}
                      mixingOnly={lock.data?.state === "unlockedMixingOnly"}
                      syncText={barSync(sync.data, syncItems).text}
                    />
                  </ErrorBoundary>
                </div>
              </div>
            )}
            {compact ? (
              showsTabBar && <TabBar joined={joined} requests={dashpay.requests} moreBadge={masternodesItem.shown ? masternodesItem.badge : 0} onMoney={() => setMoney(true)} />
            ) : (
            <StatusBar
              sync={sync.data}
              items={syncItems}
              lock={lock.data}
              unitName={unitName}
              hd={wallet?.hd ?? false}
              trezor={wallet?.trezor}
              onUnlock={() => ui.set({ dialog: "unlock" })}
              onSync={() => ui.set({ dialog: "sync" })}
              governance={
                wallet && masternodesItem.shown ? (
                  <ErrorBoundary scope="status:governance" resetKeys={[wallet.walletId]} fallback={() => null}>
                    <GovernanceStatusItem key={wallet.walletId} walletId={wallet.walletId} />
                  </ErrorBoundary>
                ) : null
              }
            />
            )}
          </div>
          {money && compact && wallet && <MoneySheet walletId={wallet.walletId} mainnet={network.kind === "mainnet"} onClose={() => setMoney(false)} />}
          {scanning && compact && wallet && <ScanScreen onCodes={(texts) => routeScanned(backend, network.dirName, texts)} onClose={() => ui.set({ scanner: false })} />}
        </SheetLayer.Provider>
      </div>
      {/* Sheets opened inside the shell (Pay, Receive): above it, below onboarding, which covers it (U-02 D31). */}
      <div className="sheet-layer" ref={layerSet} inert={layerInert || veiled} aria-hidden={veiled || undefined} data-veiled={veiled || undefined} />
      {/* Pages render into their own boxes, which only the shown one has in the document. */}
      {pages.map((r) => (
        <KeptPage key={r} shown={r === route && !more} slot={slot} layer={layerRef} onDrop={() => dropPage(r)}>
          <ErrorBoundary
            scope={`screen:${r}`}
            resetKeys={[r === route, wallet?.walletId ?? null]}
            fallback={({ error, componentStack, reset }) => (
              <ScreenErrorFallback
                scope={`screen:${r}`}
                error={error}
                componentStack={componentStack}
                onReload={() => {
                  resetScreenQueries(client, r, wallet?.walletId);
                  reset();
                }}
                onGoHome={
                  r === "home"
                    ? undefined
                    : () => {
                        reset();
                        navigate("home");
                      }
                }
              />
            )}
          >
            {screen(r)}
          </ErrorBoundary>
        </KeptPage>
      ))}
      {sheet && (
        <SheetErrorBoundary
          scope={rowSource({ txid: detail! }) ? "sheet:sourceDetail" : "sheet:txDetail"}
          resetKeys={[wallet!.walletId, detail]}
          onReload={() => resetTxDetailQueries(client, wallet!.walletId, detail!)}
          onClose={() => ui.set({ detail: null })}
        >
          {rowSource({ txid: detail! }) ? (
            <SourceDetailSheet key={`${wallet!.walletId}:${detail}`} walletId={wallet!.walletId} txid={detail!} network={network} />
          ) : (
            <TxDetailSheet key={`${wallet!.walletId}:${detail}`} walletId={wallet!.walletId} txid={detail!} network={network} />
          )}
        </SheetErrorBoundary>
      )}
    </>
  );
}

function Shell() {
  const tr = useT();
  const backend = useBackend();
  const client = useQueryClient();
  const launch = useLaunch();
  const { network } = launch;
  const detail = useUi((s) => s.detail);
  const dialog = useUi((s) => s.dialog);
  const recoveryWallet = useUi((s) => s.recoveryWallet);
  const recoveryBackup = useUi((s) => s.recoveryBackup);
  const mnKeysRole = useUi((s) => s.mnKeysRole);
  const walletId = useUi((s) => s.walletId);
  const [lastWalletId, setLastWalletId] = useState<string | null>(() => {
    try {
      return localStorage.getItem(`dashpay.last-wallet:${network.dirName}`);
    } catch {
      return null;
    }
  });
  const discreet = useUi((s) => s.discreet);
  const addWallet = useUi((s) => s.onboarding);
  const wiping = useUi((s) => s.wiping);
  const startOver = useUi((s) => s.startOver);
  // Either sheet that starts on the lock screen and stays over the open wallet.
  const forgot = useUi((s) => s.forgotPassphrase || s.startOver);
  const secretShown = useCapturesOff();
  // The first-run notice stays up until it is dismissed; the save that keeps it dismissed may
  // fail (the notice then shows again next start), so it does not wait for it.
  const noticeSaved = useUi((s) => s.prefs.preReleaseNoticeDismissed);
  const [noticeClosed, setNoticeClosed] = useState(false);
  const notice = !noticeSaved && !noticeClosed;
  const lock = useLockStatus();
  // Closed until a status says the vault is not locked, and from the lock's event until a status
  // read says so again (api/lockGate.ts). Before the first status there is nothing to show.
  const locked = useWalletGateClosed();
  // A sheet leaving as the wallet locks goes at once, not under the lock screen (components/sheetExit.ts).
  useLayoutEffect(() => {
    if (locked) giveWay();
  }, [locked]);
  // Whether the open wallet is device-protected, read as the vault's state changes, so a passphrase
  // prompt knows it as it opens: it shows the passphrase field or the device's button, never the
  // one and then the other (components/passphrase.tsx).
  const deviceUnlock = useDeviceUnlock();
  // Unlocked at launch on a page other than Home (a link): its frame is ready once it has drawn.
  // Home says so itself (Overview).
  const atHome = useUi((s) => s.route === "home");
  // A phone's More is drawn over the page the route names (WalletChrome).
  const compactLayout = useCompact();
  const moreOpen = useUi((s) => s.more) && compactLayout;
  useEffect(() => {
    if (locked || atHome) return;
    const t = setTimeout(launchReady, 250);
    return () => clearTimeout(t);
  }, [locked, atHome]);
  const lockShown = lock.data?.state === "locked";
  // From the lock screen's unlock (`at`) until Home is drawn (app/unlockCover.ts): `open` once the
  // gate opened. The gate may open before the unlock's answer: an attempt under way (`trying`) then
  // starts it. A lock after the gate opened ends it, and the lock screen starts over (`lockKey`).
  const [opening, setOpening] = useState<{ at: number; open: boolean } | null>(null);
  const [trying, setTrying] = useState(false);
  const [lockKey, setLockKey] = useState(0);
  // Each opening of the gate retires the unlocks begun before it: their late answers count for nothing.
  const gateOpens = useRef(0);
  const wasLocked = useRef(locked);
  if (wasLocked.current && !locked) gateOpens.current += 1;
  wasLocked.current = locked;
  if (!locked && trying) {
    setTrying(false);
    if (!opening) setOpening({ at: performance.now(), open: true });
  }
  if (opening && !opening.open && !locked) setOpening({ ...opening, open: true });
  if (opening?.open && locked) {
    setOpening(null);
    setLockKey((k) => k + 1);
  }
  // The gate dropped the wallet's queries as it closed; anything a view still mounted then asked
  // for goes too, now that the views are gone.
  useLayoutEffect(() => {
    if (locked) forgetWalletContent(client);
  }, [client, locked]);
  // Read once the vault is not locked; the shell holds no wallet until then.
  const wallets = useWallets(!locked);
  // Each wallet's recovery-phrase backup is dw-app's record: the old local flag goes over once.
  usePhraseBackupMigration(locked ? undefined : wallets.data);
  // Platform's refusals read the session's platformOff from it, on whatever page (api/platformHold.ts).
  useRestoreStatus(!locked);
  const wallet = locked ? undefined : (wallets.data?.find((w) => w.walletId === (walletId ?? lastWalletId)) ?? wallets.data?.[0]);
  useLayoutEffect(() => {
    if (wallet?.walletId) showSyncForWallet(backend, wallet.walletId);
  }, [backend, wallet?.walletId]);
  useEffect(() => {
    if (!wallet?.walletId) return;
    setLastWalletId(wallet.walletId);
    try {
      localStorage.setItem(`dashpay.last-wallet:${network.dirName}`, wallet.walletId);
    } catch {
      // Some webviews disable storage. The in-memory value still covers this session.
    }
  }, [network.dirName, wallet?.walletId]);
  // Back from the lock screen, once the page is there again, focus lands on its title, as a link
  // or a menu leaves it.
  const backFromLock = useRef(false);
  useEffect(() => {
    if (locked && lockShown) backFromLock.current = true;
    else if (!locked && !opening && backFromLock.current && wallet) {
      backFromLock.current = false;
      // A sheet that opened under the lock screen as it went could not take focus then: it takes it now.
      const sheet = [...document.querySelectorAll<HTMLElement>('[aria-modal="true"]')].at(-1);
      if (focusIsLost()) {
        if (sheet) placeFocus(sheet, { current: null });
        else focusPage();
      }
    }
  }, [locked, lockShown, wallet, opening]);

  const lockGuard = useVaultLockGuard();
  const canLock = lock.data?.encrypted === true && !locked;
  const lockNow = () => {
    if (!canLock) return;
    if (lockGuard) {
      void lockGuard.lockNow("manual");
      return;
    }
    // Fallback when Shell renders without the root guard (for example in isolated tests).
    const since = lockGeneration();
    backend.lock().then(
      () => closeWalletGate(client, since),
      (e) => showShellToast(t("app.lockFailed", { error: errorMessage(e) })),
    );
  };
  useShellBridge(backend, network.dirName, launch.selftestLinkTrace, lockGuard ? null : lockNow);
  useShellProtection(backend, discreet, canLock, secretShown);

  // Onboarding (U-02 D1): a network without a wallet opens it, and it stays open until its
  // Done. The lock screen replaces it, and drops what it held: Add Wallet… closes, the first
  // wallet's flow starts again at Welcome once unlocked.
  const gate = locked ? "loading" : walletListGate(wallets);
  const noWallet = gate === "empty";
  const walletsError = gate === "error" ? <EmptyState testId="wallets-error" title={tr("app.walletsFailed")} message={errorMessage(wallets.error)} /> : null;
  const walletsLoading = gate === "loading" ? <LoadingState testId="wallets-loading" text={tr("app.loadingWallet")} /> : null;
  // A wipe in progress holds it back until the vault is gone or its failure was seen (U-04 D33).
  const onboarding = !locked && !wiping && (addWallet || noWallet);
  const drawnAt = useHomeDrawnAt();
  // Home waits only while it is the page on top: More over it (a phone) is drawn once the wallet is read.
  const homeOnTop = atHome && !moreOpen;
  const drawn = opening?.open === true && (gate === "error" || onboarding || (!!wallet && (!homeOnTop || drawnAt >= opening.at)));
  useLayoutEffect(() => {
    if (drawn) setOpening(null);
  }, [drawn]);
  const openingAt = opening?.at;
  useEffect(() => {
    if (openingAt === undefined) return;
    const t = window.setTimeout(() => setOpening(null), openingAt + UNLOCK_COVER_MS - performance.now());
    return () => window.clearTimeout(t);
  }, [openingAt]);
  useEffect(() => {
    // Onboarding takes the place of a start over that left no wallet: nothing is left to say after it.
    if (noWallet) ui.set({ onboarding: true, startOver: false });
    else if (locked && addWallet) ui.set({ onboarding: false });
  }, [noWallet, locked, addWallet]);
  // A first run's Welcome action goes on only at Welcome: a network that has a wallet drops it.
  const walletListed = (wallets.data?.length ?? 0) > 0;
  useEffect(() => {
    if (walletListed) clearWelcomeIntent();
  }, [walletListed]);
  // The new wallet is listed before onboarding closes: a list still empty would open it again
  // (review r1 #5). A failed read that only still has the empty list from before the save stays
  // on the ready step; the screen reports it and tries the read again.
  const finishOnboarding = async (id: string | null) => {
    const result = await wallets.refetch();
    if (!walletReadyToOpen(id, result.data)) return;
    ui.set({ onboarding: false, ...(id ? { walletId: id } : {}) });
    navigate("home");
    savedLinks.trigger();
  };

  const sheet = !!(detail && wallet) && !opening;
  const layered = useLayeredSheet();
  // A sign-in request waits while locked, during onboarding and behind the notice; it opens once
  // a wallet is open.
  const connect = useUi((s) => s.appConnect);
  // A request that came over WalletConnect opens only for the wallet its session was approved for.
  const connectScope = connect?.walletConnect?.walletId;
  const connectTarget = connectScope ? wallets.data?.find((w) => w.walletId === connectScope) : wallet;
  const connectWallet = connect && connectTarget && !locked && !opening && !onboarding && !notice ? connectTarget : null;
  const sign = useUi((s) => s.appSign);
  const signWallet = sign && wallet && !connectWallet && !locked && !opening && !onboarding && !notice ? wallet : null;
  const connectOrphaned = !!connect && !!connectScope && !locked && !!wallets.data && !connectTarget;
  useEffect(() => {
    if (!connect || !connectOrphaned) return;
    void backend.appConnectDeny(connect.linkId).catch(() => undefined).finally(closeConnect);
  }, [backend, connect, connectOrphaned]);
  const covered = onboarding || wiping || forgot || sheet || layered || dialog !== null || connectWallet !== null || signWallet !== null || opening !== null;
  const savedLinks = useSavedLinksOffer(backend, { hasWallet: !!wallet, locked, covered });
  // Offered by itself until the user closes it once in this app start, whenever nothing is in front of
  // the wallet: a link or a notification that took its place only puts it off, as after the next lock
  // nothing opens the wallet. Security offers it again.
  const lostPinClosed = useRef(false);
  const closeLostPin = () => {
    lostPinClosed.current = true;
    closeDialog();
  };
  const lostPinDue = deviceUnlock?.newPinDue === true && !!wallet && !locked && !covered && !notice;
  useEffect(() => {
    if (lostPinDue && !lostPinClosed.current) ui.set({ dialog: "lostPin" });
  }, [lostPinDue]);
  // Said again after a lock that took it down, until it is closed.
  const unsent = useUnsent(wallet?.walletId);
  const scanOpen = useScanOpen();
  const unsentDue = unsent !== null && !locked && !covered && !notice && !scanOpen;
  useEffect(() => {
    if (unsentDue) ui.set({ dialog: "unsent" });
    else if (unsent === null && ui.get().dialog === "unsent") closeDialog();
  }, [unsentDue, unsent]);
  const closeUnsent = () => {
    closeDialog();
    if (wallet && unsent) unsentRead(wallet.walletId, unsent);
  };
  const pictures = usePictureScopeValue(wallet?.walletId);
  // A dialog asked for while locked, onboarding, or behind a sheet is dropped, not kept for later.
  // About reads nothing of a wallet: it opens over onboarding and the lock screen too.
  const overScreens = dialog === "about" && !(forgot && !onboarding);
  // A new PIN for a lost key opens over the sheet whose prompt asked for it, which then takes the new PIN.
  const overSheets = dialog === "lostPin";
  const shown = notice || ((locked || onboarding) && !overScreens) || (!overSheets && (sheet || layered || connectWallet || signWallet)) ? null : dialog;
  useEffect(() => {
    if (dialog !== shown) closeDialog();
  }, [dialog, shown]);
  // Under the lock screen after an unlock a dialog waits, and opens once it has gone.
  const drawnDialog = opening && shown !== "about" ? null : shown;
  return (
    // Whose avatars every list may show (DP4-03 D12): the window's wallet, others' only with
    // "Load contact pictures" on.
    <PictureScope.Provider value={pictures}>
      <ErrorBoundary scope="toaster:received" resetKeys={[wallet?.walletId ?? null]} fallback={() => null}>
        <ReceivedToaster network={network} walletId={wallet?.walletId} wallets={wallets.data} />
      </ErrorBoundary>
      {!locked && (
        <WalletChrome
          wallets={wallets}
          wallet={wallet}
          walletsLoading={walletsLoading}
          walletsError={walletsError}
          sheet={sheet}
          inert={notice || onboarding || forgot || sheet || layered || shown !== null || connectWallet !== null || signWallet !== null}
          layerInert={notice || onboarding}
          veiled={opening !== null}
          canLock={canLock}
          onLock={lockNow}
        />
      )}
      {connect && connectWallet && (
        <AppConnectSheet
          key={`${connectWallet.walletId}-${connect.linkId}`}
          walletId={connectWallet.walletId}
          linkId={connect.linkId}
          returnsTo={connect.returnsTo}
          network={network}
          walletConnect={connect.walletConnect}
          onClose={closeConnect}
        />
      )}
      {sign && signWallet && (
        <AppSignSheet
          key={`${signWallet.walletId}-${sign.linkId}`}
          walletId={signWallet.walletId}
          linkId={sign.linkId}
          returnsTo={sign.returnsTo}
          network={network}
          onSwitchWallet={switchWallet}
          onClose={closeSign}
        />
      )}
      {drawnDialog === "openUri" && (
        <SheetErrorBoundary scope="sheet:openUri" onClose={closeDialog}>
          <OpenUriSheet network={network.dirName} />
        </SheetErrorBoundary>
      )}
      {drawnDialog === "lostPin" && (
        <SheetErrorBoundary scope="sheet:lostPin" onClose={closeLostPin}>
          <LostPinSheet walletId={wallet?.walletId ?? null} onClose={closeLostPin} />
        </SheetErrorBoundary>
      )}
      {drawnDialog === "unsent" && unsent && (
        <SheetErrorBoundary scope="sheet:unsent" onClose={closeUnsent}>
          <UnsentSheet outcome={unsent} network={network} onClose={closeUnsent} />
        </SheetErrorBoundary>
      )}
      {drawnDialog === "recoveryPhrase" && (
        <SheetErrorBoundary scope="sheet:recoveryPhrase" resetKeys={[recoveryWallet ?? wallet?.walletId ?? null, recoveryBackup]} onClose={closeDialog}>
          <RecoveryPhraseSheet key={recoveryBackup ? "backup" : "show"} walletId={recoveryWallet ?? wallet?.walletId ?? null} backup={recoveryBackup} onClose={closeDialog} />
        </SheetErrorBoundary>
      )}
      {drawnDialog === "mnKeys" && wallet && (
        <SheetErrorBoundary
          scope="sheet:mnKeys"
          resetKeys={[wallet.walletId, mnKeysRole]}
          onReload={() => resetMasternodeKeysQueries(client, wallet.walletId)}
          onClose={closeDialog}
        >
          <MasternodeKeysSheet key={wallet.walletId} walletId={wallet.walletId} watchOnly={wallet.watchOnly} role={mnKeysRole} onClose={closeDialog} />
        </SheetErrorBoundary>
      )}
      {drawnDialog === "unlock" && (
        <SheetErrorBoundary scope="sheet:unlock" onClose={closeDialog}>
          <UnlockSheet onClose={closeDialog} />
        </SheetErrorBoundary>
      )}
      {!locked && <DownloadQuestion />}
      {drawnDialog === "sync" && (
        <SheetErrorBoundary scope="sheet:sync" resetKeys={[wallet?.walletId ?? null]} onReload={() => resetSyncSheetQueries(client)} onClose={closeDialog}>
          <SyncSheet walletId={wallet?.walletId ?? null} onClose={closeDialog} />
        </SheetErrorBoundary>
      )}
      {drawnDialog === "savedLinks" && (
        <SheetErrorBoundary scope="sheet:savedLinks" onClose={closeDialog}>
          <SavedLinksSheet onClose={closeDialog} />
        </SheetErrorBoundary>
      )}
      {onboarding && (
        <SheetErrorBoundary scope="sheet:onboarding" inert={notice || shown === "about"} onClose={noWallet ? null : closeOnboarding}>
          <Onboarding network={network} inert={notice || shown === "about"} onCancel={noWallet ? null : closeOnboarding} onDone={finishOnboarding} />
        </SheetErrorBoundary>
      )}
      {/* In place of the wallet's views, not over them: a locked window holds nothing of the wallet. Once
          unlocked it stays over them, its controls off, until they are drawn. */}
      {((locked && (lockShown || trying)) || opening) && (
        <LockScreen
          key={lockKey}
          network={network}
          walletId={lastWalletId}
          covered={opening !== null || forgot || notice || shown === "about"}
          opening={opening !== null}
          epoch={gateOpens.current}
          onTrying={(on, epoch) => {
            if (epoch === gateOpens.current) setTrying(on);
          }}
          onOpened={(epoch) => {
            if (epoch === gateOpens.current && walletGateClosed()) setOpening((o) => o ?? { at: performance.now(), open: false });
          }}
          onForgot={() => ui.set({ forgotPassphrase: true })}
          onStartOver={() => ui.set({ startOver: true })}
        />
      )}
      {shown === "about" && (
        <SheetErrorBoundary scope="sheet:about" onClose={closeDialog}>
          <AboutSheet launch={launch} />
        </SheetErrorBoundary>
      )}
      {/* Over the lock screen, and still open once the recovery unlocked the vault (U-02 D11). */}
      {startOver && !onboarding && !notice && (
        <SheetErrorBoundary scope="sheet:startOver" onClose={closeStartOver}>
          <StartOverSheet onClose={closeStartOver} />
        </SheetErrorBoundary>
      )}
      {forgot && !startOver && !onboarding && !notice && (
        <SheetErrorBoundary scope="sheet:forgotPassphrase" onClose={closeForgot}>
          <ForgotPassphraseSheet onClose={closeForgot} />
        </SheetErrorBoundary>
      )}
      {/* Over everything, the lock screen too: the first thing a new install shows. */}
      {notice && (
        <SheetErrorBoundary scope="sheet:preReleaseNotice" onClose={() => setNoticeClosed(true)}>
          <PreReleaseNotice
            onDismiss={() => {
              setNoticeClosed(true);
              void savePrefs(backend, launch, { preReleaseNoticeDismissed: true }).catch(() => undefined);
            }}
          />
        </SheetErrorBoundary>
      )}
    </PictureScope.Provider>
  );
}

/** The native menus' Discreet Mode check and Lock Wallet follow the window, and so does its
 * content protection while a flow that shows or takes a recovery phrase is open (U-02 D15).
 * One call at a time, in order: a stale `secretShown` never lands last (review r1 #2). The
 * shell answers once the protection is in effect, and only then do those flows show their
 * secret part (`protection: "on"`, D27); only the latest call's answer counts. */
function useShellProtection(backend: Backend, discreet: boolean, canLock: boolean, secretShown: boolean) {
  const protectionTries = useUi((s) => s.protectionTries);
  const shellSynced = useRef(Promise.resolve());
  const syncs = useRef(0);
  useEffect(() => {
    const sync = { discreet, canLock, secretShown };
    const call = ++syncs.current;
    if (!secretShown) ui.set({ protection: "off" });
    else if (ui.get().protection !== "on" && ui.get().protection !== "unavailable") ui.set({ protection: "pending" });
    const settle = (protection: "on" | "failed" | "unavailable") => {
      if (secretShown && call === syncs.current) ui.set({ protection });
    };
    shellSynced.current = shellSynced.current.then(() =>
      backend.shellSync(sync).then(
        () => settle("on"),
        (e) => settle(hasCode(e, "app.screen_capture_unavailable") ? "unavailable" : "failed"),
      ),
    );
  }, [backend, discreet, canLock, secretShown, protectionTries]);
  // The window's shell going with everything in it (a crash) takes the secret with it: nothing else is
  // left to say so. The menus stay as they were.
  const last = useRef({ discreet, canLock, secretShown });
  last.current = { discreet, canLock, secretShown };
  useEffect(
    () => () => {
      const { secretShown: shown, ...menus } = last.current;
      if (shown) shellSynced.current = shellSynced.current.then(() => backend.shellSync({ ...menus, secretShown: false }).then(() => undefined, () => undefined));
    },
    [backend],
  );
}

/** A first run before its network is chosen (issue 1867): Welcome and the first-run notice, with no
 * network open, so nothing syncs and no network's folder is made until the choice opens one. */
function FirstRun() {
  const backend = useBackend();
  const launch = useLaunch();
  const discreet = useUi((s) => s.discreet);
  const secretShown = useCapturesOff();
  useShellProtection(backend, discreet, false, secretShown);
  const [noticeClosed, setNoticeClosed] = useState(false);
  const noticeSaved = useUi((s) => s.prefs.preReleaseNoticeDismissed);
  const notice = !noticeSaved && !noticeClosed;
  return (
    <>
      <SheetErrorBoundary scope="sheet:onboarding" inert={notice} onClose={null}>
        <Onboarding network={launch.network} inert={notice} onCancel={null} onDone={() => undefined} />
      </SheetErrorBoundary>
      {notice && (
        <SheetErrorBoundary scope="sheet:preReleaseNotice" onClose={() => setNoticeClosed(true)}>
          <PreReleaseNotice
            onDismiss={() => {
              setNoticeClosed(true);
              void savePrefs(backend, launch, { preReleaseNoticeDismissed: true }).catch(() => undefined);
            }}
          />
        </SheetErrorBoundary>
      )}
    </>
  );
}

/** A phone's pressed look and the fade under its bars follow the finger and the scroll (app/press.ts),
 * on every screen: the lock screen and first run as much as the wallet. */
function usePhoneTouch() {
  const compact = useCompact();
  useEffect(() => {
    if (!compact) return;
    const stopPresses = watchPresses();
    const stopScrolled = watchScrolled();
    return () => {
      stopPresses();
      stopScrolled();
    };
  }, [compact]);
}

export function App() {
  useThemeAttribute();
  usePhoneTouch();
  useStatusBarAppearance();
  // The whole tree renders again in a new language: the screens' text and the formats that read
  // the locale (`Backend.locale`).
  useLanguageAttributes();
  const choice = useNetworkChoice();
  // Opening the network loads the wallet database; the splash is up meanwhile. A first run opens
  // none until Welcome's Mainnet/Testnet choice (issue 1867).
  const firstRun = isFirstRun(choice);
  const network = useOpenNetwork(networkOpenAllowed(choice));
  useEffect(() => {
    mark("shell");
    // The screens off the launch path load once the first frame is up (lazyScreens.ts).
    preloadScreens();
  }, []);
  const backend = useBackend();
  // Every screen the app can return to (Shell, first run, the splash, a refusal) draws its return.
  useReturnCover(backend);
  useAutomaticUpdateCheck(backend);
  const restartRequired = useModel(updatesModel(backend)).view.kind === "restartRequired";
  // A network switch that failed booted this page again; it says what happened (row 74).
  useEffect(() => {
    const note = takeSwitchNote();
    if (note !== null) showShellToast(note, 8);
  }, []);
  // A network switch covers every page, onboarding and the lock screen until the page boots again
  // or the switch is refused; what is under its card takes no input (row 74).
  const switching = useUi((s) => s.switching) !== null;
  const switchRefusal = useUi((s) => s.switchRefusal);
  const trezorPrompt = useTrezorPrompt() !== null;
  // Onboarding and the error screens are the first frame worth showing; the lock screen and the
  // pages say so themselves.
  const shownAtOnce = firstRun || switchRefusal !== null || network.isError;
  useEffect(() => {
    if (shownAtOnce) launchReady();
  }, [shownAtOnce]);
  return (
    <div className="app" data-testid="app-shell">
      <div className="app-under-switch" inert={switching || restartRequired || trezorPrompt}>
        {switchRefusal ? (
          <StoreRefusalScreen refusal={switchRefusal.refusal} recoveryNetwork={switchRefusal.network} retrying={false}
            onReopen={() => void bootAgain()} onBack={() => void bootAgain()} />
        ) : firstRun ? (
          <FirstRun />
        ) : network.isSuccess ? (
          <Shell />
        ) : (
          <Splash error={network.isError ? openFailure(network.error) : null} retrying={network.isFetching} onRetry={() => void network.refetch()} />
        )}
      </div>
      <TrezorPromptHost />
      <SwitchingCard />
      <UpdateRestartNotice />
      <ToastHost />
    </div>
  );
}
