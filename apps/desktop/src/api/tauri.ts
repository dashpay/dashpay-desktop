import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Backend } from "./backend";
import { absentAsUnavailable, orAbsent, orUnavailable } from "./pending";
import { runTrezorOperation, type TrezorPromptApi } from "./trezorPrompt";
import { formatLocale, regionLocale } from "../i18n";
import * as cmd from "./generated/commands";
import type { AppEvent, ShellEvent } from "./generated/commands";
import type { AddressPurposeName, AppError, ChosenNetwork, CredentialSpec, DisplayUnit, LockStatus, FeeMode, GiftInvoice, GrantPurposeSpec, OutPoint, JsonValue, SummaryRecipient } from "./generated/types";
import { device } from "../app/device";
import { asks } from "../services/agreed";
import { devicePrompt, engineCredential, isBiometricCredential, isDeviceCredential, isPinCredential, pinOf } from "../app/deviceUnlock";
import { typedAmount } from "../format/typedAmount";

/** A vault is about to be sealed under `passphrase` by dw-app, which refuses one of the app's own
 * credential markers (`\0dw:…`): a routing slip fails here, before any call is made. */
function sealing<T>(passphrase: string, call: () => Promise<T>): Promise<T> {
  if (passphrase.startsWith("\u0000dw:")) return Promise.reject({ code: "invalid_argument", message: "a credential marker is not a passphrase", data: null } satisfies AppError);
  return call();
}

/** Old or new is a PIN marker: change PIN, PIN to passphrase, or passphrase or device lock to PIN.
 * A change that went through stays done when the status cannot be read after it: `null` then. */
function changePin(oldPassphrase: string, newPassphrase: string): Promise<LockStatus | null> {
  if (!isPinCredential(newPassphrase)) return sealing(newPassphrase, () => cmd.pinToPassphrase(pinOf(oldPassphrase), newPassphrase));
  const pin = pinOf(newPassphrase);
  const statusAfter = () => cmd.lockStatus().catch(() => null);
  if (isPinCredential(oldPassphrase)) return cmd.changePin(pinOf(oldPassphrase), pin).then(statusAfter);
  if (isDeviceCredential(oldPassphrase)) return cmd.deviceToPin(pin, devicePrompt("confirm")).then(statusAfter);
  return cmd.passphraseToPin(oldPassphrase, pin);
}

// Read once, when the module loads: the fixture backend's mock IPC installs its own
// `__TAURI_INTERNALS__` later, and must not make Tauri-only tools look reachable.
const IN_TAURI = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** True inside the Tauri webview (not under the fixture backend's mock IPC). */
export const inTauri = () => IN_TAURI;

/** The page's event subscriptions, each until its unlisten runs. Tauri keeps a listener's entry
 * on its side across a page reload, so the page ends every one before it reloads
 * (`releaseListeners`, a network switch). */
const liveListeners = new Set<() => Promise<void>>();

function tracked(registered: Promise<() => void>): Promise<() => void> {
  return registered.then((unlisten) => {
    let ended: Promise<void> | null = null;
    // Tauri's unlisten is async (its `plugin:event|unlisten` call) though typed `() => void`.
    const end = () => {
      liveListeners.delete(end);
      ended ??= Promise.resolve(unlisten());
      return ended;
    };
    liveListeners.add(end);
    return () => void end();
  });
}

/** Ends every event subscription of the page, once Tauri has dropped each; the page then reloads. */
export async function releaseListeners(): Promise<void> {
  await Promise.allSettled([...liveListeners].map((end) => end()));
}

/** The page's live event subscriptions (tests). */
export const liveListenerCount = () => liveListeners.size;

const TREZOR_PROMPTS: TrezorPromptApi = {
  trezorCancel: (operationId) => cmd.trezorCancel(operationId),
  trezorPrompt: (operationId) => cmd.trezorPrompt(operationId),
  trezorReply: (operationId, promptId, answer, confirmation) => cmd.trezorReply(operationId, promptId, answer, confirmation),
};

/** The one `Backend`: dw-app's commands over IPC. In a fixture build outside Tauri the IPC is
 * the fixture backend's mock (src/fixture), so both modes run this same code. */
export class IpcBackend implements Backend {
  constructor(
    readonly kind: Backend["kind"],
    /** The fixture's fixed clock; the system's otherwise. */
    private readonly clock: () => Date = () => new Date(),
    /** The fixture's fixed locale; the system's (`undefined`) otherwise. */
    private readonly baseLocale: string | undefined = undefined,
    /** The fixture build's choice of whether it makes PIN wallets. */
    private readonly fixturePin: boolean = true,
  ) {}

  /** PIN wallets: the fixture's choice; in the app, a phone (docs/design/MOBILE-UNLOCK.md, "App PIN"). */
  get pinSupported(): boolean {
    return this.kind === "fixture" ? this.fixturePin : device.info.mobile;
  }

  /** A PIN flow: the app's PIN commands; the fixture build's phone takes the PIN marker in its
   * passphrase commands (src/fixture/phone.ts). */
  #pin<T>(fixture: () => Promise<T>, app: () => Promise<T>): Promise<T> {
    if (!this.pinSupported) return Promise.reject({ code: "app.pin_unavailable", message: "no app PIN here", data: null } satisfies AppError);
    return this.kind === "fixture" ? fixture() : app();
  }

  /** The base locale, or the language chosen in Settings when it is not the system's (MP-14). */
  get locale(): string | undefined {
    return formatLocale(this.baseLocale);
  }

  get regionLocale(): string | undefined {
    return this.baseLocale ?? regionLocale();
  }

  launchInfo = () => cmd.launchInfo();
  openNetwork = () => cmd.openNetwork(null, null);
  activeNetwork = () => cmd.activeNetwork();
  listWallets = () => cmd.listWallets();
  walletNames = () => cmd.walletNames();
  lockStatus = () => cmd.lockStatus();
  recentNotices = () => cmd.recentNotices();
  takeHeldTransactions = (network: string) => cmd.takeHeldTransactions(network);
  // The device marker (app/deviceUnlock.ts) becomes the device commands: the engine shows the
  // system prompt. It is never sent as a passphrase.
  unlock = (passphrase: string) =>
    isPinCredential(passphrase)
      ? this.#pin(() => cmd.unlock(passphrase), () => cmd.unlockWithPin(pinOf(passphrase), false))
      : isDeviceCredential(passphrase)
      ? cmd.unlockWithDevice(false, devicePrompt("unlock"))
      : isBiometricCredential(passphrase)
        ? cmd.unlockWithBiometrics(false, devicePrompt(this.#pinWallet ? "pinUnlock" : "biometricUnlock"))
        : cmd.unlock(passphrase);
  unlockMixingOnly = (passphrase: string) =>
    isPinCredential(passphrase)
      ? this.#pin(() => cmd.unlockMixingOnly(passphrase), () => cmd.unlockWithPin(pinOf(passphrase), true))
      : isDeviceCredential(passphrase)
      ? cmd.unlockWithDevice(true, devicePrompt("unlock"))
      : isBiometricCredential(passphrase)
        ? cmd.unlockWithBiometrics(true, devicePrompt(this.#pinWallet ? "pinUnlock" : "biometricUnlock"))
        : cmd.unlockMixingOnly(passphrase);
  lock = () => cmd.lock();
  autoLock = () => cmd.autoLock();
  lastLockReport = () => cmd.lastLockReport();
  leases = () => cmd.leases();
  createVault = (passphrase: string | null) =>
    isPinCredential(passphrase)
      ? this.#pin(() => cmd.createVault(passphrase), () => cmd.createVaultWithPin(pinOf(passphrase)))
      : isDeviceCredential(passphrase)
        ? cmd.createVaultWithDevice(devicePrompt("create"))
        : passphrase === null
          ? cmd.createVault(null)
          : sealing(passphrase, () => cmd.createVault(passphrase));
  /** The last status read named a PIN wallet: its biometric prompts go back to the pad, not to a passphrase. */
  #pinWallet = false;
  deviceUnlockStatus = () =>
    orAbsent(cmd.deviceUnlockStatus()).then((status) => {
      this.#pinWallet = status?.pin === true;
      return status;
    });
  deviceUnlockPinProbe = () => orAbsent(cmd.deviceUnlockPinProbe());
  enrollBiometricUnlock = (grantId: string) => cmd.enrollBiometricUnlock(grantId, devicePrompt("biometricEnroll"));
  removeBiometricUnlock = () => cmd.removeBiometricUnlock();
  setPinBiometric = (pin: string, on: boolean) =>
    this.#pin(
      async () => {
        // The fixture: both ways take the PIN itself, under its counter.
        const grant = await cmd.authorize({ kind: "changeCredential" }, null, engineCredential({ kind: "passphrase", passphrase: pin }));
        if (on)
          return cmd.enrollBiometricUnlock(grant.id, devicePrompt("pinEnroll")).catch(async (e: unknown) => {
            await cmd.revokeGrant(grant.id).catch(() => null);
            throw e;
          });
        await cmd.revokeGrant(grant.id).catch(() => null);
        return cmd.removeBiometricUnlock();
      },
      () => cmd.setPinBiometric(pinOf(pin), on, devicePrompt("pinEnroll")),
    );
  dropPhraseCheck = cmd.dropPhraseCheck;
  resetPinWithBiometric = (newPin: string) =>
    this.#pin(
      () => cmd.resetPinWithBiometric(newPin, devicePrompt("pinEnroll")),
      () => cmd.resetPinWithBiometric(newPin, devicePrompt("pinEnroll")),
    );
  replaceLostPin = (newPin: string) => cmd.replaceLostPin(newPin, devicePrompt("confirm"));
  startOver = (pin: string) => cmd.startOverWithPin(pin, devicePrompt("confirm"));
  generateMnemonic = (wordCount: number) => cmd.generateMnemonic(wordCount, "english");
  checkMnemonic = cmd.checkMnemonic;
  importWallet = cmd.importWallet;
  authorize = (purpose: GrantPurposeSpec, walletId: string | null, credential: CredentialSpec) => cmd.authorize(purpose, walletId, engineCredential(credential));
  authorizeSet = (purposes: GrantPurposeSpec[], walletId: string | null, credential: CredentialSpec) => cmd.authorizeSet(purposes, walletId, engineCredential(credential));
  authorizePlatformSend = (walletId: string, operation: string, credential: CredentialSpec) => orUnavailable(cmd.authorizePlatformSend(walletId, operation, engineCredential(credential)));
  beginFlow = cmd.beginFlow;
  endFlow = cmd.endFlow;
  revokeGrant = cmd.revokeGrant;
  revealMnemonic = cmd.revealMnemonic;
  revealLostPhrase = (walletId: string) => cmd.revealLostPhrase(walletId, devicePrompt("confirm"));
  phraseBackups = cmd.phraseBackups;
  checkNewPhrase = cmd.checkNewPhrase;
  confirmPhraseBackup = cmd.confirmPhraseBackup;
  adoptPhraseBackups = cmd.adoptPhraseBackups;
  recoverWithMnemonic = (walletId: string, mnemonic: string, bip39Passphrase: string, newPassphrase: string) =>
    isPinCredential(newPassphrase)
      ? this.#pin(
          () => cmd.recoverWithMnemonic(walletId, mnemonic, bip39Passphrase, newPassphrase),
          () => cmd.recoverWithPin(walletId, mnemonic, bip39Passphrase, pinOf(newPassphrase)),
        )
      : isDeviceCredential(newPassphrase)
        ? cmd.recoverWithDevice(walletId, mnemonic, bip39Passphrase, devicePrompt("create"))
        : sealing(newPassphrase, () => cmd.recoverWithMnemonic(walletId, mnemonic, bip39Passphrase, newPassphrase));
  dispatchStatus = cmd.dispatchStatus;
  balance = (walletId: string) => cmd.balance(walletId);
  syncStatus = () => cmd.syncStatus();
  walletScanHeight = (walletId: string) => cmd.walletScanHeight(walletId);
  historyPage = cmd.historyPage;
  exportHistoryCsv = cmd.exportHistoryCsv;
  txNotices = cmd.txNotices;
  droppedNotices = cmd.droppedNotices;
  dismissDroppedNotices = cmd.dismissDroppedNotices;
  // Against a dw-app without the command (api/pending.ts): the optional reads answer `null` (orAbsent),
  // the calls that mean nothing without it fail with a message the screen shows (orUnavailable).
  networkChoice = () => orAbsent(cmd.getNetworkChoice());
  switchNetwork = (...a: Parameters<typeof cmd.switchNetwork>) => orUnavailable(cmd.switchNetwork(...a));
  shieldedStatus = (walletId: string) => orAbsent(cmd.shieldedStatus(walletId));
  shieldedSyncInfo = (walletId: string) => orAbsent(cmd.shieldedSyncInfo(walletId));
  shieldedReceiveCheck = () => cmd.shieldedReceiveCheck();
  shieldedReceiveAddress = (...a: Parameters<typeof cmd.shieldedReceiveAddress>) => orUnavailable(cmd.shieldedReceiveAddress(...a));
  shieldedFundraising = (...a: Parameters<typeof cmd.shieldedFundraising>) => orUnavailable(cmd.shieldedFundraising(...a));
  revealShieldedViewingKey = (...a: Parameters<typeof cmd.revealShieldedViewingKey>) => orUnavailable(cmd.revealShieldedViewingKey(...a));
  shieldedNewAddress = (...a: Parameters<typeof cmd.shieldedNewAddress>) => orUnavailable(cmd.shieldedNewAddress(...a));
  shieldQuote = (...a: Parameters<typeof cmd.shieldQuote>) => orUnavailable(cmd.shieldQuote(...a));
  shieldPaymentQuote = cmd.shieldPaymentQuote;
  shieldPayment: Backend["shieldPayment"] = (walletId, to, duffs, grant, coins, payee, accept = []) => cmd.shieldPayment(walletId, to, duffs, grant, coins, payee, accept);
  earlierPayments = (...a: Parameters<typeof cmd.earlierPayments>) => orUnavailable(cmd.earlierPayments(...a));
  abandonedPayments = (...a: Parameters<typeof cmd.abandonedPayments>) => orUnavailable(cmd.abandonedPayments(...a));
  checkPayee = (...a: Parameters<typeof cmd.checkPayee>) => absentAsUnavailable(cmd.checkPayee(...a));
  earlierWarned = (...a: Parameters<typeof cmd.earlierWarned>) => absentAsUnavailable(cmd.earlierWarned(...a));
  answerEarlierPayment = (...a: Parameters<typeof cmd.answerEarlierPayment>) => orUnavailable(cmd.answerEarlierPayment(...a));
  shieldFromCore: Backend["shieldFromCore"] = (walletId, amount, grant, progressId) => orUnavailable(cmd.shieldFromCore(walletId, amount, grant, progressId ?? null));
  resumeShield = (...a: Parameters<typeof cmd.resumeShield>) => orUnavailable(cmd.resumeShield(...a));
  unfinishedTransfers = (walletId: string) => orAbsent(cmd.unfinishedTransfers(walletId));
  finishTransfer = (...a: Parameters<typeof cmd.finishTransfer>) => orUnavailable(cmd.finishTransfer(...a));
  recoverTransferQuote = (...a: Parameters<typeof cmd.recoverTransferQuote>) => orUnavailable(cmd.recoverTransferQuote(...a));
  recoverTransfer = (...a: Parameters<typeof cmd.recoverTransfer>) => orUnavailable(cmd.recoverTransfer(...a));
  shieldedSendQuote = (...a: Parameters<typeof cmd.shieldedSendQuote>) => orUnavailable(cmd.shieldedSendQuote(...a));
  shieldedSend: Backend["shieldedSend"] = (wallet, to, credits, memo, grant, confirm, tip = null, accept = []) => orUnavailable(cmd.shieldedSend(wallet, to, credits, memo, grant, confirm, tip, accept));
  unshieldQuote = (...a: Parameters<typeof cmd.unshieldQuote>) => orUnavailable(cmd.unshieldQuote(...a));
  unshieldToCore: Backend["unshieldToCore"] = (walletId, credits, to, grant, confirmed, progressId, purpose) => orUnavailable(cmd.unshieldToCore(walletId, credits, to, grant, confirmed, progressId ?? null, purpose ?? null));
  unshieldToPlatformQuote = (...a: Parameters<typeof cmd.unshieldToPlatformQuote>) => orUnavailable(cmd.unshieldToPlatformQuote(...a));
  unshieldToPlatform: Backend["unshieldToPlatform"] = (walletId, credits, to, grant, confirmed, progressId, topUp) => orUnavailable(cmd.unshieldToPlatform(walletId, credits, to, grant, confirmed, progressId ?? null, topUp ?? null));
  shieldedMoveQuote = (...a: Parameters<typeof cmd.shieldedMoveQuote>) => orUnavailable(cmd.shieldedMoveQuote(...a));
  shieldedMost = (...a: Parameters<typeof cmd.shieldedMost>) => orUnavailable(cmd.shieldedMost(...a));
  shieldedMove: Backend["shieldedMove"] = (walletId, to, credits, grant, confirmed, progressId, purchase, purpose, reviewed) => orUnavailable(cmd.shieldedMove(walletId, to, credits, grant, confirmed, progressId ?? null, purchase ?? null, purpose ?? null, reviewed ?? null));
  shieldedMoveFinish: Backend["shieldedMoveFinish"] = (walletId, id, grant, progressId) => orUnavailable(cmd.shieldedMoveFinish(walletId, id, grant, progressId ?? null));
  shieldedMoveDismiss = (...a: Parameters<typeof cmd.shieldedMoveDismiss>) => orUnavailable(cmd.shieldedMoveDismiss(...a));
  shieldedMoves = (walletId: string) => orAbsent(cmd.shieldedMoves(walletId));
  shieldedHistory = (walletId: string, offset: number, limit: number) => orAbsent(cmd.shieldedHistory(walletId, offset, limit));
  platformAddresses = (walletId: string) => orAbsent(cmd.platformAddresses(walletId));
  platformActivity = (walletId: string) => orAbsent(cmd.platformActivity(walletId));
  platformMoveToCoreQuote = (...a: Parameters<typeof cmd.platformMoveToCoreQuote>) => orUnavailable(cmd.platformMoveToCoreQuote(...a));
  platformMoveToCore: Backend["platformMoveToCore"] = (walletId, amount, to, exitOf, grant, progressId, purpose) => orUnavailable(cmd.platformMoveToCore(walletId, amount, to, exitOf, grant, progressId ?? null, purpose ?? null));
  platformShieldQuote = (...a: Parameters<typeof cmd.platformShieldQuote>) => orUnavailable(cmd.platformShieldQuote(...a));
  platformShield: Backend["platformShield"] = (walletId, amount, grant, progressId) => orUnavailable(cmd.platformShield(walletId, amount, grant, progressId ?? null));
  cancelMoveCheck = (...a: Parameters<typeof cmd.cancelMoveCheck>) => cmd.cancelMoveCheck(...a);
  platformAddressesSync = (...a: Parameters<typeof cmd.platformAddressesSync>) => orUnavailable(cmd.platformAddressesSync(...a));
  platformReceiveAddress = (...a: Parameters<typeof cmd.platformReceiveAddress>) => orUnavailable(cmd.platformReceiveAddress(...a));
  platformSendQuote = (...a: Parameters<typeof cmd.platformSendQuote>) => orUnavailable(cmd.platformSendQuote(...a));
  platformSend: Backend["platformSend"] = (...a) => orUnavailable(cmd.platformSend(...a));
  platformCancelQuote = (...a: Parameters<typeof cmd.platformCancelQuote>) => orUnavailable(cmd.platformCancelQuote(...a));
  platformCancel = (...a: Parameters<typeof cmd.platformCancel>) => orUnavailable(cmd.platformCancel(...a));
  platformFundQuote = (...a: Parameters<typeof cmd.platformFundQuote>) => orUnavailable(cmd.platformFundQuote(...a));
  sendRouteQuote = cmd.sendRouteQuote;
  sendRouteStart = cmd.sendRouteStart;
  sendRoutes = cmd.sendRoutes;
  sendRouteFinish = cmd.sendRouteFinish;
  sendRouteResume = cmd.sendRouteResume;
  sendRouteCancel = cmd.sendRouteCancel;
  sendRouteDismiss = cmd.sendRouteDismiss;
  platformFund: Backend["platformFund"] = (walletId, amount, grant, progressId) => orUnavailable(cmd.platformFund(walletId, amount, grant, progressId ?? null));
  pendingPlatformFunds = (walletId: string) => orAbsent(cmd.pendingPlatformFunds(walletId));
  incomingTransfers = (walletId: string) => cmd.incomingTransfers(walletId);
  purchaseMoves = cmd.purchaseMoves;
  stopPurchaseMoves = cmd.stopPurchaseMoves;
  resumePlatformFund: Backend["resumePlatformFund"] = (walletId, txid, grant, progressId) => orUnavailable(cmd.resumePlatformFund(walletId, txid, grant, progressId ?? null));
  txDetail = cmd.txDetail;
  txDetailExtras = cmd.txDetailExtras;
  setTxLabel = cmd.setTxLabel;
  homePools = cmd.homePools;
  setHomePools = cmd.setHomePools;
  txNotes = cmd.txNotes;
  setTxNote = cmd.setTxNote;
  setTxTaxCategory = cmd.setTxTaxCategory;
  importTxNotes = cmd.importTxNotes;
  abandonTransaction = cmd.abandonTransaction;
  resendTransaction = cmd.resendTransaction;
  openTxInExplorer = cmd.openTxInExplorer;
  openReleasesPage = () => cmd.openReleasesPage();
  openProjectLink = cmd.openProjectLink;
  openLogsDirectory = () => cmd.openLogsDirectory();
  protocolCompatibility = () => cmd.protocolCompatibility();
  currentReceiveAddress = cmd.currentReceiveAddress;
  nextReceiveAddress = cmd.nextReceiveAddress;
  createReceiveRequest = cmd.createReceiveRequest;
  receiveRequests = cmd.receiveRequests;
  deleteReceiveRequest = cmd.deleteReceiveRequest;
  receiveUsername = cmd.receiveUsername;
  usernameInRequests = cmd.usernameInRequests;
  setUsernameInRequests = cmd.setUsernameInRequests;
  buildPaymentUri = cmd.buildPaymentUri;
  qrMatrix = cmd.qrMatrix;
  classifyAddress = cmd.classifyAddress;
  parseAmount = async (text: string, unit: DisplayUnit) => {
    const typed = typedAmount(text);
    return typed === null ? null : cmd.parseAmount(typed, unit);
  };
  newTxDraft = cmd.newTxDraft;
  closeDraft = cmd.closeDraft;
  draftSetRecipients = cmd.draftSetRecipients;
  draftSetContactRecipient = cmd.draftSetContactRecipient;
  draftSetSource = cmd.draftSetSource;
  draftSetFee = cmd.draftSetFee;
  draftSetChange = cmd.draftSetChange;
  draftEstimate = cmd.draftEstimate;
  draftPrepare = cmd.draftPrepare;
  draftBroadcast = cmd.draftBroadcast;
  // Every call that reaches a gift card seller or a swap service waits for the user's agreement
  // (services/agreed.ts; services/agreed.test.ts lists the ones that do not).
  giftCardAccount = asks("piggy", cmd.giftCardAccount);
  giftCardAccounts = asks("piggy", cmd.giftCardAccounts);
  giftCardSignup = asks("piggy", cmd.giftCardSignup);
  giftCardOpenTerms = asks("piggy", cmd.giftCardOpenTerms);
  giftCardOpenLink = cmd.giftCardOpenLink;
  giftCardVerifyEmail = asks("piggy", cmd.giftCardVerifyEmail);
  giftCardSignIn = asks("piggy", cmd.giftCardSignIn);
  giftCardSignOut = asks("piggy", cmd.giftCardSignOut);
  giftCardBrands = asks("piggy", cmd.giftCardBrands);
  giftCardCatalog = asks("piggy", cmd.giftCardCatalog);
  giftCardLogo = asks("piggy", cmd.giftCardLogo);
  giftCardProducts = asks("piggy", cmd.giftCardProducts);
  giftCardOrders = asks("piggy", cmd.giftCardOrders);
  giftCardPayments = cmd.giftCardPayments;
  giftCardCreateOrder = asks("piggy", cmd.giftCardCreateOrder);
  giftCardDeleteOrder = asks("piggy", cmd.giftCardDeleteOrder);
  giftCardDetails = asks("piggy", cmd.giftCardDetails);
  giftCardResend = asks("piggy", cmd.giftCardResend);
  giftCardOpenClaim = asks("piggy", cmd.giftCardOpenClaim);
  giftCardDraft = asks("piggy", cmd.giftCardDraft);
  giftCardBroadcast = asks("piggy", cmd.giftCardBroadcast);
  ctxGiftCardLogin = asks("ctx", cmd.ctxGiftCardLogin);
  ctxGiftCardVerify = asks("ctx", cmd.ctxGiftCardVerify);
  ctxGiftCardAccount = asks("ctx", cmd.ctxGiftCardAccount);
  ctxGiftCardSignIn = asks("ctx", cmd.ctxGiftCardSignIn);
  ctxGiftCardSignOut = asks("ctx", cmd.ctxGiftCardSignOut);
  ctxGiftCardMerchants = asks("ctx", cmd.ctxGiftCardMerchants);
  ctxGiftCardLogo = asks("ctx", cmd.ctxGiftCardLogo);
  ctxGiftCardMerchant = asks("ctx", cmd.ctxGiftCardMerchant);
  ctxGiftCardOpenClaim = asks("ctx", cmd.ctxGiftCardOpenClaim);
  ctxGiftCardPurchase = asks("ctx", cmd.ctxGiftCardPurchase);
  ctxGiftCardDeleteOrder = asks("ctx", cmd.ctxGiftCardDeleteOrder);
  ctxGiftCardDetails = asks("ctx", cmd.ctxGiftCardDetails);
  ctxGiftCardOrders = asks("ctx", cmd.ctxGiftCardOrders);
  ctxGiftCardDraft = asks("ctx", cmd.ctxGiftCardDraft);
  ctxGiftCardOpenRequest = asks("ctx", cmd.ctxGiftCardOpenRequest);
  ctxGiftCardRequestBroadcast = asks("ctx", cmd.ctxGiftCardRequestBroadcast);
  ctxGiftCardPostDue = cmd.ctxGiftCardPostDue;
  ctxGiftCardBroadcast = asks("ctx", cmd.ctxGiftCardBroadcast);
  bitrefillGiftCardAccount = asks("bitrefill", cmd.bitrefillGiftCardAccount);
  bitrefillGiftCardResume = asks("bitrefill", cmd.bitrefillGiftCardResume);
  bitrefillGiftCardSignIn = asks("bitrefill", cmd.bitrefillGiftCardSignIn);
  bitrefillGiftCardCancelSignIn = asks("bitrefill", cmd.bitrefillGiftCardCancelSignIn);
  bitrefillGiftCardSignOut = asks("bitrefill", cmd.bitrefillGiftCardSignOut);
  bitrefillGiftCardMerchants = asks("bitrefill", cmd.bitrefillGiftCardMerchants);
  bitrefillGiftCardLogo = asks("bitrefill", cmd.bitrefillGiftCardLogo);
  bitrefillGiftCardMerchant = asks("bitrefill", cmd.bitrefillGiftCardMerchant);
  bitrefillGiftCardPurchase = asks("bitrefill", cmd.bitrefillGiftCardPurchase);
  bitrefillGiftCardOrders = asks("bitrefill", cmd.bitrefillGiftCardOrders);
  bitrefillGiftCardDetails = asks("bitrefill", cmd.bitrefillGiftCardDetails);
  bitrefillGiftCardDeleteOrder = asks("bitrefill", cmd.bitrefillGiftCardDeleteOrder);
  bitrefillGiftCardOpenClaim = asks("bitrefill", cmd.bitrefillGiftCardOpenClaim);
  bitrefillGiftCardDraft = asks("bitrefill", cmd.bitrefillGiftCardDraft);
  bitrefillGiftCardBroadcast = asks("bitrefill", cmd.bitrefillGiftCardBroadcast);
  cardsrelayGiftCardLogin = asks("cardsrelay", cmd.cardsrelayGiftCardLogin);
  cardsrelayGiftCardVerify = asks("cardsrelay", cmd.cardsrelayGiftCardVerify);
  cardsrelayGiftCardAccount = asks("cardsrelay", cmd.cardsrelayGiftCardAccount);
  cardsrelayGiftCardSignIn = asks("cardsrelay", cmd.cardsrelayGiftCardSignIn);
  cardsrelayGiftCardSignOut = asks("cardsrelay", cmd.cardsrelayGiftCardSignOut);
  cardsrelayGiftCardMerchants = asks("cardsrelay", cmd.cardsrelayGiftCardMerchants);
  cardsrelayGiftCardLogo = asks("cardsrelay", cmd.cardsrelayGiftCardLogo);
  cardsrelayGiftCardMerchant = asks("cardsrelay", cmd.cardsrelayGiftCardMerchant);
  cardsrelayGiftCardPurchase = asks("cardsrelay", cmd.cardsrelayGiftCardPurchase);
  cardsrelayGiftCardOrders = asks("cardsrelay", cmd.cardsrelayGiftCardOrders);
  cardsrelayGiftCardDetails = asks("cardsrelay", cmd.cardsrelayGiftCardDetails);
  cardsrelayGiftCardOpenClaim = asks("cardsrelay", cmd.cardsrelayGiftCardOpenClaim);
  cardsrelayGiftCardDeleteOrder = asks("cardsrelay", cmd.cardsrelayGiftCardDeleteOrder);
  cardsrelayGiftCardDraft = asks("cardsrelay", cmd.cardsrelayGiftCardDraft);
  cardsrelayGiftCardBroadcast = asks("cardsrelay", cmd.cardsrelayGiftCardBroadcast);
  cardsrelayGiftCardPayShielded = asks("cardsrelay", (walletId: string, orderId: string, invoice: GiftInvoice, grant: string, progressId?: number) => cmd.cardsrelayGiftCardPayShielded(walletId, orderId, invoice, grant, progressId ?? null));
  dexAssets = asks("swap", cmd.dexAssets);
  dexSellMax = asks("swap", cmd.dexSellMax);
  dexQuote = asks("swap", cmd.dexQuote);
  dexPreviewAssets = asks("swap", cmd.dexPreviewAssets);
  dexPreviewQuote = asks("swap", cmd.dexPreviewQuote);
  dexOrders = cmd.dexOrders;
  dexRefreshOrder = asks("swap", cmd.dexRefreshOrder);
  dexPrepareSellDraft = asks("swap", cmd.dexPrepareSellDraft);
  dexSellBroadcast = asks("swap", cmd.dexSellBroadcast);
  dexOpenExplorer = cmd.dexOpenExplorer;
  bip70Open = cmd.bip70Open;
  bip70Draft = cmd.bip70Draft;
  bip70Broadcast = cmd.bip70Broadcast;
  draftAbandon = cmd.draftAbandon;
  draftWaits = cmd.draftWaits;
  maxSpendable = cmd.maxSpendable;
  feePolicy = () => cmd.feePolicy();
  utxos = cmd.utxos;
  coinSelectionSummary = (walletId: string, outpoints: OutPoint[], payment: boolean, recipients: SummaryRecipient[], changeAddress: string | null, fee: FeeMode) =>
    cmd.coinSelectionSummary(walletId, outpoints, payment, recipients, changeAddress, fee, false);
  paymentAuthentication = () => cmd.paymentAuthentication();
  quickUnlockPolicy = () => cmd.quickUnlockPolicy();
  quickUnlockProvider = cmd.quickUnlockProvider;
  deviceApprovalEligible = cmd.deviceApprovalEligible;
  enrollQuickUnlock = cmd.enrollQuickUnlock;
  removeQuickUnlock = cmd.removeQuickUnlock;
  quickUnlock = cmd.quickUnlock;
  setQuickUnlockSpendLimit = cmd.setQuickUnlockSpendLimit;
  uiSettings = () => cmd.uiSettings();
  setUiSettings = cmd.setUiSettings;
  updateStatus = () => cmd.updateStatus();
  checkForUpdate = () => cmd.checkForUpdate();
  installUpdate = cmd.installUpdate;
  restartToUpdate = () => cmd.restartToUpdate();
  quitApp = () => absentAsUnavailable(invoke<null>("quit_app"));
  restartApp = () => absentAsUnavailable(invoke<null>("restart_app"));
  restoreAvailable = () => orAbsent(invoke<boolean>("restore_available", { network: null }));
  requestRestore = () => absentAsUnavailable(invoke<null>("request_restore", { network: null }));
  keepCurrentFiles = () => absentAsUnavailable(invoke<unknown>("keep_current_files", { network: null }));
  cancelRestore = () => absentAsUnavailable(invoke<null>("cancel_restore", { network: null }));
  restoreStatus = () => cmd.restoreStatus();
  restoreRetry = () => cmd.restoreRetry();
  finishWithoutPlatform = () => cmd.finishWithoutPlatform();
  recoverInFreshFolder = (network: ChosenNetwork | null = null) => cmd.recoverInFreshFolder(network);
  openUpdateNotes = () => cmd.openUpdateNotes();
  ratesStatus = () => cmd.ratesStatus();
  ratesCurrencies = () => cmd.ratesCurrencies();
  setRatesSettings = cmd.setRatesSettings;
  refreshRates = () => cmd.refreshRates();
  encryptVault = (newPassphrase: string, grantId: string) => sealing(newPassphrase, () => cmd.encryptVault(newPassphrase, grantId));
  // Old and new may each be a PIN marker: change PIN, PIN to passphrase, passphrase or device lock to
  // PIN (docs/design/MOBILE-UNLOCK.md, "App PIN").
  changePassphrase = (oldPassphrase: string, newPassphrase: string) =>
    isPinCredential(oldPassphrase) || isPinCredential(newPassphrase)
      ? this.#pin(
          () => (isDeviceCredential(oldPassphrase) ? cmd.addPassphrase(newPassphrase, devicePrompt("addPassphrase")) : cmd.changePassphrase(oldPassphrase, newPassphrase)),
          () => changePin(oldPassphrase, newPassphrase),
        )
      : sealing(newPassphrase, () =>
          isDeviceCredential(oldPassphrase) ? cmd.addPassphrase(newPassphrase, devicePrompt("addPassphrase")) : cmd.changePassphrase(oldPassphrase, newPassphrase),
        );
  setPaymentAuthentication = cmd.setPaymentAuthentication;
  destroyVault = (credential: CredentialSpec) => cmd.destroyVault(engineCredential(credential));
  walletLoadStates = () => cmd.walletLoadStates();
  loadWallet = cmd.loadWallet;
  unloadWallet = cmd.unloadWallet;
  setLoadOnStartup = cmd.setLoadOnStartup;
  renameWallet = cmd.renameWallet;
  removeWallet = cmd.removeWallet;
  importWatchOnly = cmd.importWatchOnly;
  trezorAccount = (path: string | null) => runTrezorOperation(TREZOR_PROMPTS, (operationId) => cmd.trezorAccount(operationId, path));
  importTrezorAccount = cmd.importTrezorAccount;
  trezorMessageSupported = cmd.trezorMessageSupported;
  trezorVerifyAddress = (walletId: string, address: string) =>
    runTrezorOperation(TREZOR_PROMPTS, (operationId) => cmd.trezorVerifyAddress(walletId, address, operationId));
  trezorSignMessage = (walletId: string, address: string, message: string, grantId: string) =>
    runTrezorOperation(TREZOR_PROMPTS, (operationId) => cmd.trezorSignMessage(walletId, address, message, grantId, operationId));
  trezorSignPsbt = (walletId: string, psbt: string, grantId: string, signal?: AbortSignal) =>
    runTrezorOperation(TREZOR_PROMPTS, (operationId) => cmd.trezorSignPsbt(walletId, psbt, grantId, operationId), signal);
  accountXpub = cmd.accountXpub;
  backupWallet = cmd.backupWallet;
  restoreBackup = cmd.restoreBackup;
  automaticBackups = cmd.automaticBackups;
  backups = () => cmd.backups();
  shareBackup = cmd.shareBackup;
  automaticBackupFailures = () => cmd.automaticBackupFailures();
  backupDirectory = () => cmd.backupDirectory();
  openBackupDirectory = () => cmd.openBackupDirectory();
  backupPolicy = () => cmd.backupPolicy();
  setBackupPolicy = cmd.setBackupPolicy;
  readBackupHeader = cmd.readBackupHeader;
  inspectWalletFile = cmd.inspectWalletFile;
  importDumpWallet = cmd.importDumpWallet;
  importWalletDat = cmd.importWalletDat;
  importKeyMaterial = cmd.importKeyMaterial;
  coreMnemonicCompatibility = cmd.coreMnemonicCompatibility;
  exportForCore = cmd.exportForCore;
  spendUnconfirmedChange = () => cmd.spendUnconfirmedChange();
  setSpendUnconfirmedChange = cmd.setSpendUnconfirmedChange;
  dustProtection = () => cmd.dustProtection();
  setDustProtection = cmd.setDustProtection;
  nodeInfo = () => cmd.nodeInfo();
  coinjoinLimits = () => cmd.coinjoinLimits();
  coinjoinSettings = () => cmd.coinjoinSettings();
  setCoinjoinSettings = cmd.setCoinjoinSettings;
  setMixingTarget = cmd.setMixingTarget;
  coinjoinStatus = cmd.coinjoinStatus;
  startMixing = cmd.startMixing;
  stopMixing = cmd.stopMixing;
  mixedCoinsSweepPlan = cmd.mixedCoinsSweepPlan;
  moveMixedCoins = cmd.moveMixedCoins;
  returnFromMixingPlan = cmd.returnFromMixingPlan;
  returnFromMixing = cmd.returnFromMixing;
  resendMixedCoins = cmd.resendMixedCoins;
  mixedCoinsConsolidationPlan = cmd.mixedCoinsConsolidationPlan;
  consolidateMixedCoins = cmd.consolidateMixedCoins;
  shieldMixedQuote = cmd.shieldMixedQuote;
  shieldMixedCoins = cmd.shieldMixedCoins;
  stuckShieldFundings = cmd.stuckShieldFundings;
  dashpayStatus = cmd.dashpayStatus;
  identities = cmd.identities;
  dashpayUnreadCount = cmd.dashpayUnreadCount;
  dashpayContacts = cmd.dashpayContacts;
  dashpayPendingSetupCount = cmd.dashpayPendingSetupCount;
  dashpaySyncSoon = () => cmd.dashpaySyncSoon();
  dashpaySyncStatus = cmd.dashpaySyncStatus;
  quorumSource = () => cmd.quorumSource();
  trustedQuorumsOnly = () => cmd.trustedQuorumsOnly();
  searchUsers = cmd.searchUsers;
  resolveUser = cmd.resolveUser;
  refreshUsernames = cmd.refreshUsernames;
  searchMarketplaceNames = cmd.searchMarketplaceNames;
  marketplaceNameState = cmd.marketplaceNameState;
  marketplaceNameHistory = cmd.marketplaceNameHistory;
  marketplaceSetPrice = cmd.marketplaceSetPrice;
  marketplaceDelist = cmd.marketplaceDelist;
  marketplacePurchase = cmd.marketplacePurchase;
  marketplaceTransfer = cmd.marketplaceTransfer;
  oldIdentityCheck = cmd.oldIdentityCheck;
  oldIdentityTransfer = cmd.oldIdentityTransfer;
  takeoverCheck = cmd.takeoverCheck;
  takeOverIdentity = cmd.takeOverIdentity;
  tokenBalances = cmd.tokenBalances;
  tokenHistory = cmd.tokenHistory;
  tokenAdd = cmd.tokenAdd;
  tokenAddCancel = cmd.tokenAddCancel;
  tokenRemove = cmd.tokenRemove;
  shieldedTokenQuote = cmd.shieldedTokenQuote;
  tokenTransfer = cmd.tokenTransfer;
  dashpayContact = cmd.dashpayContact;
  contactActivity = cmd.contactActivity;
  frequentContacts = cmd.frequentContacts;
  resolveContactPaymentLock = cmd.resolveContactPaymentLock;
  contactPayQuote = cmd.contactPayQuote;
  contactPay = cmd.contactPay;
  grantRequest = cmd.grantRequest;
  creditsCostTable = cmd.creditsCostTable;
  dashpayEligibility = cmd.dashpayEligibility;
  dashpaySendRequest = cmd.dashpaySendRequest;
  dashpayMyUserLink = cmd.dashpayMyUserLink;
  dashpayVerifyScanned = cmd.dashpayVerifyScanned;
  screenScanMode = cmd.screenScanMode;
  scanQrFile = cmd.scanQrFile;
  scanQrImage = cmd.scanQrImage;
  scanQrScreen = cmd.scanQrScreen;
  cancelScreenScan = cmd.cancelScreenScan;
  dashpayAcceptRequest = cmd.dashpayAcceptRequest;
  dashpayIgnoreContact = cmd.dashpayIgnoreContact;
  dashpayUnignoreContact = cmd.dashpayUnignoreContact;
  dashpaySetPrivateDetails = cmd.dashpaySetPrivateDetails;
  dashpayEnableKeys = cmd.dashpayEnableKeys;
  dashpayEvents = cmd.dashpayEvents;
  dashpayMarkRead = cmd.dashpayMarkRead;
  takeLinks = cmd.takeLinks;
  routeLink = cmd.routeLink;
  stashedLinks = () => cmd.stashedLinks();
  openStashedLink = cmd.openStashedLink;
  dismissStashedLink = cmd.dismissStashedLink;
  invitationStatus = cmd.invitationStatus;
  stashInvitation = cmd.stashInvitation;
  appConnectSheet = cmd.appConnectSheet;
  appConnectQuote = cmd.appConnectQuote;
  appConnectApprove = cmd.appConnectApprove;
  appConnectRetrySend = cmd.appConnectRetrySend;
  appConnectDeny = cmd.appConnectDeny;
  appConnectReturn = cmd.appConnectReturn;
  appConnectDismiss = cmd.appConnectDismiss;
  appConnectList = cmd.appConnectList;
  appConnectDisconnectQuote = cmd.appConnectDisconnectQuote;
  appConnectDisconnect = cmd.appConnectDisconnect;
  appSignSheet = cmd.appSignSheet;
  appSignApprove = cmd.appSignApprove;
  appSignRetryBroadcast = cmd.appSignRetryBroadcast;
  appSignDeny = cmd.appSignDeny;
  appSignReturn = cmd.appSignReturn;
  appSignDismiss = cmd.appSignDismiss;
  shellSync = cmd.shellSync;
  warnings = () => cmd.warnings();
  consoleCommands = () => cmd.consoleCommands();
  consoleRedact = cmd.consoleRedact;
  consoleExecute = cmd.consoleExecute;
  peers = () => cmd.peers();
  rotatePeers = () => cmd.rotatePeers();
  rescan = cmd.rescan;
  rescanProgress = () => cmd.rescanProgress();
  cancelRescan = () => cmd.cancelRescan();
  stopSpv = () => cmd.stopSpv();
  paymentSync = (walletId: string) => cmd.paymentSync(walletId);
  startSpv = () => cmd.startSpv();
  syncWait = () => cmd.syncWait();
  answerWifi = cmd.answerWifi;
  wifiImportEnded = cmd.wifiImportEnded;
  resetChainData = cmd.resetChainData;
  historyGap = () => cmd.historyGap();
  setBirthHeight = cmd.setBirthHeight;
  dropUnconfirmed = cmd.dropUnconfirmed;
  registrations = cmd.registrations;
  registrationQuote = cmd.registrationQuote;
  registrationResumeGrant = cmd.registrationResumeGrant;
  resolveStuckFunding = cmd.resolveStuckFunding;
  checkUsername = cmd.checkUsername;
  nameAvailability = cmd.nameAvailability;
  startRegistration = cmd.startRegistration;
  startRegistrationPastUnknownFunding = cmd.startRegistrationPastUnknownFunding;
  resumeRegistration = cmd.resumeRegistration;
  discardRegistration = cmd.discardRegistration;
  finishAssetLocks = cmd.finishAssetLocks;
  registerName = cmd.registerName;
  identityRefreshBalance = cmd.identityRefreshBalance;
  identityDetail = cmd.identityDetail;
  identityRefresh = cmd.identityRefresh;
  identityRefreshAll = cmd.identityRefreshAll;
  identityFind = cmd.identityFind;
  setMainIdentity = cmd.setMainIdentity;
  setMainName = cmd.setMainName;
  discoverIdentities = cmd.discoverIdentities;
  contestStatus = cmd.contestStatus;
  dashpayAvatar = cmd.dashpayAvatar;
  dashpayTipAddresses = cmd.dashpayTipAddresses;
  dashpayUpdateTipAddress = cmd.dashpayUpdateTipAddress;
  dashpayPreviewTipAddress = cmd.dashpayPreviewTipAddress;
  dashpayUnownedTipAddresses = cmd.dashpayUnownedTipAddresses;
  dashpayReplaceTipAddresses = cmd.dashpayReplaceTipAddresses;
  dashpayProfileLimits = cmd.dashpayProfileLimits;
  dashpayUpdateProfile = cmd.dashpayUpdateProfile;
  dashpayPrepareAvatar = cmd.dashpayPrepareAvatar;
  dashpayAvatarUploadAvailable = cmd.dashpayAvatarUploadAvailable;
  dashpayUploadAvatar = cmd.dashpayUploadAvatar;
  loadContactPictures = () => cmd.loadContactPictures();
  setLoadContactPictures = cmd.setLoadContactPictures;
  creditsTopUpQuote = cmd.creditsTopUpQuote;
  creditsTopUp = cmd.creditsTopUp;
  creditsPendingTopUps = cmd.creditsPendingTopUps;
  creditsStuckTopUpFundings = cmd.creditsStuckTopUpFundings;
  creditsResumeTopUp = cmd.creditsResumeTopUp;
  creditsResolveTopUp = cmd.creditsResolveTopUp;
  creditsWithdrawQuote = cmd.creditsWithdrawQuote;
  creditsWithdraw = cmd.creditsWithdraw;
  creditsWithdrawToPlatformQuote = cmd.creditsWithdrawToPlatformQuote;
  creditsWithdrawToPlatform = cmd.creditsWithdrawToPlatform;
  creditsTopUpFromPlatformQuote = cmd.creditsTopUpFromPlatformQuote;
  creditsTopUpFromPlatform = cmd.creditsTopUpFromPlatform;
  creditsWithdrawalReceived = cmd.creditsWithdrawalReceived;
  creditsWithdrawals = cmd.creditsWithdrawals;
  // The search is the renderer's (U-05 D13): dash-qt's wildcards over label and address.
  addressBook = (walletId: string, purpose: AddressPurposeName | null) => cmd.addressBook(walletId, purpose, null);
  saveAddressBookEntry = cmd.saveAddressBookEntry;
  deleteAddressBookEntry = cmd.deleteAddressBookEntry;
  signMessage = cmd.signMessage;
  verifyMessage = cmd.verifyMessage;
  analyzePsbt = cmd.analyzePsbt;
  signPsbt = cmd.signPsbt;
  broadcastPsbt = (psbt: string, draft?: number) => cmd.broadcastPsbt(psbt, draft ?? null);
  draftCreateUnsigned = cmd.draftCreateUnsigned;
  lockOutpoints = cmd.lockOutpoints;
  unlockOutpoints = cmd.unlockOutpoints;
  openFile = cmd.openFile;
  saveFileAs = cmd.saveFileAs;
  chooseFilePath = cmd.chooseFilePath;
  forgetPickedFile = cmd.forgetPickedFile;
  governanceSyncEnabled = cmd.governanceSyncEnabled;
  governanceSetSyncEnabled = cmd.governanceSetSyncEnabled;
  governanceSyncState = cmd.governanceSyncState;
  governanceResync = cmd.governanceResync;
  governanceClock = cmd.governanceClock;
  governanceInfo = cmd.governanceInfo;
  governanceUpcomingSuperblocks = cmd.governanceUpcomingSuperblocks;
  governanceProposals = cmd.governanceProposals;
  governanceProposal = cmd.governanceProposal;
  governanceVotingMasternodes = cmd.governanceVotingMasternodes;
  governanceVote = cmd.governanceVote;
  governanceContestedNames = cmd.governanceContestedNames;
  governanceVoteName = cmd.governanceVoteName;
  governancePreviewProposal = cmd.governancePreviewProposal;
  governanceCreateProposal = cmd.governanceCreateProposal;
  governanceMyProposals = cmd.governanceMyProposals;
  governanceSubmitProposal = cmd.governanceSubmitProposal;
  mnListState = cmd.mnListState;
  mnList = cmd.mnList;
  mnMasternode = cmd.mnMasternode;
  mnPayouts = cmd.mnPayouts;
  mnFind = cmd.mnFind;
  mnEvonodeCredits = cmd.mnEvonodeCredits;
  mnWithdrawalQuote = cmd.mnWithdrawalQuote;
  mnReviewWithdrawal = cmd.mnReviewWithdrawal;
  mnWithdrawCredits = cmd.mnWithdrawCredits;
  mnWithdrawals = cmd.mnWithdrawals;
  mnRecheckWithdrawal = cmd.mnRecheckWithdrawal;
  mnMarkWithdrawal = cmd.mnMarkWithdrawal;
  mnTrack = cmd.mnTrack;
  mnUntrack = cmd.mnUntrack;
  mnSetLabel = cmd.mnSetLabel;
  mnAttachKey = cmd.mnAttachKey;
  mnDetachKey = cmd.mnDetachKey;
  mnImportKeys = cmd.mnImportKeys;
  mnImportKeysFile = cmd.mnImportKeysFile;
  mnKeys = cmd.mnKeys;
  mnRevealKey = cmd.mnRevealKey;
  mnRegistrationKeys = cmd.mnRegistrationKeys;
  mnPreviewRegistration = cmd.mnPreviewRegistration;
  mnRegister = cmd.mnRegister;
  mnPrepareExternalRegistration = cmd.mnPrepareExternalRegistration;
  mnRefreshExternalRegistration = cmd.mnRefreshExternalRegistration;
  mnSubmitExternalRegistration = cmd.mnSubmitExternalRegistration;
  mnReleaseCollateral = cmd.mnReleaseCollateral;
  mnLockCollateral = cmd.mnLockCollateral;
  mnPreviewUpdateRegistrar = cmd.mnPreviewUpdateRegistrar;
  mnUpdateRegistrar = cmd.mnUpdateRegistrar;
  mnOperations = cmd.mnOperations;
  mnResendOperation = cmd.mnResendOperation;
  mnDiscardOperation = cmd.mnDiscardOperation;
  mnSharedCapability = cmd.mnSharedCapability;
  mnSharedSessions = cmd.mnSharedSessions;
  mnSharedUnreadable = cmd.mnSharedUnreadable;
  mnSharedSession = cmd.mnSharedSession;
  mnSharedShares = cmd.mnSharedShares;
  mnSharedStandby = cmd.mnSharedStandby;
  mnSharedStart = cmd.mnSharedStart;
  mnSharedSetFee = cmd.mnSharedSetFee;
  mnSharedJoin = cmd.mnSharedJoin;
  mnSharedMessage = cmd.mnSharedMessage;
  mnSharedLock = cmd.mnSharedLock;
  mnSharedUnlock = cmd.mnSharedUnlock;
  mnSharedApprove = cmd.mnSharedApprove;
  mnSharedDiscard = cmd.mnSharedDiscard;
  mnSharedAbandon = cmd.mnSharedAbandon;
  mnSharedResendAbandon = cmd.mnSharedResendAbandon;
  mnSharedAbandonUnreadable = cmd.mnSharedAbandonUnreadable;
  mnSharedSign = cmd.mnSharedSign;
  mnSharedSend = cmd.mnSharedSend;
  mnSharedImport = cmd.mnSharedImport;
  mnSharedImportFile = cmd.mnSharedImportFile;
  mnSharedPreviewDissolve = cmd.mnSharedPreviewDissolve;
  mnSharedDissolve = cmd.mnSharedDissolve;
  mnSharedCreateStandby = cmd.mnSharedCreateStandby;
  mnSharedExportStandby = cmd.mnSharedExportStandby;
  mnSharedSendStandby = cmd.mnSharedSendStandby;
  mnSharedStartDissolveTogether = cmd.mnSharedStartDissolveTogether;
  mnSharedStartKeyChange = cmd.mnSharedStartKeyChange;
  mnSharedApproveMaintenance = cmd.mnSharedApproveMaintenance;
  mnSharedSendMaintenance = cmd.mnSharedSendMaintenance;
  walletconnectStatus = cmd.walletconnectStatus;
  walletconnectPair = cmd.walletconnectPair;
  walletconnectProposals = cmd.walletconnectProposals;
  walletconnectApproveProposal = cmd.walletconnectApproveProposal;
  walletconnectRejectProposal = cmd.walletconnectRejectProposal;
  walletconnectSessions = cmd.walletconnectSessions;
  walletconnectDisconnect = cmd.walletconnectDisconnect;
  walletconnectResetSavedSessions = cmd.walletconnectResetSavedSessions;
  walletconnectRetrySave = cmd.walletconnectRetrySave;
  onEvent = (listener: (e: AppEvent) => void) => tracked(listen<AppEvent>(cmd.ENGINE_EVENT, (e) => listener(e.payload)));
  onShellEvent = (listener: (e: ShellEvent) => void) => tracked(listen<ShellEvent>(cmd.SHELL_EVENT, (e) => listener(e.payload)));
  now = () => this.clock();
}

/** Measurement and self-test commands; not part of `Backend`. */
export const tauriTools = {
  startupMark: cmd.startupMark,
  selftestReport: (report: unknown) => cmd.selftestReport(report as JsonValue),
  selftestCheckpoint: cmd.selftestCheckpoint,
  selftestUnlock: () => cmd.selftestUnlock(),
  ipcBenchRows: cmd.ipcBenchRows,
  historyPageTimed: cmd.historyPageTimed,
  selftestLinkRouted: cmd.selftestLinkRouted,
  probeUnlisted: cmd.probeUnlisted,
  /** A plugin command that is not installed (U6: the renderer cannot reach a shell). */
  invokeUnknownPlugin: () => invoke<unknown>("plugin:shell|execute", { program: "sh", args: ["-c", "id"] }),
  /** The dialog plugin's own open command: the plugin is installed for dw-app's file chooser, but no
   * capability grants its commands (U-05 D2), so the page cannot show a dialog or name a path. */
  invokeDialogPlugin: () => invoke<unknown>("plugin:dialog|open", { options: {} }),
};
