// The screens and sheets that are not on the launch path, each in its own chunk, so the entry
// chunk holds only what draws the first frame: the shell, the lock screen and onboarding. Home is
// the first to load, while the lock screen is up.
// Each is loaded after the first frame (`preloadScreens`): the tab pages at once and together, the
// rest one after another. A later navigation finds it loaded and draws it in the same frame; a page
// opened before its chunk arrives draws its skeleton meanwhile, a sheet nothing (every screen here
// has its own Suspense boundary).

import { createElement, lazy, Suspense, useState, type ComponentType } from "react";
import { PageSkeleton, type SkeletonShape } from "../components/PageSkeleton";

const loaders: (() => Promise<unknown>)[] = [];
const tabLoaders: (() => Promise<unknown>)[] = [];

type Kind = "sheet" | "page" | "tab";

/** `module[key]`, loaded on first render (or by `preloadScreens`), behind its own boundary. A page
 * draws its skeleton until it is in; a tab's page, and a sheet `first` (Home's row details), loads
 * first. */
function screen<M, K extends keyof M>(load: () => Promise<M>, key: K, kind: Kind = "sheet", first = kind === "tab", shape: SkeletonShape = "page"): M[K] {
  let loaded: ComponentType<object> | null = null;
  const loadScreen = () =>
    load().then((m) => {
      loaded = m[key] as unknown as ComponentType<object>;
      return { default: loaded };
    });
  (first ? tabLoaders : loaders).push(loadScreen);
  const Lazy = lazy(loadScreen);
  const fallback = kind === "sheet" ? null : createElement(PageSkeleton, { shape });
  // A lazy component suspends on its first render even when its module is in: one blank frame. A
  // screen whose module is in renders it directly; each mount keeps the way it started, so a
  // screen never remounts when its chunk arrives.
  const Wrapped = (props: object) => {
    const [Direct] = useState(() => loaded);
    return Direct ? createElement(Direct, props) : createElement(Suspense, { fallback }, createElement(Lazy, props));
  };
  Wrapped.displayName = `Lazy(${String(key)})`;
  return Wrapped as unknown as M[K];
}

// Home, then the pages it reaches in one tap: they load first.
export const Overview = screen(() => import("../screens/Overview"), "Overview", "tab", true, "home");
/** The wallet's own finish of its transfers (it draws nothing): loads with Home. */
export const PendingTransfersDriver = screen(() => import("../screens/UnfinishedTransfersCard"), "PendingTransfersDriver");
export const Transactions = screen(() => import("../screens/Transactions"), "Transactions", "tab", true, "activity");
export const PayPage = screen(() => import("../screens/Routes"), "PayPage", "page");
export const ReceivePage = screen(() => import("../screens/Receive"), "ReceivePage", "page");
export const TxDetailSheet = screen(() => import("../screens/TxDetailSheet"), "TxDetailSheet", "sheet", true);
export const SourceDetailSheet = screen(() => import("../screens/SourceDetailSheet"), "SourceDetailSheet", "sheet", true);
export const MorePage = screen(() => import("../screens/More"), "MorePage", "tab", true, "more");
export const ContactsPage = screen(() => import("../screens/contacts/ContactsPage"), "ContactsPage", "tab", true, "contacts");
export const JoinDashPayPage = screen(() => import("../screens/dashpay/JoinDashPay"), "JoinDashPayPage", "tab");
export const NotificationsPage = screen(() => import("../screens/notifications/Notifications"), "NotificationsPage", "page");
export const NotificationsPopover = screen(() => import("../screens/notifications/Notifications"), "NotificationsPopover");
export const ScanScreen = screen(() => import("../components/ScanScreen"), "ScanScreen");
export const SyncSheet = screen(() => import("../screens/SyncSheet"), "SyncSheet");
export const MyProfilePage = screen(() => import("../screens/dashpay/MyProfile"), "MyProfilePage", "page");
export const SettingsPage = screen(() => import("../screens/settings/SettingsPage"), "SettingsPage", "page");
export const ToolsPage = screen(() => import("../screens/tools/ToolsPage"), "ToolsPage", "page");
export const CoinJoinPage = screen(() => import("../screens/coinjoin/CoinJoinPage"), "CoinJoinPage", "page");
export const DexPage = screen(() => import("../screens/dex/DexPage"), "DexPage", "page");
export const ExplorePage = screen(() => import("../screens/explore/ExplorePage"), "ExplorePage", "page");
export const MarketplacePage = screen(() => import("../screens/marketplace/MarketplacePage"), "MarketplacePage", "page");
export const WalletConnectPage = screen(() => import("../walletconnect/WalletConnectPage"), "WalletConnectPage", "page");
export const MasternodesPage = screen(() => import("../screens/masternodes/MasternodesPage"), "MasternodesPage", "page");
export const MasternodeKeysSheet = screen(() => import("../screens/masternodes/KeysSheet"), "MasternodeKeysSheet");
export const GovernanceStatusItem = screen(() => import("../screens/masternodes/StatusItem"), "GovernanceStatusItem");
export const AppConnectSheet = screen(() => import("../screens/dashpay/AppConnectSheet"), "AppConnectSheet");
export const AppSignSheet = screen(() => import("../screens/dashpay/AppSignSheet"), "AppSignSheet");
export const RecoveryPhraseSheet = screen(() => import("../screens/RecoveryPhrase"), "RecoveryPhraseSheet");
export const UnsentSheet = screen(() => import("../screens/pay/UnsentSheet"), "UnsentSheet");
export const SavedLinksSheet = screen(() => import("../screens/SavedLinks"), "SavedLinksSheet");
export const ForgotPassphraseSheet = screen(() => import("../screens/ForgotPassphrase"), "ForgotPassphraseSheet");
export const StartOverSheet = screen(() => import("../screens/StartOver"), "StartOverSheet");
// Rendered from the start and shown only once an update waits for a restart: its chunk loads at the
// first render, beside the entry chunk rather than in it.
export const UpdateRestartNotice = screen(() => import("../screens/settings/Updates"), "UpdateRestartNotice");

let preloading = false;

/** Loads the tab pages at once, together, then every other screen above one after another in this
 * order, off the launch path. A failed load is retried by the screen's own render. */
export function preloadScreens(delayMs = 300) {
  if (preloading) return;
  preloading = true;
  const tabs = Promise.all(tabLoaders.map((load) => load().catch(() => undefined)));
  setTimeout(() => {
    void loaders.reduce<Promise<unknown>>((done, load) => done.then(() => load().catch(() => undefined)), tabs);
  }, delayMs);
}
