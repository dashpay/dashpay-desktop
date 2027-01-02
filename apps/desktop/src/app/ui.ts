// UI state that is not server state: the route and what a link or menu put on it, the open
// detail sheet or dialog, discreet mode and the appearance. A tiny external store so the
// self-test and the shell bridge can drive it.

import { useEffect, useSyncExternalStore } from "react";
import type { GiftCardSeller, ChosenNetwork, ContactSortName, MasternodeKeyRoleName, PaymentRequestLink, Route, ThemeName, ToolsTab, UiSettings, WalletConnectOrigin } from "../api/generated/types";
import type { StoreRefusedData } from "../api/storeOpen";
import { device } from "./device";

export type { Route, ToolsTab };
export type ThemeChoice = ThemeName | null;

/** Settings' tabs (U-04 D1). */
/** `currency`: a phone's Local currency page (its Settings hub row); a window shows it in General. */
export type SettingsTab = "general" | "currency" | "security" | "wallets" | "coinjoin" | "backups" | "advanced" | "about";
/** The tabs of Spend & buy (screens/explore/ExplorePage.tsx). */
export type ExploreTabId = "spend" | "atms" | "buy";

/** Pay's two ways (DASHPAY §4): to a contact, or to an address. */

/** What a payment link or Open URI put in Pay ▸ To an address. */
export interface PayPrefill {
  /** A DashPay user to pay by username, at an address their profile publishes (Pay picks it). */
  user?: import("../screens/pay/recipient").FoundHit;
  address: string;
  /** Duffs. */
  amount: number | null;
  label: string | null;
  message: string | null;
  /** The DashPay username the link claims for the payee, unverified. */
  username: string | null;
  /** A link's memo for a payment to a Shielded address, whole: Pay says when it is too long. */
  memo: string | null;
}

/** What Pay hands off to Dash DEX when the user enters a non-Dash crypto address and amount. */
export interface DexPrefill {
  direction: "sell";
  assetId: string;
  chain: string;
  symbol: string;
  address: string;
  /** DASH amount in duffs entered on Pay. */
  dashDuffs: number;
  max?: boolean;
  fromMax?: boolean;
  maxBudget?: number | null;
  /** The balance picked on Send to pay it. */
  funds?: "auto" | "shielded" | "core";
  /** Optional external asset amount parsed from a payment URI (e.g. bitcoin:?amount=…). */
  externalAmount: string | null;
}

/** What a `dashpay://user` link put in Contacts ▸ Add contact. */
export interface ContactPrefill {
  /** Base58 identity id. */
  identity: string;
  username: string;
}

/** What opened Contacts' Add contact slot (DP2-07 D12): the wallet it was opened in, the search
 * text, and the network hit picked, if any. */
export interface AddContactIntent {
  walletId: string;
  query: string;
  hit: { identity: string; username: string } | null;
}

/** The window's content protection while a secret surface is open (U-02 D27): `pending` until
 * the shell answered that it is in effect, `failed` when the platform could not apply it. */
export type Protection = "off" | "pending" | "on" | "failed" | "unavailable";

/** `recoveryPhrase`: Show Recovery Phrase (U-02 D13); `unlock`: the full unlock from mixing only (D12);
 * `lostPin`: a new PIN for the open wallet whose key the phone lost.
 * `unsent`: a payment whose page went before it could say it was not sent (screens/pay/unsent.ts). */
export type Dialog = "openUri" | "lostPin" | "unsent" | "about" | "recoveryPhrase" | "unlock" | "savedLinks" | "sync" | "mnKeys";

/** Activity's filter from Masternodes (MG-10 §1.9): one node's payout txids, or coinbase income. */
export type ActivityFilter = { kind: "txids"; title: string; txids: string[] } | { kind: "generated" };

export interface UiState {
  /** A phone's app is on its way out (Quit, Close DashPay): the wallet data closes, then the process ends. */
  leaving: boolean;
  route: Route;
  /** The compact layout's More hub covers the route (app/navigation.ts); every navigation closes it. */
  more: boolean;
  /** Kept until cleared on Activity, replaced by a navigation that sets one. */
  activityFilter: ActivityFilter | null;
  payPrefill: PayPrefill | null;
  /** A payment request link (BIP70) Pay shows in place of its form; fetched once it shows. */
  payRequest: PaymentRequestLink | null;
  /** Pre-filled Sell swap handed off from Pay when a non-Dash crypto address was entered. */
  dexPrefill: DexPrefill | null;
  /** Specific DEX swap order id to open directly when navigating to Swap from Activity/TxDetail. */
  dexOrderId: string | null;
  /** The phone's full-screen scanner is open over the page (components/ScanScreen.tsx). */
  scanner: boolean;
  /** Pay opens its review once the payment a scan filled in is ready; Pay clears it once taken. */
  payReview: boolean;
  /** Counts the links that opened Pay: each one starts a fresh form, the same link again too. */
  payLinks: number;
  /** Counts the entries that opened a fresh Activity (openActivity). */
  activityLinks: number;
  contactPrefill: ContactPrefill | null;
  /** Coin Selection's "Pay with these coins" (U-05 D19): the `txid:vout` keys Pay ▸ To an
   * address starts with, under Advanced on "Selected coins". */
  payCoins: string[] | null;
  /** The selected contact and the wallet identity that pays them. */
  payContact: { walletId: string; identity: string; contact: string } | null;
  /** Another open wallet selected as Pay's recipient. */
  payWallet: { walletId: string; targetWalletId: string } | null;
  toolsTab: ToolsTab;
  /** Pay's Create Unsigned (U-05 D18): the PSBT Tools ▸ PSBT opens with, and whether it reached
   * the clipboard. The tab takes it once. */
  psbtPrefill: { psbt: string; copied: boolean } | null;
  settingsTab: SettingsTab;
  /** Counts what sent someone to Settings ▸ Backups for the open wallet: a wallet picked there before gives way. */
  backupsAsked: number;
  /** The card (its test id) Settings opens at, as a search result asks; Settings clears it once there. */
  settingsFocus: string | null;
  /** The Spend & buy tab a link to one product asks for (the money sheet, a shortcut); the page takes it once. */
  exploreTab: ExploreTabId | null;
  /** The bought gift card Spend & buy opens at, as its payment in Activity asks; My gift cards takes it once. */
  giftOrder: { seller: GiftCardSeller; id: string } | null;
  /** The balance whose sheet Home opens at, as another page asks; Home takes it once. */
  poolSheet: "shielded" | null;
  /** The Spend & buy screen showing: on a phone each is a screen of its own, titled by its name. */
  exploreShown: ExploreTabId;
  focusUpdates: boolean;
  /** The invitation the claim screen shows (DP5-03 D3): its stash id, and whether onboarding's
   * replayed link (`welcome`) or a link opened in a wallet (`join`) opened it; `null`: none. */
  invitation: { linkId: string; entry: "welcome" | "join" } | null;
  /** The App Connect request "Sign in to an app" shows: its inbox id, and the host its return
   * link opens (`null`: none, or a request typed, pasted or scanned); `null`: none. */
  appConnect: { linkId: string; returnsTo: string | null; walletConnect?: WalletConnectOrigin } | null;
  /** Requests that arrived while one was shown, in order: never swapped in under the user. */
  appConnectQueue: { linkId: string; returnsTo: string | null; walletConnect?: WalletConnectOrigin }[];
  /** The `dashpay://sign` request "Sign for an app" shows: its inbox id and optional return host. */
  appSign: { linkId: string; returnsTo: string | null } | null;
  /** Signing requests that arrived while one was shown, in order. */
  appSignQueue: { linkId: string; returnsTo: string | null }[];
  /** The wallet the window shows; `null` = the first. */
  walletId: string | null;
  /** Txid whose detail sheet is open. */
  detail: string | null;
  dialog: Dialog | null;
  /** The wallet Show Recovery Phrase opens on when Settings ▸ Wallets picked one; `null`: the
   * window's wallet. */
  recoveryWallet: string | null;
  /** The recovery phrase sheet is the backup: the phrase, then its check. */
  recoveryBackup: boolean;
  /** The role Masternode keys opens on (`null`: owner). */
  mnKeysRole: MasternodeKeyRoleName | null;
  /** Onboarding covers the shell: the first wallet, or Wallet ▸ Add Wallet… (U-02 D1). Only
   * whether it is open; its state stays in its view model. */
  onboarding: boolean;
  /** Receive's fundraiser sheet: open, or Add Wallet is making the wallet it opens on (`adding`). */
  fundraiser: "open" | "adding" | null;
  /** Forgot passphrase is open (U-02 D11). Not a dialog: it starts on the lock screen and
   * stays open after the recovery unlocks the vault, to say what happened. */
  forgotPassphrase: boolean;
  /** Start over is open: like Forgot passphrase, over the lock screen and then over the open wallet. */
  startOver: boolean;
  /** Settings ▸ Wipe is open: onboarding stays closed while the wipe runs and while its sheet
   * reports a stop, so a vault that could not be deleted is said, not covered (U-04 D33). */
  wiping: boolean;
  /** A network switch runs (row 74): the window is moving to this network until the page boots
   * again or the switch is refused. Its card covers the window; menu commands and shortcuts are
   * ignored meanwhile, and links wait (`useShellBridge`). */
  switching: ChosenNetwork | null;
  switchRefusal: { network: ChosenNetwork; refusal: StoreRefusedData } | null;
  /** How many mounted views show a recovery phrase (`useSecretScreen`, U-02 D15). */
  secrets: number;
  /** How many mounted views only keep the screen out of captures (`useCaptureGuard`). */
  guards: number;
  /** Whether the content protection those views need is in effect (D27; set by the shell). */
  protection: Protection;
  /** Contacts (DP2-07): the selected contact (its identity id), whatever opened it (DP2-07 D11). */
  contact: string | null;
  /** Contacts' Add contact slot: what a search or the Add button carries to it (D12). */
  addContact: AddContactIntent | null;
  /** Contacts' order of My Contacts and Hidden, for the session (D3). */
  contactSort: ContactSortName;
  /** Bumped by Try again after `failed`: the shell asks for the protection again. */
  protectionTries: number;
  discreet: boolean;
  /** The sidebar shows as an icon rail (app/sidebar.ts). */
  sidebarCollapsed: boolean;
  /** A forced appearance; `null` follows the system. `--theme`, else the saved one (U-04 D3). */
  theme: ThemeChoice;
  /** The saved display settings (settings/prefs.ts, U-04 D2). */
  prefs: UiSettings;
  /** The system appearance (one `matchMedia` listener for the whole app, in theme.ts). */
  system: ThemeName;
}

/** dw-app's `UiSettings::default()` on a computer: what a missing settings file reads as until the
 * engine answers (a phone's Auto-Lock default is settings/autoLock.ts `defaultAutoLockSecs`). */
export const DEFAULT_PREFS: UiSettings = {
  theme: null,
  unit: "dash",
  decimalDigits: 2,
  autohideBalance: false,
  hidePinPresses: false,
  autoLockSecs: null,
  subtractFeeByDefault: false,
  retainBlockFilters: false,
  masternodesItem: "on",
  masternodesTab: "myMasternodes",
  preReleaseNoticeDismissed: false,
  language: null,
  checkUpdatesAutomatically: false,
  updateChannel: "stable",
  giftCardsNetworks: [],
  ctxGiftCardsNetworks: [],
  bitrefillGiftCardsNetworks: [],
  cardsrelayGiftCardsNetworks: ["testnet"],
  walletConnectNetworks: [],
  experimentalOverrides: {},
  homeShortcuts: {},
};

/** Where the sidebar's collapsed state is kept (app/sidebar.ts toggles it). */
export const SIDEBAR_KEY = "dashpay.sidebar.collapsed";

/** Whether the sidebar was left collapsed; open when nothing (or no storage) says otherwise. */
function savedSidebarCollapsed(): boolean {
  try {
    return localStorage.getItem(SIDEBAR_KEY) === "1";
  } catch {
    return false;
  }
}

let state: UiState = {
  leaving: false,
  route: "home",
  more: false,
  activityFilter: null,
  payPrefill: null,
  payRequest: null,
  dexPrefill: null,
  dexOrderId: null,
  scanner: false,
  payReview: false,
  payLinks: 0,
  activityLinks: 0,
  contactPrefill: null,
  payCoins: null,
  payContact: null,
  payWallet: null,
  toolsTab: "information",
  psbtPrefill: null,
  settingsTab: "general",
  backupsAsked: 0,
  settingsFocus: null,
  exploreTab: null,
  giftOrder: null,
  poolSheet: null,
  exploreShown: "spend",
  focusUpdates: false,
  invitation: null,
  appConnect: null,
  appConnectQueue: [],
  appSign: null,
  appSignQueue: [],
  walletId: null,
  detail: null,
  dialog: null,
  recoveryWallet: null,
  recoveryBackup: false,
  mnKeysRole: null,
  onboarding: false,
  fundraiser: null,
  forgotPassphrase: false,
  startOver: false,
  wiping: false,
  switching: null,
  switchRefusal: null,
  secrets: 0,
  guards: 0,
  protection: "off",
  contact: null,
  addContact: null,
  contactSort: "displayName",
  protectionTries: 0,
  discreet: false,
  sidebarCollapsed: savedSidebarCollapsed(),
  theme: null,
  prefs: DEFAULT_PREFS,
  system: "light",
};
const listeners = new Set<() => void>();

export const ui = {
  get: () => state,
  set(patch: Partial<UiState>) {
    state = { ...state, ...patch };
    for (const l of listeners) l();
  },
  subscribe(l: () => void) {
    listeners.add(l);
    return () => void listeners.delete(l);
  },
};

/** A view holding unsaved work (DP4-03 D11): asked before `navigate` leaves for `route`; `true`
 * when it holds the navigation, which it runs with `go` once the user agrees. */
export type LeaveGuard = (route: Route | "more", go: () => void) => boolean;
let leaveGuard: LeaveGuard | null = null;

/** Installs `guard` until the returned function removes it. */
export function setLeaveGuard(guard: LeaveGuard): () => void {
  leaveGuard = guard;
  return () => {
    if (leaveGuard === guard) leaveGuard = null;
  };
}

/** The toolbar's wallet switch: a route filter (a node's payouts), the coins Coin Selection put in
 * Pay and the contact picked on it belong to the wallet they came from; a payment link stays (PAY-6). */
export const switchWallet = (walletId: string) => ui.set({ walletId, detail: null, activityFilter: null, dexOrderId: null, giftOrder: null, payCoins: null, payContact: null, payWallet: null, fundraiser: null });

/** Opens `route`, closing the detail sheet. Pages keep what they held (App.tsx): Pay keeps its
 * payee and form unless the caller names a contact or fills the form (openPayForm). */
export function navigate(route: Route, patch: Partial<UiState> = {}) {
  // A card asked for whose seller was off comes back from Settings, to Stores only.
  const backToStores = route === "explore" && ui.get().route === "settings" && (patch.exploreTab ?? "spend") === "spend";
  const go = () => ui.set({ route, more: false, scanner: false, payReview: false, detail: null, dexOrderId: null, exploreTab: null, giftOrder: backToStores ? ui.get().giftOrder : null, poolSheet: null, fundraiser: null, ...patch });
  if (!leaveGuard?.(route, go)) go();
}

/** Opens Spend & buy on one product's tab. */
export const openExplore = (tab: ExploreTabId) => navigate("explore", { exploreTab: tab });

/** Opens the compact layout's More hub over the route, as `navigate` does: a view holding unsaved
 * work is asked first. */
export function openMore() {
  const go = () => ui.set({ more: true, detail: null });
  if (!leaveGuard?.("more", go)) go();
}

/** Opens a fresh Pay ▸ To an address form (each call starts a new one), with what a link or a
 * tool put in it. */
export function openPayForm(patch: Pick<Partial<UiState>, "payPrefill" | "payCoins" | "payReview"> = {}) {
  navigate("pay", { payPrefill: null, payRequest: null, payCoins: null, payContact: null, payWallet: null, payReview: false, payLinks: ui.get().payLinks + 1, ...patch });
}

/** Opens the phone's scanner over the page; what it reads opens where it belongs (app/scanRoute.ts). */
export function openScanner() {
  ui.set({ scanner: true });
}

/** Opens a fresh Pay form to a contact the user picked elsewhere. */
export function openPayContact(payContact: NonNullable<UiState["payContact"]>) {
  navigate("pay", { payPrefill: null, payRequest: null, payCoins: null, payContact, payWallet: null, payLinks: ui.get().payLinks + 1 });
}

/** Opens a fresh Activity: the whole history, or the route filter given, with none of the filters
 * the user left on it; `detail` opens a transaction over it. */
export function openActivity(patch: Pick<Partial<UiState>, "detail" | "activityFilter"> = {}) {
  navigate("activity", { activityFilter: null, activityLinks: ui.get().activityLinks + 1, ...patch });
}

/** Opens Pay on a payment request (BIP70): the user opened its link, or chose to pay it. */
export function openPaymentRequest(request: PaymentRequestLink) {
  navigate("pay", { payPrefill: null, payRequest: request, payCoins: null, payContact: null, payWallet: null, payLinks: ui.get().payLinks + 1 });
}

export function useUi<T>(select: (s: UiState) => T): T {
  const read = () => select(ui.get());
  return useSyncExternalStore(ui.subscribe, read, read);
}

/** Marks a view that shows or takes a recovery phrase as open while `active`: the window is then
 * kept out of screen captures where the OS allows (U-02 D15). Returns whether that is in effect:
 * the view renders its secret part only once it is `on` (D27). */
export function useSecretScreen(active = true): Protection {
  useCounted("secrets", active);
  // Before the shell has heard of this view, whatever the store says is about the last one.
  return useUi((s) => (s.secrets > 0 ? s.protection : "pending"));
}

/** Counts a view in `key` while `active`. Released a frame after the view is gone, so no frame of it is
 * drawn unprotected; a view that replaces it counts before then, so the protection never drops between
 * them. */
function useCounted(key: "secrets" | "guards", active: boolean) {
  useEffect(() => {
    if (!active) return;
    ui.set({ [key]: ui.get()[key] + 1 });
    return () => {
      const release = () => ui.set({ [key]: ui.get()[key] - 1 });
      if (typeof requestAnimationFrame === "function") requestAnimationFrame(() => setTimeout(release));
      else release();
    };
  }, [key, active]);
}

/** Keeps the screen out of captures while a view takes a credential, and lets it draw at once: a lock
 * screen never waits. On Android only: iOS can't keep a capture out, only cover the whole window, which
 * would stop unlocking during a screen share, so there the page itself shows less while it is captured
 * (`data-captured`, styles/pin.css); and a computer's window stays capturable (#2258). */
export function useCaptureGuard(active = true) {
  useCounted("guards", active && device.info.os === "android");
}

/** [`useCaptureGuard`] beside a field that comes and goes within its view. */
export function CaptureGuard() {
  useCaptureGuard();
  return null;
}

/** The class of a field iOS masks while the screen is captured (styles/pin.css). */
const CAPTURE_MASK = "capture-mask";

/** The guard of a field whose text can itself be a secret, shown in the clear: a link that carries a key,
 * a command's passphrase. A computer's window is kept out of captures too, while the field `holds` one.
 * Returns the field's class: the text is drawn as dots until the shell says that the window is protected,
 * and for good where it can't be asked now; an OS that has no such protection shows it. iOS covers no
 * window for it: there the class masks the field while the screen is captured. */
export function useClearTextGuard(holds: boolean): string {
  const { os } = device.info;
  useCounted("guards", os === "android" || (holds && os !== "ios"));
  const settled = useUi((s) => s.guards > 0 && (s.protection === "on" || s.protection === "unavailable"));
  return holds && os !== "ios" && !settled ? `${CAPTURE_MASK} is-exposed` : CAPTURE_MASK;
}

const isCaptured = () => document.documentElement.hasAttribute("data-captured");
const onCaptured = (changed: () => void) => {
  const watch = new MutationObserver(changed);
  watch.observe(document.documentElement, { attributes: true, attributeFilter: ["data-captured"] });
  return () => watch.disconnect();
};

/** Whether an iPhone's screen is recorded or shared now: a shown passphrase goes back to a password
 * field, as the mask alone leaves the keyboard's own pop-ups. */
export const useCaptured = () => useSyncExternalStore(onCaptured, isCaptured, () => false);

/** Whether a mounted view needs the screen kept out of captures. */
export const useCapturesOff = () => useUi((s) => s.secrets > 0 || s.guards > 0);

/** Asks the shell for the content protection again after it failed. */
export function retryProtection() {
  ui.set({ protectionTries: ui.get().protectionTries + 1 });
}
