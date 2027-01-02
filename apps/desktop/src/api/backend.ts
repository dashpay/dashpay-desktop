import type { AbandonedPayment, KnownPayee, GiftCardPayment, TipBinding, TipAddresses, TipChange, TipKindName, Bip70Open, Bip70Payment, SendRouteQuote, SendRouteSource, SendRouteView, BitrefillAccount, BitrefillMerchant, BitrefillMerchantDetails, BitrefillOrder, BitrefillOrderDetails, BitrefillPurchase, CardsRelayAccount, CardsRelayMerchant, CardsRelayOrder, CardsRelayOrderDetails, CtxAccount, CtxMerchant, CtxOrder, CtxOrderDetails, CtxPaymentRetry, DexCatalog, DexOrder, DexQuote, DexQuoteRequest, GiftAccount, GiftBrand, GiftBrandSummary, GiftCardProduct, GiftOrder, GiftOrderDetails, GiftStoredAccount, WalletConnectPairing, WalletConnectProposal, WalletConnectSession, WalletConnectStatus, AuthGrant, CsvUnitName, HistoryFilterRequest, HistorySortName, MoveToCoreOutcome, PlatformShieldOutcome, PlatformShieldQuote, MoveToCoreQuote, PlatformReceiveAddress, PendingPlatformFund, PlatformFundOutcome, FundAmount, PlatformFundQuote, PlatformCancelQuote, PlatformSendOutcome, PlatformSendQuote, QuickUnlockPolicy, ChosenNetwork, NetworkChoiceView, NetworkSwitch, PlatformActivity, PlatformAddressBalance, PlatformAddressRow, LockFinish, LockKind, RecoverQuote, ShieldedActivity, ShieldedAddress, ShieldedFundraising, ShieldedViewingKey, ShieldedSpendOutcome, ShieldedSpendQuote, ShieldedStatus, ShieldedSyncInfo, ShieldOutcome, EarlierPayment, PaymentArrival, ShieldPayee, ShieldQuote, UnfinishedTransfers, UpdateStatus, Balances, CurrencyRate, RatesSettings, RatesView, DisplayUnit, ContactList, ContactPayArgs, ContactPayOutcomeInfo, ContactPayQuoteInfo, ContactQueryArgs, CredentialSpec, DashPayStatus, DashPaySyncStatus, QuorumSource, EligibilityName, ScannedContactInfo, ScreenScanMode, IdentitySummary, LinkRoute, StashedLinkInfo, InvitationStatus, ConnectChoice, ConnectDone, ConnectQuote, ConnectSheet, ConnectedApps, DisconnectDone, DisconnectQuote, SignDone, SignSheet, ShellEvent, ShellSync, DispatchStateName, GrantPurposeSpec, HistoryRequest, HistoryRows, ImportOptions, Lease, LockOutcome, LockStatus, MnemonicCheck, NetworkInfo, OpenedNetwork, RestoreStatus, RevealedMnemonic, SyncStatus, TxDetails, TxNoticeRow, DroppedNoticeRow, VaultRecovery, WalletSummary, AddressClass, AddressInfo, BroadcastOutcome, ChangePolicy, CoinJoinLimits, CoinJoinSettings, CoinJoinStatus, MixedCoinsDestination, MixedCoinsSweepPlan, MixedCoinsConsolidationPlan, MixedShieldQuote, StuckShieldFunding, MixedCoinsResend, MixedCoinsSweepResult, CoinSelectionSummary, CoinSource, FeeMode, FeePolicy, OutPoint, PreparedTxHandle, QrMatrix, ReceiveRequest, Recipient, TxDetailExtrasInfo, TxEstimate, Utxo, UtxoFilter, FilePurpose, OpenedFile, AddressBookEntry, AddressPurposeName, ConsoleCommand, ConsoleOutput, NodeSummary, NodeWarning, PeerSummary, PsbtAnalysis, RegistrationQuote, RegistrationRequest, RegistrationStatus, UsernameCheck, NameAvailability, FinishReport, NameOutcome, GovernanceClock, GovernanceInfo, GovernanceSyncState, MyProposal, ProposalDetail, ProposalDraft, ProposalPreview, ProposalQuery, ProposalRow, SuperblockDate, VoteCast, ContestedNames, NameChoice, NameVoteCast, VoteOutcomeName, VotingMasternode, AttachedKeyRoleName, EvonodeCredits, KeyCheckName, ListedMasternode, MasternodeDetail, MasternodeKeyInfo, MasternodeKeyRoleName, MasternodeListState, MasternodeOverview, MasternodePayout, RevealedMasternodeKey, DissolvePreview, DissolveRequest, JoinSharedRequest, KeyChangeRequest, MaintenanceSent, StandbyVariantName, SharedCapability, SharedImport, SharedMessage, SharedOutcome, SharedSession, SharedShares, Standby, UnreadableSession, StartSharedRequest, MnRegistrationPreview, MnRegistrationRequest, MasternodeTypeName, ProTxKeys, UntrackOutcome, ProTxOperation, UpdateRegistrarPreview, UpdateRegistrarRequest, RescanStart, RescanStatus, WalletHistoryGap, VerifyMessageResult, AccountXpub, BackupFileHeader, BackupPolicyInfo, BackupSummary, AutomaticBackupFailure, CoreExportFormatName, CoreExportReport, CoreImportReport, CoreMnemonicCheck, KeyMaterialInput, UiSettings, WalletFileInfo, WalletLoadStatus, WatchOnlyOptions, UserHit, ActivityFilterName, ContactActivityPage, ContactRecipient, ContactSummaryInfo, FlowKindName, PaymentSourceName, LockResolutionName, ContactDetailInfo, ContactRequestOutcome, CostTable, ContestStatus, AvatarSizeName, AvatarThumbnail, AvatarCandidateInfo, AvatarSourceArgs, DashPayProfileLimits, ProfileEditArgs, PendingTopUp, StuckTopUpFunding, TopUpOutcome, TopUpQuote, WithdrawAmount, Withdrawal, WithdrawOutcome, WithdrawQuote, TopUpFromPlatformOutcome, TopUpFromPlatformQuote, WithdrawToPlatformOutcome, WithdrawToPlatformQuote, DashPayEventPage, GrantAction, GrantRequest, PrivateContactDetails, PublishStateName, FoundIdentity, IdentityDetail, IdentityRefresh, LogsFolder, ProjectLinkName, ProtocolCompatibility, RecentNotice, MarketplaceName, MarketplaceHistoryEvent, OldIdentityCheck, TakeoverCheck, TokenBalance, TokenHistory, TokenInfo, DeviceUnlockStatus, PinProbeStatus, TaxCategoryName, HomePools, TxNote, TxNoteImport, TxNoteImportOutcome, IncomingTransfer, PhraseBackupEntry, PhraseCheck, TokenTransferOutcome, WalletName, GiftInvoice, CardsRelayNetwork } from "./generated/types";
// The renderer's view of the engine: dw-app's commands through the generated
// `generated/commands.ts` (`IpcBackend`, api/tauri.ts). Every call maps 1:1 to a dw-app
// command; the screens use this subset, the rest of the facade is in `generated/commands.ts`.
// `kind` says what answers the IPC: dw-app with the real engine, or the fixture backend
// (src/fixture, U-07), which mocks the IPC itself and exists only in fixture builds.

import type { AppError, AppEvent, ErrorCode } from "./generated/commands";
import { ERROR_CODES } from "./generated/commands";
import type { PurchaseIntent, PurchaseMove, SummaryRecipient, TopUpIntent, TrezorAccount, UnshieldToPlatformOutcome } from "./generated/types";
import type { SyncWait, WifiAnswer } from "./generated/types";
import type { SharedBackup } from "./generated/types";
import type { ShieldedMost, ShieldedMoveOutcome, ShieldedMoveTo, ShieldedMoveView, ShieldedSpendKind } from "./generated/types";
import type { KeyImportLine, MnWithdrawal, MnWithdrawalMark, MnWithdrawalQuote, MnWithdrawalRequest, MnWithdrawalReview } from "./generated/types";
import type { HeldTransaction, MovePurposeName, PaymentSyncName, ReviewedMove } from "./generated/types";

export interface Backend {
  readonly kind: "tauri" | "fixture";
  /** Opens the launch network (or returns it when it is already the active one). */
  openNetwork(): Promise<OpenedNetwork>;
  /** The active network, `null` before `openNetwork`; its `restored` is read again from it (storeOpen.ts). */
  activeNetwork(): Promise<NetworkInfo | null>;
  listWallets(): Promise<WalletSummary[]>;
  /** The wallets' ids and names, also while the wallet is locked. */
  walletNames(): Promise<WalletName[]>;
  lockStatus(): Promise<LockStatus>;
  /** The engine's latest notices, oldest first: those sent before the renderer listened too. */
  recentNotices(): Promise<RecentNotice[]>;
  takeHeldTransactions(network: string): Promise<HeldTransaction[]>;
  unlock(passphrase: string): Promise<LockStatus>;
  /** dash-qt "Unlock for mixing only" (QT-112). */
  unlockMixingOnly(passphrase: string): Promise<LockStatus>;
  /** Locks the vault; the report says what the lock did to running flows (E0-13 D3). */
  lock(): Promise<LockOutcome>;
  /** The auto-lock: `lock`, except while a wallet mixes, when the vault locks for everything but
   * mixing (`mixingContinues` in the status) and locks fully once mixing ends. */
  autoLock(): Promise<LockOutcome>;
  /** The network's last lock report since its session opened, whatever locked it. */
  lastLockReport(): Promise<LockOutcome | null>;
  leases(): Promise<Lease[]>;
  // Onboarding, recovery and the recovery phrase (U-02). Every argument and result that holds a
  // phrase or a passphrase is secret: never cached, logged or kept past its step.
  /** Creates the vault, unlocked; `null` keeps its key in the OS secret store (unencrypted). */
  createVault(passphrase: string | null): Promise<LockStatus>;
  /** A fresh English phrase; nothing is stored. */
  generateMnemonic(wordCount: number): Promise<string>;
  checkMnemonic(phrase: string): Promise<MnemonicCheck>;
  /** Adds the wallet of a phrase; returns its id. */
  importWallet(mnemonic: string, bip39Passphrase: string | null, options: ImportOptions): Promise<string>;
  /** `walletId` is `null` only for `changeCredential` (vault.rs). */
  authorize(purpose: GrantPurposeSpec, walletId: string | null, credential: CredentialSpec): Promise<AuthGrant>;
  /** A grant for the quoted Platform send `operation` alone (its planned debit); `platformSend`
   * refuses any other grant for it. */
  authorizePlatformSend(walletId: string, operation: string, credential: CredentialSpec): Promise<AuthGrant>;
  /** One credential check for several grants, all or none (E0-04: "Accept and pay"). */
  authorizeSet(purposes: GrantPurposeSpec[], walletId: string | null, credential: CredentialSpec): Promise<AuthGrant[]>;
  /** Redeems grants into a flow's lease; returns the lease id a write or a prepare takes. `source`:
   * the payment's, for `acceptAndPay` (`null` is `core`) and `contactPayFromBalance`; else `null`. */
  beginFlow(walletId: string, flow: FlowKindName, grants: string[], source: PaymentSourceName | null): Promise<string>;
  /** Ends a lease (idempotent). */
  endFlow(lease: string): Promise<null>;
  /** Drops a grant before it expires (unknown ids are ignored). */
  revokeGrant(grantId: string): Promise<null>;
  revealMnemonic(walletId: string, grantId: string): Promise<RevealedMnemonic>;
  /** The phrase of an open wallet whose key the phone lost (`newPinDue`), while it is not backed up:
   * behind the phone's own lock, asked each time, where it has one. Phones only. */
  revealLostPhrase?(walletId: string): Promise<RevealedMnemonic>;
  /** Each wallet's recovery-phrase backup as dw-app records it (a wallet not listed has none yet). */
  phraseBackups(): Promise<PhraseBackupEntry[]>;
  /** The written-down check for a phrase `generateMnemonic` gave in this run. */
  checkNewPhrase(phrase: string): Promise<PhraseCheck>;
  /** The words at the check's positions; right, the phrase counts as backed up. Used once. `false`:
   * it counts until the app closes, but that could not be saved. */
  confirmPhraseBackup(ticket: string, words: string[]): Promise<boolean>;
  /** The check is no longer asked (its sheet closed): dw-app forgets it now. */
  dropPhraseCheck?(ticket: string): Promise<null>;
  /** The renderer's earlier "Later" list, taken once by dw-app; the facts in force come back. */
  adoptPhraseBackups(later: string[]): Promise<PhraseBackupEntry[]>;
  /** Forgot passphrase (IOS-014): replaces the vault with one holding only `walletId`'s secrets. */
  recoverWithMnemonic(walletId: string, mnemonic: string, bip39Passphrase: string, newPassphrase: string): Promise<VaultRecovery>;
  dispatchStatus(walletId: string, artifact: string): Promise<DispatchStateName | null>;
  balance(walletId: string): Promise<Balances | null>;
  // Lanes E1 and E2's commands; the optional reads answer `null` against a dw-app without them (api/pending.ts).
  /** The network choice (`get_network_choice`, contract §8). */
  networkChoice(): Promise<NetworkChoiceView | null>;
  /** Moves the window to `network` and saves the choice (`switch_network`); a pinned window only
   * saves it. On success the page boots again (network/switch.ts). */
  switchNetwork(network: ChosenNetwork): Promise<NetworkSwitch>;
  /** Where the wallet's shielded account stands (`shielded_status`, contract §2.13). */
  shieldedStatus(walletId: string): Promise<ShieldedStatus | null>;
  /** Where the wallet's Shielded sync stands, read with no read of the note store, so it answers
   * while a pass runs (`shielded_sync_info`): the status bar, Sync progress and Receive. */
  shieldedSyncInfo(walletId: string): Promise<ShieldedSyncInfo | null>;
  shieldedReceiveCheck(): Promise<null>;
  /** The account's receive address, for Receive and its QR. */
  shieldedReceiveAddress(walletId: string): Promise<ShieldedAddress>;
  /** The Shielded balance's fundraising address (diversifier index 1) and how many notes it has received (`null` while checking). */
  shieldedFundraising(walletId: string): Promise<ShieldedFundraising>;
  /** Consumes a `revealSecret` grant; the key is secret and never cached. */
  revealShieldedViewingKey(walletId: string, grant: string): Promise<ShieldedViewingKey>;
  /** Another address of the same Shielded balance, new on every call. */
  shieldedNewAddress(walletId: string): Promise<ShieldedAddress>;
  /** Core → Shielded: what `duffs` cost and buy. */
  shieldQuote(walletId: string, amount: FundAmount): Promise<ShieldQuote>;
  shieldPaymentQuote(walletId: string, to: string, amountDuffs: number, coins: OutPoint[] | null): Promise<ShieldQuote>;
  shieldPayment(walletId: string, to: string, amountDuffs: number, grant: string, coins: OutPoint[] | null, payee: ShieldPayee | null, acceptEarlier?: string[]): Promise<ShieldOutcome>;
  /** The Dash wallet's earlier payments to the person at `to` (without it, to `payee` alone) that stand between them and a new one, oldest
   * first. Its `warn` ones are named in the new payment's `acceptEarlier` once the user was warned. */
  earlierPayments(walletId: string, to: string | null, payee: ShieldPayee | null): Promise<EarlierPayment[]>;
  /** Whether a payment to `payee` may go now: refuses as the payment itself does, before anything moves for it. */
  checkPayee(walletId: string, payee: KnownPayee, acceptEarlier: string[]): Promise<null>;
  /** Notes that the user was warned of the payments `txids` to that person, whatever they choose then. */
  earlierWarned(walletId: string, to: string | null, payee: ShieldPayee | null, txids: string[]): Promise<null>;
  /** Keeps whether the user says the payment `txid` arrived; `shown`: it is shown to have, whatever was answered. */
  answerEarlierPayment(walletId: string, txid: string, arrived: boolean): Promise<PaymentArrival>;
  shieldFromCore(walletId: string, amount: FundAmount, grant: string, progressId?: number): Promise<ShieldOutcome>;
  /** Applies a pending lock. */
  resumeShield(walletId: string, txid: string, grant: string): Promise<ShieldOutcome>;
  /** The Core → Shielded locks Platform is not known to have applied; `null` while dw-app has no such command. */
  unfinishedTransfers(walletId: string): Promise<UnfinishedTransfers | null>;
  /** Finishes the unfinished transfer of `kind` at `txid`:`vout` under a `platformOp` grant. */
  finishTransfer(walletId: string, kind: LockKind, txid: string, vout: number, grant: string): Promise<LockFinish>;
  /** What a recover of the partly used transfer to Shielded at `txid`:`vout` would move, read from Platform now. */
  recoverTransferQuote(walletId: string, txid: string, vout: number): Promise<RecoverQuote>;
  /** Recovers what is left on it to the wallet's own Platform address, under a grant of exactly the quote's credits. */
  recoverTransfer(walletId: string, txid: string, vout: number, grant: string): Promise<LockFinish>;
  /** Shielded → Shielded; `credits` is a decimal string. */
  shieldedSendQuote(walletId: string, to: string, credits: string): Promise<ShieldedSpendQuote>;
  /** `confirmUnrecorded`: the user confirmed sending from a wallet with a lost-record spend (DEC-1057);
   * without it the engine refuses with `shielded.unrecorded_spend`. `tip`: the username `to` is paid as. */
  shieldedSend(walletId: string, to: string, credits: string, memo: string | null, grant: string, confirmUnrecorded: boolean, tip?: ShieldPayee | null, acceptEarlier?: string[]): Promise<ShieldedSpendOutcome>;
  /** Shielded → Core; `to` null: the wallet's next receive address. */
  unshieldQuote(walletId: string, credits: string, to: string | null): Promise<ShieldedSpendQuote>;
  unshieldToCore(walletId: string, credits: string, to: string | null, grant: string, confirmUnrecorded: boolean, progressId?: number, purpose?: MovePurposeName): Promise<ShieldedSpendOutcome>;
  /** Shielded → one of the wallet's own Platform addresses; `to` null: its receive address. Off on
   * mainnet (`platform.feature_off`). */
  unshieldToPlatformQuote(walletId: string, credits: string, to: string | null): Promise<ShieldedSpendQuote>;
  /** `topUp`: the identity top-up this move is the first step of; its Activity row then names it. */
  unshieldToPlatform(walletId: string, credits: string, to: string | null, grant: string, confirmUnrecorded: boolean, progressId?: number, topUp?: TopUpIntent): Promise<UnshieldToPlatformOutcome>;
  /** Shielded → the wallet's own Dash wallet or Platform address, in as many transitions as the notes
   * take: the amount, every transition's fee summed, what reaches the Dash wallet. */
  shieldedMoveQuote(walletId: string, to: ShieldedMoveTo, credits: string): Promise<ShieldedSpendQuote>;
  /** The most a spend of `kind` moves out of Shielded now: in one transition, and in a move of several. */
  shieldedMost(walletId: string, kind: ShieldedSpendKind): Promise<ShieldedMost>;
  /** `purchase`: the payment a move to the Dash wallet is made for (`purchaseMoves`); `purpose` of any other. */
  shieldedMove(walletId: string, to: ShieldedMoveTo, credits: string, grant: string, confirmUnrecorded: boolean, progressId?: number, purchase?: PurchaseIntent, purpose?: MovePurposeName, reviewed?: ReviewedMove): Promise<ShieldedMoveOutcome>;
  /** Runs the rest of an unfinished move under a grant of at least what is left of its reviewed total. */
  shieldedMoveFinish(walletId: string, id: string, grant: string, progressId?: number): Promise<ShieldedMoveOutcome>;
  /** Ends the move between balances `progressId` names while it is still checked: `true` when nothing of it was signed, and nothing will be. */
  cancelMoveCheck(walletId: string, progressId: number): Promise<boolean>;
  shieldedMoveDismiss(walletId: string, id: string): Promise<ShieldedMoveView>;
  /** The wallet's moves of several transitions, oldest first; `null` where the command is absent. */
  shieldedMoves(walletId: string): Promise<ShieldedMoveView[] | null>;
  /** The account's activity, pending first (`offset`, `limit` ≤ 500). */
  shieldedHistory(walletId: string, offset: number, limit: number): Promise<ShieldedActivity[] | null>;
  /** The wallet's Platform addresses (`platform_addresses`, contract §2.12). */
  platformAddresses(walletId: string): Promise<PlatformAddressBalance | null>;
  /** Their activity, the newest first (`platform_activity`). */
  platformActivity(walletId: string): Promise<PlatformActivity[] | null>;
  /** What "Move to Dash wallet" takes and pays out (`platform_move_to_core_quote`). */
  platformMoveToCoreQuote(walletId: string, amount: WithdrawAmount): Promise<MoveToCoreQuote>;
  /** Moves the Platform addresses' credits to `to`, one of the wallet's own receive addresses (the
   * quote's), under `grant`; `exitOf` is the quote's, the held record this move is the exit of. */
  platformMoveToCore(walletId: string, amount: WithdrawAmount, to: string, exitOf: string | null, grant: string, progressId?: number, purpose?: MovePurposeName): Promise<MoveToCoreOutcome>;
  /** C-routes C1a: what moving `amount` of the Platform addresses' credits into Shielded in one step takes; `all` keeps the fee reserve on the first input. */
  platformShieldQuote(walletId: string, amount: WithdrawAmount): Promise<PlatformShieldQuote>;
  /** Moves `amount` of the Platform addresses' credits into the wallet's own shielded account under the quote's `platformOp` grant. */
  platformShield(walletId: string, amount: WithdrawAmount, grant: string, progressId?: number): Promise<PlatformShieldOutcome>;
  /** Reads the Platform addresses from the network now (`platform_addresses_sync`). */
  platformAddressesSync(walletId: string): Promise<PlatformAddressBalance>;
  /** The payment account's lowest unused Platform address (`platform_receive_address`), bech32m. */
  platformReceiveAddress(walletId: string): Promise<PlatformReceiveAddress>;
  /** What sending `amount` to the Platform address `to` takes (`platform_send_quote`); `retryOf`: the
   * send this retries ("Retry this payment"), else `null`. */
  platformSendQuote(walletId: string, to: string, amount: WithdrawAmount, retryOf: string | null): Promise<PlatformSendQuote>;
  /** Sends the quoted `operation` (single use) from the Platform addresses under a fresh `platformOp` `grant` (`platform_send`). */
  platformSend(walletId: string, operation: string, grant: string, tip: TipBinding | null, payee: KnownPayee | null, acceptEarlier: string[]): Promise<PlatformSendOutcome>;
  /** Pay ▸ a two-step payment from the Shielded or Platform balance to a Dash address what step 1
   * moves to the Dash wallet and what step 2 pays. */
  sendRouteQuote(walletId: string, source: SendRouteSource, recipient: string, amountDuffs: number): Promise<SendRouteQuote>;
  /** Records the payment, then runs step 1 under a `platformOp` `grant` of the quote's caps. `auto`:
   * the confirm sheet said step 2 runs on its own (armed only if the engine agrees). */
  sendRouteStart(walletId: string, source: SendRouteSource, recipient: string, amountDuffs: number, step1Credits: string, spendGrant: string, grant: string, confirmUnrecorded: boolean, acceptEarlier: string[]): Promise<SendRouteView>;
  /** The wallet's two-step payments, each with its state. */
  sendRoutes(walletId: string): Promise<SendRouteView[]>;
  /** Step 2 of a ready payment under a `spend` `grant`: pays the recipient once. `acceptEarlier`: the earlier payments to
   * them the user was warned of since Start (txids). */
  sendRouteFinish(walletId: string, id: string, grant: string, acceptEarlier: string[]): Promise<SendRouteView>;
  /** Hands the transaction of a payment whose state is `unknown` to the network again. */
  sendRouteResume(walletId: string, id: string): Promise<SendRouteView>;
  /** Cancels an unfinished payment: step 2 never runs; what step 1 moved stays in the Dash wallet. One whose state is
   * `unknown` is abandoned, only when `unanswered` is the transaction that state named as the user was asked. */
  sendRouteCancel(walletId: string, id: string, unanswered: string | null): Promise<SendRouteView>;
  /** Forgets a payment that ended. */
  sendRouteDismiss(walletId: string, id: string): Promise<null>;
  /** What cancelling the held move or contact payment `of` takes (`platform_cancel_quote`): its inputs,
   * at its nonces and amount, to one of the wallet's own Platform addresses. */
  platformCancelQuote(walletId: string, of: string): Promise<PlatformCancelQuote>;
  /** Cancels the held move or contact payment `of` to `to` (the quote's own Platform address) under a
   * `platformOp` `grant` (`platform_cancel`); only one of the two goes through. */
  platformCancel(walletId: string, of: string, to: string, grant: string): Promise<PlatformSendOutcome>;
  /** What "Add from Dash wallet" of `duffs` costs and adds (`platform_fund_quote`). */
  platformFundQuote(walletId: string, amount: FundAmount): Promise<PlatformFundQuote>;
  /** Locks `duffs` of the Dash wallet and funds the wallet's Platform receive address under `grant` (`platform_fund`). */
  platformFund(walletId: string, amount: FundAmount, grant: string, progressId?: number): Promise<PlatformFundOutcome>;
  /** The locks not yet applied (`pending_platform_funds`); `null` while dw-app has no such command. */
  pendingPlatformFunds(walletId: string): Promise<PendingPlatformFund[] | null>;
  /** Money on its way between the wallet's own balances the screens can't see elsewhere (`incoming_transfers`):
   * Platform → Dash, Platform → Shielded, Shielded → Platform, Shielded → Dash. */
  incomingTransfers(walletId: string): Promise<IncomingTransfer[]>;
  /** The moves from Shielded made for a payment, a gift card order's or one with none (paymentMoves.ts), a run of the app before this one's included. */
  purchaseMoves(walletId: string, provider: string, order: string): Promise<PurchaseMove[]>;
  /** Gives up the rest of those cut off part way, which the wallet would else finish on its own. */
  stopPurchaseMoves(walletId: string, provider: string, order: string): Promise<null>;
  /** Applies a pending lock (`resume_platform_fund`). */
  resumePlatformFund(walletId: string, txid: string, grant: string, progressId?: number): Promise<PlatformFundOutcome>;
  syncStatus(): Promise<SyncStatus>;
  /** Height up to which this wallet's compact filters were scanned; `null` when it has no scan state. */
  walletScanHeight(walletId: string): Promise<number | null>;
  historyPage(walletId: string, request: HistoryRequest): Promise<HistoryRows>;
  /** dash-qt's CSV of the history `filter` and `sort` select (every field quoted, `\n` ends);
   * `typeNames` empty: dash-qt's English type names. */
  exportHistoryCsv(walletId: string, filter: HistoryFilterRequest, sort: HistorySortName, unit: CsvUnitName, typeNames: string[], utcOffsetSecs: number): Promise<string>;
  /** Notification rows for the transactions a `newTransactions` event names (unknown txids are skipped). */
  txNotices(walletId: string, txids: string[]): Promise<TxNoticeRow[]>;
  /** The notices of payments DashPay Desktop dropped because the Dash they used came from a transaction
   * that was never valid: once their coins are back, until dismissed. */
  droppedNotices(walletId: string): Promise<DroppedNoticeRow[]>;
  dismissDroppedNotices(walletId: string, txids: string[]): Promise<null>;
  txDetail(walletId: string, txid: string): Promise<TxDetails>;
  /** Which actions the detail sheet offers (Abandon, Resend). */
  txDetailExtras(walletId: string, txid: string): Promise<TxDetailExtrasInfo>;
  /** Sets (or, with `null`, clears) a transaction's label. */
  setTxLabel(walletId: string, txid: string, label: string | null): Promise<null>;
  /** Home's last Shielded and Platform figures, kept in the app's data folder for a cold start. */
  homePools(walletId: string): Promise<HomePools>;
  /** Keeps Home's last Shielded and Platform figures; none at all forgets them. */
  setHomePools(walletId: string, pools: HomePools): Promise<null>;
  /** The wallet's private notes and chosen tax categories, kept in its store and backups. */
  txNotes(walletId: string): Promise<TxNote[]>;
  /** Sets (or, with `null` or blank, clears) a transaction's private note. */
  setTxNote(walletId: string, txid: string, note: string | null): Promise<null>;
  /** Sets a transaction's tax category; `null` goes back to its default. */
  setTxTaxCategory(walletId: string, txid: string, category: TaxCategoryName | null): Promise<null>;
  /** Moves notes the web view held into the wallet, never over a stored one (history/notes.ts). */
  importTxNotes(walletId: string, notes: TxNoteImport[]): Promise<TxNoteImportOutcome[]>;
  abandonTransaction(walletId: string, txid: string): Promise<null>;
  resendTransaction(walletId: string, txid: string): Promise<null>;
  /** Opens this transaction on Insight in the system browser. The app picks the network. */
  openTxInExplorer(txid: string): Promise<null>;
  /** Opens the GitHub releases page in the system browser. */
  openReleasesPage(): Promise<null>;
  /** Opens a project page from Settings ▸ About; the URL is fixed in Rust. */
  openProjectLink(link: ProjectLinkName): Promise<null>;
  /** Shows the folder of the app's log files in the file manager (Settings ▸ About). `opened` is
   * false when no file manager took it; the path is there to copy. */
  openLogsDirectory(): Promise<LogsFolder>;
  /** The network's observed Platform protocol version and the version this build supports. */
  protocolCompatibility(): Promise<ProtocolCompatibility>;
  // Receive (U-03 D11).
  currentReceiveAddress(walletId: string): Promise<AddressInfo>;
  nextReceiveAddress(walletId: string, label: string | null): Promise<AddressInfo>;
  createReceiveRequest(walletId: string, amount: number | null, label: string | null, message: string | null, includeUsername: boolean | null, pool: ReceiveRequest["pool"]): Promise<ReceiveRequest>;
  receiveRequests(walletId: string): Promise<ReceiveRequest[]>;
  deleteReceiveRequest(walletId: string, requestId: number): Promise<null>;
  /** The wallet's DashPay username for the Receive QR (DP3-03); `null` without one. */
  receiveUsername(walletId: string): Promise<string | null>;
  /** "Include my username in payment requests" (DP3-03b); off, the username above is `null`
   * and requests carry none. */
  usernameInRequests(walletId: string): Promise<boolean>;
  setUsernameInRequests(walletId: string, on: boolean): Promise<null>;
  /** dash-qt's payment URI, with `user=` last when `user` is set (DP3-03, IOS-055). */
  buildPaymentUri(address: string, amount: number | null, label: string | null, message: string | null, user: string | null): Promise<string>;
  qrMatrix(text: string): Promise<QrMatrix>;
  // Send (U-03 D2, E0-13 D8): a draft and its prepared transactions are handles.
  classifyAddress(network: string, text: string): Promise<AddressClass>;
  /** dw-units' parser for an amount the user typed in `unit`; `null` when it is not one. */
  parseAmount(text: string, unit: DisplayUnit): Promise<number | null>;
  newTxDraft(walletId: string): Promise<number>;
  closeDraft(draft: number): Promise<boolean>;
  /** `payee`: whom the first recipient is, where the page knows it; `null` says that it is an address and no more. */
  /** The abandoned payments that stand between the user and a new one to the Dash addresses `to`, or to `payee`. */
  abandonedPayments(walletId: string, to: string[], payee: KnownPayee | null): Promise<AbandonedPayment[]>;
  /** `acceptEarlier`: `null` for an order's own address. */
  draftSetRecipients(draft: number, recipients: Recipient[], payee: KnownPayee | null, acceptEarlier: string[] | null): Promise<null>;
  /** A DashPay contact as the only recipient (DP3-01): its address is reserved at prepare. */
  draftSetContactRecipient(draft: number, recipient: ContactRecipient, payee: KnownPayee, acceptEarlier: string[]): Promise<null>;
  draftSetSource(draft: number, source: CoinSource): Promise<null>;
  draftSetFee(draft: number, fee: FeeMode): Promise<null>;
  draftSetChange(draft: number, change: ChangePolicy): Promise<null>;
  draftEstimate(draft: number): Promise<TxEstimate>;
  draftPrepare(draft: number, grantId: string): Promise<PreparedTxHandle>;
  giftCardAccount(walletId: string): Promise<GiftAccount>;
  giftCardAccounts(walletId: string): Promise<GiftStoredAccount[]>;
  giftCardSignup(walletId: string, email: string, termsAccepted: boolean): Promise<GiftAccount>;
  giftCardOpenTerms(): Promise<null>;
  giftCardOpenLink(link: string): Promise<null>;
  giftCardVerifyEmail(walletId: string, code: string): Promise<GiftAccount>;
  giftCardSignIn(walletId: string, account: string | null): Promise<GiftAccount>;
  giftCardSignOut(walletId: string): Promise<GiftAccount>;
  giftCardBrands(walletId: string): Promise<GiftBrand[]>;
  giftCardCatalog(walletId: string): Promise<GiftBrandSummary[]>;
  giftCardLogo(walletId: string, brand: string): Promise<string | null>;
  giftCardProducts(walletId: string, brand: string): Promise<GiftCardProduct[]>;
  giftCardOrders(walletId: string): Promise<GiftOrder[]>;
  giftCardPayments(walletId: string): Promise<GiftCardPayment[]>;
  giftCardCreateOrder(walletId: string, brand: string, productId: number, cents: number, quantity: number): Promise<GiftOrder>;
  giftCardDeleteOrder(walletId: string, orderId: string): Promise<null>;
  giftCardDetails(walletId: string, orderId: string): Promise<GiftOrderDetails>;
  giftCardResend(walletId: string, orderId: string): Promise<null>;
  giftCardOpenClaim(walletId: string, orderId: string, card: number, host: string): Promise<null>;
  giftCardDraft(walletId: string, orderId: string): Promise<number>;
  giftCardBroadcast(orderId: string, draft: number, prepared: number): Promise<BroadcastOutcome>;
  ctxGiftCardLogin(email: string): Promise<null>;
  ctxGiftCardVerify(walletId: string, email: string, code: string): Promise<CtxAccount>;
  ctxGiftCardAccount(walletId: string): Promise<CtxAccount>;
  ctxGiftCardSignIn(walletId: string): Promise<CtxAccount>;
  ctxGiftCardSignOut(walletId: string): Promise<CtxAccount>;
  ctxGiftCardMerchants(): Promise<CtxMerchant[]>;
  ctxGiftCardLogo(merchantId: string): Promise<string | null>;
  ctxGiftCardMerchant(walletId: string, merchantId: string): Promise<CtxMerchant>;
  ctxGiftCardOpenClaim(walletId: string, orderId: string, host: string): Promise<null>;
  ctxGiftCardPurchase(walletId: string, merchantId: string, cents: number): Promise<CtxOrder>;
  ctxGiftCardDeleteOrder(walletId: string, orderId: string): Promise<null>;
  ctxGiftCardDetails(walletId: string, orderId: string): Promise<CtxOrderDetails>;
  ctxGiftCardOrders(walletId: string): Promise<CtxOrder[]>;
  ctxGiftCardDraft(walletId: string, orderId: string): Promise<number>;
  ctxGiftCardOpenRequest(walletId: string, orderId: string): Promise<Bip70Open>;
  ctxGiftCardRequestBroadcast(orderId: string, requestId: string, draft: number, prepared: number): Promise<Bip70Payment>;
  ctxGiftCardPostDue(walletId: string): Promise<CtxPaymentRetry>;
  ctxGiftCardBroadcast(orderId: string, draft: number, prepared: number): Promise<BroadcastOutcome>;
  bitrefillGiftCardAccount(walletId: string): Promise<BitrefillAccount>;
  bitrefillGiftCardResume(walletId: string): Promise<BitrefillAccount>;
  bitrefillGiftCardSignIn(walletId: string): Promise<BitrefillAccount>;
  bitrefillGiftCardCancelSignIn(walletId: string): Promise<null>;
  bitrefillGiftCardSignOut(walletId: string): Promise<BitrefillAccount>;
  bitrefillGiftCardMerchants(walletId: string, country: string): Promise<BitrefillMerchant[]>;
  bitrefillGiftCardLogo(merchantId: string): Promise<string | null>;
  bitrefillGiftCardMerchant(walletId: string, merchantId: string, currency: string): Promise<BitrefillMerchantDetails>;
  bitrefillGiftCardPurchase(walletId: string, purchase: BitrefillPurchase): Promise<BitrefillOrder>;
  bitrefillGiftCardOrders(walletId: string): Promise<BitrefillOrder[]>;
  bitrefillGiftCardDetails(walletId: string, orderId: string): Promise<BitrefillOrderDetails>;
  bitrefillGiftCardDeleteOrder(walletId: string, orderId: string): Promise<null>;
  bitrefillGiftCardOpenClaim(walletId: string, orderId: string, card: number, host: string): Promise<null>;
  bitrefillGiftCardDraft(walletId: string, orderId: string): Promise<number>;
  bitrefillGiftCardBroadcast(orderId: string, draft: number, prepared: number): Promise<BroadcastOutcome>;
  cardsrelayGiftCardLogin(email: string): Promise<null>;
  cardsrelayGiftCardVerify(walletId: string, email: string, code: string): Promise<CardsRelayAccount>;
  cardsrelayGiftCardAccount(walletId: string): Promise<CardsRelayAccount>;
  cardsrelayGiftCardSignIn(walletId: string): Promise<CardsRelayAccount>;
  cardsrelayGiftCardSignOut(walletId: string): Promise<CardsRelayAccount>;
  cardsrelayGiftCardMerchants(country: string): Promise<CardsRelayMerchant[]>;
  cardsrelayGiftCardLogo(merchantId: string): Promise<string | null>;
  cardsrelayGiftCardMerchant(merchantId: string, name: string): Promise<CardsRelayMerchant>;
  cardsrelayGiftCardPurchase(walletId: string, merchantId: string, merchantName: string, cents: number, currency: string, discountBps: number, network: CardsRelayNetwork): Promise<CardsRelayOrder>;
  cardsrelayGiftCardOrders(walletId: string): Promise<CardsRelayOrder[]>;
  cardsrelayGiftCardDetails(walletId: string, orderId: string): Promise<CardsRelayOrderDetails>;
  cardsrelayGiftCardOpenClaim(walletId: string, orderId: string, card: number, host: string): Promise<null>;
  cardsrelayGiftCardDeleteOrder(walletId: string, orderId: string): Promise<null>;
  cardsrelayGiftCardDraft(walletId: string, orderId: string): Promise<number>;
  cardsrelayGiftCardBroadcast(orderId: string, draft: number, prepared: number): Promise<BroadcastOutcome>;
  cardsrelayGiftCardPayShielded(walletId: string, orderId: string, invoice: GiftInvoice, grant: string, progressId?: number): Promise<BroadcastOutcome>;
  dexAssets(walletId: string): Promise<DexCatalog>;
  dexSellMax(walletId: string, assetId: string, address: string | null, limit: number | null, moved: number | null, alone: boolean): Promise<DexQuote | null>;
  dexQuote(walletId: string, request: DexQuoteRequest): Promise<DexQuote>;
  dexPreviewAssets(): Promise<DexCatalog>;
  dexPreviewQuote(request: DexQuoteRequest): Promise<DexQuote>;
  dexOrders(walletId: string): Promise<DexOrder[]>;
  dexRefreshOrder(walletId: string, orderId: string): Promise<DexOrder>;
  dexPrepareSellDraft(walletId: string, depositAddress: string, amountDuffs: number, memo: string | null, expiresAt: number): Promise<number>;
  /** Broadcasts a Sell deposit draft: at most one transaction per reviewed quote. */
  dexSellBroadcast(draft: number, prepared: number): Promise<BroadcastOutcome>;
  dexOpenExplorer(url: string): Promise<null>;
  /** Fetches and verifies a BIP70 payment request (`r=`): only when the user opened or chose to pay it. */
  bip70Open(uri: string): Promise<Bip70Open>;
  bip70Draft(walletId: string, requestId: string): Promise<number>;
  /** Broadcasts a payment request's payment (at most one per order), then tells the merchant. */
  bip70Broadcast(requestId: string, draft: number, prepared: number): Promise<Bip70Payment>;
  draftBroadcast(draft: number, prepared: number): Promise<BroadcastOutcome>;
  draftAbandon(draft: number, prepared: number): Promise<null>;
  /** The draft's payment waits for Dash on its way to the Dash wallet: no wait for Wi-Fi stops the sync until it is
   * sent, can't be, or its draft is closed. `waits` false: it is not going to be sent. */
  draftWaits(draft: number, waits: boolean): Promise<null>;
  maxSpendable(walletId: string, source: CoinSource, fee: FeeMode): Promise<number>;
  feePolicy(): Promise<FeePolicy>;
  utxos(walletId: string, filter: UtxoFilter): Promise<Utxo[]>;
  coinSelectionSummary(walletId: string, outpoints: OutPoint[], payment: boolean, recipients: SummaryRecipient[], changeAddress: string | null, fee: FeeMode): Promise<CoinSelectionSummary>;
  /** Whether this phone can protect a wallet with its lock, and whether the open wallet is so
   * protected (docs/design/MOBILE-UNLOCK.md); `null` where the engine has no such command. */
  deviceUnlockStatus?(): Promise<DeviceUnlockStatus | null>;
  /** Whether this phone can keep a new app PIN, asked only by a screen about to offer one: the
   * probe runs in the background on the store's own worker, and `pinUnknown` until it answers. */
  deviceUnlockPinProbe?(): Promise<PinProbeStatus | null>;
  /** Turns on the biometric unlock of the open passphrase vault with a `changeCredential` grant
   * (one system prompt; the key stays in the phone's secure store). Phones only. */
  enrollBiometricUnlock?(grantId: string): Promise<DeviceUnlockStatus>;
  /** Turns the biometric unlock off (no prompt). Phones only. */
  removeBiometricUnlock?(): Promise<DeviceUnlockStatus>;
  /** A PIN wallet's biometric item on or off; `pin` is `pinCredential(pin)` (app/deviceUnlock.ts).
   * On shows the system biometric prompt. Phones only. */
  setPinBiometric?(pin: string, on: boolean): Promise<DeviceUnlockStatus>;
  /** A new PIN (its digits) for a PIN wallet whose PIN can no longer open it (`app.pin_invalidated`),
   * behind the PIN's biometric prompt; any other PIN wallet is refused `app.pin_required`. */
  resetPinWithBiometric?(newPin: string): Promise<DeviceUnlockStatus>;
  /** A new PIN (its digits) for the open wallet whose key the phone lost (`newPinDue`), behind the
   * phone's own lock where it has one. Phones only. */
  replaceLostPin?(newPin: string): Promise<DeviceUnlockStatus | null>;
  /** An empty vault under a new PIN (its digits) in place of one whose key the phone lost
   * (`startOverDue`), behind the phone's own lock; every wallet stays, watch-only. Phones only. */
  startOver?(pin: string): Promise<VaultRecovery>;
  /** This build can make and open a PIN wallet; until the native PIN commands land only the fixture
   * build can, and the screens offer the phone's lock instead (docs/design/MOBILE-UNLOCK.md). */
  readonly pinSupported?: boolean;
  /** "Ask for my passphrase for every payment". Off is the post-unlock signing window. */
  paymentAuthentication(): Promise<boolean>;
  /** The spend limit and whether the post-unlock signing window is open. */
  quickUnlockPolicy(): Promise<QuickUnlockPolicy>;
  quickUnlockProvider(): Promise<string | null>;
  deviceApprovalEligible(purposes: GrantPurposeSpec[]): Promise<boolean>;
  enrollQuickUnlock(grantId: string): Promise<LockStatus>;
  removeQuickUnlock(): Promise<LockStatus>;
  quickUnlock(): Promise<LockStatus>;
  /** Sets the spend limit the signing window and quick unlock share. Needs a `changeCredential` grant. */
  setQuickUnlockSpendLimit(grantId: string, spendLimitDuffs: number): Promise<QuickUnlockPolicy>;
  // Settings (U-04). Passphrases and key material are secret, as in onboarding.
  /** The display settings in the data root (U-04 D2); the defaults when there is no file. */
  uiSettings(): Promise<UiSettings>;
  /** Saves them; dw-app also sets the window's theme unless `--theme` was given (D3). */
  setUiSettings(settings: UiSettings): Promise<UiSettings>;
  // Updates (PK-03): each step on the user's request; `updateStatus` fetches nothing.
  updateStatus(): Promise<UpdateStatus>;
  /** Reads the stable feed once. */
  checkForUpdate(): Promise<UpdateStatus>;
  /** Downloads, verifies and installs `version`, the one on offer. On Windows the app closes. */
  installUpdate(version: string): Promise<UpdateStatus>;
  /** Quits through the normal exit path and starts the installed update. */
  restartToUpdate(): Promise<null>;
  /** Quits through the normal exit path (`quit_app`), from a screen shown instead of the wallet. */
  quitApp(): Promise<null>;
  /** Quits through the normal exit path and starts again (`restart_app`): the open runs anew. */
  restartApp(): Promise<null>;
  // The restore of the wallet data from before the upgrade (DTO contract v3), for the window's network.
  // Each runs before the network opens; none restores in this process.
  /** Whether a verified snapshot is there to restore (`restore_available`); `null` when dw-app has no such command. */
  restoreAvailable(): Promise<boolean | null>;
  /** Asks for the restore at the next start (`request_restore`); a restart runs it. */
  requestRestore(): Promise<null>;
  /** The foreign screen's Keep the current files (`keep_current_files`); the open is then tried again. */
  keepCurrentFiles(): Promise<unknown>;
  /** The couldn't-start screen's Cancel restore (`cancel_restore`): drops the request; the open is then tried again. */
  cancelRestore(): Promise<null>;
  /** What RESTORED still waits for (`restore_status`); `null` while it isn't set. */
  restoreStatus(): Promise<RestoreStatus | null>;
  /** Try again (`restore_retry`): the engine checks what RESTORED waits for again now. */
  restoreRetry(): Promise<null>;
  /** Finish without Dash Platform (`finish_without_platform`): closes the network unless busy
   * (`app.network_busy`, nothing changed) and opens it without Platform for this session. If that open
   * fails it opens as usual: `app.network_switch_failed` with `rolledBack`. Nothing unless Platform's
   * first check is what RESTORED waits for. */
  finishWithoutPlatform(): Promise<OpenedNetwork>;
  /** A damaged store's Set up from recovery phrase (`recover_in_fresh_folder`): the window's network moves to a
   * new folder, the refused one left as it is; a restart then opens it. */
  recoverInFreshFolder(network?: ChosenNetwork | null): Promise<null>;
  /** Opens the page of the release on offer, on this repository. */
  openUpdateNotes(): Promise<null>;
  // Prices (MP-01, rates-engine): the app's, not a network's. A `rates` event makes them stale.
  ratesStatus(): Promise<RatesView>;
  ratesCurrencies(): Promise<CurrencyRate[]>;
  setRatesSettings(settings: RatesSettings): Promise<RatesView>;
  /** "Update now": `rates.off` while no request may be made, `rates.throttled` within 30 s. */
  refreshRates(): Promise<RatesView>;
  /** Encrypts an unencrypted vault with a `changeCredential` grant; the vault ends locked. */
  encryptVault(newPassphrase: string, grantId: string): Promise<LockStatus>;
  /** `null`: a PIN change that went through, whose status could not be read after it. */
  changePassphrase(oldPassphrase: string, newPassphrase: string): Promise<LockStatus | null>;
  setPaymentAuthentication(on: boolean, grantId: string): Promise<null>;
  /** Deletes the vault and every secret in it (IOS-109); the wallets must be removed first. */
  destroyVault(credential: CredentialSpec): Promise<LockStatus>;
  /** Every registered wallet, open or closed (QT-101). */
  walletLoadStates(): Promise<WalletLoadStatus[]>;
  loadWallet(walletId: string): Promise<null>;
  unloadWallet(walletId: string): Promise<null>;
  setLoadOnStartup(walletId: string, loadOnStartup: boolean): Promise<null>;
  renameWallet(walletId: string, name: string): Promise<null>;
  /** Deletes a wallet and its data with a `wipe` grant (IOS-110). */
  /** `accounts`: the wallet's accounts the user was told go with it; any other set is refused (`accounts_changed`). */
  removeWallet(walletId: string, grantId: string, accounts: string[]): Promise<null>;
  importWatchOnly(xpub: string, options: WatchOnlyOptions): Promise<string>;
  /** Reads the account at `path` (`null`: the first Dash account) and has its first address confirmed. */
  trezorAccount(path: string | null): Promise<TrezorAccount>;
  importTrezorAccount(xpub: string): Promise<string>;
  trezorMessageSupported(message: string): Promise<boolean>;
  trezorVerifyAddress(walletId: string, address: string): Promise<null>;
  trezorSignMessage(walletId: string, address: string, message: string, grantId: string): Promise<string>;
  trezorSignPsbt(walletId: string, psbt: string, grantId: string, signal?: AbortSignal): Promise<string>;
  accountXpub(walletId: string, account: number): Promise<AccountXpub>;
  backupWallet(walletId: string, fileName: string, backupPassphrase: string | null): Promise<BackupSummary>;
  /** Restores the wallets of a `.dwbackup`; returns their ids. */
  restoreBackup(path: string, passphrase: string | null): Promise<string[]>;
  automaticBackups(walletId: string | null): Promise<BackupSummary[]>;
  /** Every backup in the app's own folder: automatic ones and those of "Back up wallet" (`automatic`). */
  backups(): Promise<BackupSummary[]>;
  /** "Save a copy": hands a listed backup to a phone's share sheet: whether it was saved (as `BackupSummary.shared`), and
   * which passphrase opens the copy elsewhere. */
  shareBackup(path: string): Promise<SharedBackup>;
  /** Wallets whose latest automatic backup failed, and when. */
  automaticBackupFailures(): Promise<AutomaticBackupFailure[]>;
  backupDirectory(): Promise<string>;
  /** Shows the automatic-backup folder in the system file manager. */
  openBackupDirectory(): Promise<null>;
  backupPolicy(): Promise<BackupPolicyInfo>;
  setBackupPolicy(keep: number): Promise<BackupPolicyInfo>;
  readBackupHeader(path: string): Promise<BackupFileHeader>;
  /** What a file is, from its content (QT-106, QT-107). */
  inspectWalletFile(path: string): Promise<WalletFileInfo>;
  importDumpWallet(path: string, options: ImportOptions): Promise<CoreImportReport>;
  importWalletDat(path: string, walletPassphrase: string | null, options: ImportOptions): Promise<CoreImportReport>;
  importKeyMaterial(material: KeyMaterialInput, options: ImportOptions): Promise<CoreImportReport>;
  coreMnemonicCompatibility(walletId: string): Promise<CoreMnemonicCheck>;
  /** Writes the wallet's keys for Dash Core with a `revealSecret` grant (QT-109). */
  exportForCore(walletId: string, format: CoreExportFormatName, fileName: string, grantId: string): Promise<CoreExportReport>;
  /** Whether the wallet's own unconfirmed change is spendable (QT-065). */
  spendUnconfirmedChange(): Promise<boolean>;
  setSpendUnconfirmedChange(on: boolean): Promise<null>;
  /** Hides received coins at or under this many duffs; `null`: off (QT-138). */
  dustProtection(): Promise<number | null>;
  setDustProtection(threshold: number | null): Promise<null>;
  nodeInfo(): Promise<NodeSummary>;
  // CoinJoin (U-06): the network's options, and mixing per wallet.
  coinjoinLimits(): Promise<CoinJoinLimits>;
  coinjoinSettings(): Promise<CoinJoinSettings>;
  /** Applies them live and stores them for the network; `enabled: false` stops every wallet. */
  setCoinjoinSettings(settings: CoinJoinSettings): Promise<null>;
  /** Mix an amount's target for `walletId`; `coinjoin.mixing_active` while another wallet mixes. */
  setMixingTarget(walletId: string, targetAmountDash: number): Promise<null>;
  coinjoinStatus(walletId: string): Promise<CoinJoinStatus>;
  startMixing(walletId: string): Promise<null>;
  stopMixing(walletId: string): Promise<null>;
  /** "Move mixed coins" (IOS-057): the CoinJoin account's chunks and mixed split; refused while mixing. */
  mixedCoinsSweepPlan(walletId: string, destination: MixedCoinsDestination): Promise<MixedCoinsSweepPlan>;
  /** Runs the confirmed plan (`quoteId`); `coinjoin.plan_changed` when its coins changed. */
  moveMixedCoins(walletId: string, destination: MixedCoinsDestination, quoteId: string, grantId: string): Promise<MixedCoinsSweepResult>;
  /** Quotes a fee-bearing self-payment for inputs held from a coordinator. */
  returnFromMixingPlan(walletId: string): Promise<MixedCoinsSweepPlan>;
  /** Runs the user-approved Return to Core self-payment. */
  returnFromMixing(walletId: string, quoteId: string, grantId: string): Promise<MixedCoinsSweepResult>;
  /** "Try again" on a chunk of unknown outcome: its recorded bytes again, never a new signature. */
  resendMixedCoins(walletId: string, txid: string | null): Promise<MixedCoinsResend[]>;
  /** The consolidation round before a move to Shielded of more coins than one lock takes (50). */
  mixedCoinsConsolidationPlan(walletId: string): Promise<MixedCoinsConsolidationPlan>;
  /** Runs the confirmed round (`quoteId`): each transaction pays a fresh address of the CoinJoin account. */
  consolidateMixedCoins(walletId: string, quoteId: string, grantId: string): Promise<MixedCoinsSweepResult>;
  /** "Move mixed coins" to Shielded: every coin of the CoinJoin account in one asset lock. */
  shieldMixedQuote(walletId: string): Promise<MixedShieldQuote>;
  /** Runs it under a `spend` grant of the quote's `totalDuffs`; pending and finished as any shield. */
  shieldMixedCoins(walletId: string, grant: string): Promise<ShieldOutcome>;
  /** The moves into Shielded whose payment may have been sent, each with Repair's price
   * (`resolveStuckFunding` with its `step` settles it). */
  stuckShieldFundings(walletId: string): Promise<StuckShieldFunding[]>;
  dashpayStatus(walletId: string): Promise<DashPayStatus>;
  identities(walletId: string): Promise<IdentitySummary[]>;
  dashpayUnreadCount(walletId: string, identity: string): Promise<number>;
  dashpayContacts(walletId: string, identity: string, query: ContactQueryArgs): Promise<ContactList>;
  /** Contacts waiting for an unlock to finish their crypto (DP2-07 D8). */
  dashpayPendingSetupCount(walletId: string): Promise<number>;
  /** Asks for a DashPay pass now, in the background (Contacts opened). */
  dashpaySyncSoon(): Promise<null>;
  /** Tools ▸ Information's DashPay card (DP6-03): the bring-up, the last pass, the loops, the quorum source. */
  dashpaySyncStatus(walletId: string): Promise<DashPaySyncStatus>;
  /** Where Platform proofs get their quorum keys, without a wallet (DP6-03). */
  quorumSource(): Promise<QuorumSource>;
  /** The developer toggle: quorum keys from the trusted service only (DP6-03 D5). */
  trustedQuorumsOnly(): Promise<boolean>;
  /** DPNS usernames starting with `prefix` (DP2-03). */
  searchUsers(walletId: string, prefix: string, limit: number): Promise<UserHit[]>;
  /** Who has exactly this username now; `null` for no one. The engine takes the name from a contact
   * it no longer belongs to. */
  resolveUser(walletId: string, username: string): Promise<UserHit | null>;
  // Username marketplace (browse).
  refreshUsernames(walletId: string, identity: string): Promise<null>;
  /** DPNS names with sale state, ordered by normalized label. Empty prefix browses alphabetically. */
  searchMarketplaceNames(walletId: string, prefix: string, limit: number, startAfter: string | null): Promise<MarketplaceName[]>;
  /** The marketplace state of a single DPNS name. */
  marketplaceNameState(walletId: string, name: string): Promise<MarketplaceName | null>;
  /** The trade history of a DPNS name. */
  marketplaceNameHistory(walletId: string, name: string): Promise<MarketplaceHistoryEvent[]>;
  // Username marketplace (write).
  /** List a DPNS name for sale at `price` credits (decimal string). */
  marketplaceSetPrice(walletId: string, identity: string, name: string, price: string, grant: string): Promise<MarketplaceName>;
  /** Remove a DPNS name from sale. */
  marketplaceDelist(walletId: string, identity: string, name: string, grant: string): Promise<MarketplaceName>;
  /** Purchase a DPNS name at `expectedPrice` credits (decimal string). */
  marketplacePurchase(walletId: string, identity: string, name: string, expectedPrice: string, grant: string): Promise<MarketplaceName>;
  /** Transfer a DPNS name to another identity. */
  marketplaceTransfer(walletId: string, identity: string, name: string, recipient: string, grant: string): Promise<MarketplaceName>;
  /** What a private key of another identity can do for its usernames, before one moves to `identity`. */
  oldIdentityCheck(walletId: string, identity: string, key: string): Promise<OldIdentityCheck>;
  /** Moves a username to this wallet's `identity` from `from`, the identity the check named, signed with a private key of it. */
  oldIdentityTransfer(walletId: string, identity: string, from: string, name: string, key: string): Promise<null>;
  /** What a private key can do to bring its identity, made in another app, into the wallet. */
  takeoverCheck(walletId: string, key: string): Promise<TakeoverCheck>;
  /** Hands `identity`, which the check named, to the wallet's keys, signed with its Master key and paid from its balance. */
  takeOverIdentity(walletId: string, identity: string, key: string, grant: string): Promise<null>;
  // Platform tokens in the wallet's Shielded account and on identities.
  /** Each token on the wallet's list with `identity`'s proved balance (`null` when unproved). */
  tokenBalances(walletId: string, identity: string | null): Promise<TokenBalance[]>;
  /** `identity`'s transfers of `token`, newest first. */
  tokenHistory(walletId: string, identity: string, token: string): Promise<TokenHistory>;
  /** Adds a token by id once Platform proves it exists. */
  tokenAdd(walletId: string, token: string, addId: string): Promise<TokenInfo>;
  /** Drops an add of a token still checking: it adds nothing. */
  tokenAddCancel(walletId: string, token: string, addId: string): Promise<null>;
  /** Removes a token the user added. */
  tokenRemove(walletId: string, token: string): Promise<null>;
  /** Sends a token from an identity or its shielded account. */
  shieldedTokenQuote(walletId: string, token: string, amount: string, recipient: string): Promise<ShieldedSpendQuote>;
  tokenTransfer(walletId: string, identity: string | null, token: string, amount: string, recipient: string, source: "identity" | "shielded", note: string | null, grant: string): Promise<TokenTransferOutcome>;
  // The contact pane and the bell (DP2-09).
  dashpayContact(walletId: string, identity: string, contact: string): Promise<ContactDetailInfo | null>;
  contactActivity(walletId: string, identity: string, contact: string, cursor: string | null, filter: ActivityFilterName): Promise<ContactActivityPage>;
  // Pay ▸ To a contact (DP3-06).
  /** The frequent strip (DP3-02): most paid, then most paying, in the last 90 days. */
  frequentContacts(walletId: string, identity: string, limit: number): Promise<ContactSummaryInfo[]>;
  /** Looks for the locked payment's outcome; `sent` and `notSent` clear the lock (DP3-01). */
  resolveContactPaymentLock(walletId: string, identity: string, contact: string): Promise<LockResolutionName>;
  /** What paying `credits` from the Shielded or Platform balance takes and pays (C-funding D-C5). */
  contactPayQuote(walletId: string, identity: string, contact: string, credits: string, source: PaymentSourceName): Promise<ContactPayQuoteInfo>;
  /** Pays from that balance under a `platformOp` grant the quote sized. */
  contactPay(walletId: string, identity: string, contact: string, payment: ContactPayArgs, grant: string): Promise<ContactPayOutcomeInfo>;
  /** The caps of the `platformOp` grant a DashPay write needs. */
  grantRequest(walletId: string, identity: string, action: GrantAction): Promise<GrantRequest>;
  creditsCostTable(walletId: string): Promise<CostTable>;
  // Add Contact (DP2-08).
  dashpayEligibility(walletId: string, identity: string, contact: string): Promise<EligibilityName>;
  /** `scan` is `dashpayVerifyScanned`'s claim id when the request answers an auto-accept code. */
  dashpaySendRequest(walletId: string, identity: string, to: string, scan: string | null, username: string | null, grant: string): Promise<ContactRequestOutcome>;
  dashpayMyUserLink(walletId: string, identity: string): Promise<string>;
  /** `text` may carry a bearer key: never in a query key, the store or a log. */
  dashpayVerifyScanned(walletId: string, text: string): Promise<ScannedContactInfo>;
  screenScanMode(): Promise<ScreenScanMode>;
  /** The QR texts of an image the open dialog chose; `null` when cancelled. */
  scanQrFile(): Promise<string[] | null>;
  /** The QR texts of an image (base64). */
  scanQrImage(data: string): Promise<string[]>;
  /** The QR texts of a screen region the user picks; `null` when cancelled. */
  scanQrScreen(): Promise<string[] | null>;
  cancelScreenScan(): Promise<null>;
  dashpayAcceptRequest(walletId: string, identity: string, from: string, grant: string): Promise<ContactRequestOutcome>;
  dashpayIgnoreContact(walletId: string, identity: string, contact: string): Promise<null>;
  dashpayUnignoreContact(walletId: string, identity: string, contact: string): Promise<null>;
  dashpaySetPrivateDetails(walletId: string, identity: string, contact: string, details: PrivateContactDetails, grant: string | null): Promise<PublishStateName>;
  dashpayEnableKeys(walletId: string, identity: string, grant: string): Promise<null>;
  dashpayEvents(walletId: string, identity: string, cursor: number | null, limit: number): Promise<DashPayEventPage>;
  dashpayMarkRead(walletId: string, identity: string, upTo: number): Promise<null>;
  /** The queued deep links, routed for `network` (U-01). */
  takeLinks(network: string): Promise<LinkRoute[]>;
  /** Where `text` leads (File ▸ Open URI…). */
  routeLink(network: string, text: string): Promise<LinkRoute>;
  /** The link stash (DP5-01): what waits, without its text; open one (a payment or contact
   * link once, `null` when gone); dismiss one. */
  stashedLinks(): Promise<StashedLinkInfo[]>;
  openStashedLink(linkId: string): Promise<LinkRoute | null>;
  dismissStashedLink(linkId: string): Promise<null>;
  /** DP5-02: an invitation's status by its stash id; Join's paste stashes one (DP5-03 D14). */
  invitationStatus(linkId: string): Promise<InvitationStatus>;
  stashInvitation(link: string): Promise<string>;
  /** "Sign in to an app" (App Connect): every call names the request by its inbox id; the request
   * and its return link stay in dw-app, which opens the return link itself. */
  appConnectSheet(walletId: string, linkId: string): Promise<ConnectSheet>;
  appConnectQuote(walletId: string, linkId: string, choice: ConnectChoice): Promise<ConnectQuote>;
  appConnectApprove(walletId: string, linkId: string, choice: ConnectChoice, grant: string): Promise<ConnectDone>;
  appConnectRetrySend(walletId: string, linkId: string): Promise<ConnectDone>;
  appConnectDeny(linkId: string): Promise<null>;
  appConnectReturn(linkId: string): Promise<null>;
  appConnectDismiss(linkId: string): Promise<null>;
  appConnectList(walletId: string, identity: string): Promise<ConnectedApps>;
  appConnectDisconnectQuote(walletId: string, identity: string, request: string): Promise<DisconnectQuote>;
  appConnectDisconnect(walletId: string, identity: string, request: string, grant: string): Promise<DisconnectDone>;
  /** "Review signing request" (`dashpay://sign`): every call names the request by its inbox id;
   * the transition bytes and return link stay in dw-app. */
  appSignSheet(walletId: string, linkId: string): Promise<SignSheet>;
  appSignApprove(walletId: string, linkId: string, grant: string): Promise<SignDone>;
  appSignRetryBroadcast(walletId: string, linkId: string): Promise<SignDone>;
  appSignDeny(linkId: string): Promise<null>;
  appSignReturn(linkId: string): Promise<null>;
  appSignDismiss(linkId: string): Promise<null>;
  /** What the native menus and the tray mirror. */
  shellSync(sync: ShellSync): Promise<null>;
  // Tools (U-05); `nodeInfo` above.
  warnings(): Promise<NodeWarning[]>;
  consoleCommands(): Promise<ConsoleCommand[]>;
  /** The line with sensitive arguments replaced by `(…)`; `console.parse_error` when it does not parse. */
  consoleRedact(line: string): Promise<string>;
  consoleExecute(walletId: string | null, line: string, grantId: string | null): Promise<ConsoleOutput>;
  peers(): Promise<PeerSummary[]>;
  /** Drops every connection and dials again. */
  rotatePeers(): Promise<null>;
  rescan(from: RescanStart, answer: WifiAnswer | null): Promise<null>;
  rescanProgress(): Promise<RescanStatus | null>;
  cancelRescan(): Promise<boolean>;
  stopSpv(): Promise<null>;
  /** Whether a payment that waits for Dash on its way to the Dash wallet can start now. */
  paymentSync?(walletId: string): Promise<PaymentSyncName>;
  startSpv(): Promise<null>;
  /** Whether a phone's sync waits for Wi-Fi. */
  syncWait(): Promise<SyncWait>;
  /** Keeps the answer to "Wait for Wi-Fi?" until its download is through. `forImport`: an import begins only
   * once this is back, and `wifiImportEnded` takes the number it returns. */
  answerWifi(answer: WifiAnswer, forImport: boolean): Promise<number>;
  /** `failed`: the import added no wallet, so its answer goes and the one before it holds again. */
  wifiImportEnded(answer: number, failed: boolean): Promise<null>;
  /** Stops the sync, deletes the headers and filters, and lets the sync go on, whatever the reset did. `answer`: to
   * "Wait for Wi-Fi?", if it was asked; it counts only once the reset has succeeded. */
  resetChainData(answer: WifiAnswer | null): Promise<null>;
  /** Open wallets whose history starts before the stored block data; `null`: none, or no data yet. */
  historyGap(): Promise<WalletHistoryGap | null>;
  setBirthHeight(walletId: string, height: number, answer: WifiAnswer | null): Promise<null>;
  /** Abandons the unconfirmed transactions that aren't InstantSend-locked (`null`: every wallet) and
   * schedules a rescan; returns how many. */
  dropUnconfirmed(walletId: string | null): Promise<number>;
  registrations(walletId: string): Promise<RegistrationStatus[]>;
  /** The costs of registering `request` (DP1-02); local for a non-contested name. */
  registrationQuote(walletId: string, request: RegistrationRequest): Promise<RegistrationQuote>;
  registrationResumeGrant(walletId: string, draft: string): Promise<GrantRequest>;
  resolveStuckFunding(walletId: string, step: string, grant: string): Promise<BroadcastOutcome>;
  // The registration wizard (DP1-09).
  /** The label's rule checklist; offline, needs no wallet. */
  checkUsername(label: string): Promise<UsernameCheck>;
  /** The label's checklist verdict, then the network's. */
  nameAvailability(walletId: string, label: string): Promise<NameAvailability>;
  /** Starts a registration under `grant`; the draft id. Progress is `registrations`. */
  startRegistration(walletId: string, request: RegistrationRequest, grant: string): Promise<string>;
  /** `startRegistration` past the earlier registrations `past` whose funding is unknown, once the
   * user confirmed the wedge copy (m4 §2.2 "In progress"). */
  startRegistrationPastUnknownFunding(walletId: string, request: RegistrationRequest, grant: string, past: string[]): Promise<string>;
  /** `grant` is needed exactly when the row waits `unlock` or `authorize`. */
  resumeRegistration(walletId: string, draft: string, grant: string | null): Promise<null>;
  discardRegistration(walletId: string, draft: string): Promise<null>;
  /** Tools ▸ Repair "Finish transfers". */
  finishAssetLocks(walletId: string, grant: string): Promise<FinishReport>;
  /** A name for `identity`, paid from its credits. */
  registerName(walletId: string, identity: string, label: string, grant: string): Promise<NameOutcome>;
  // My Profile and the top-up (DP1-10).
  /** Asks Platform for the identity's balance; the answer arrives as `Platform{Identities}`. */
  identityRefreshBalance(walletId: string, identity: string): Promise<string | null>;
  // Settings ▸ Advanced ▸ Identities (DP6-01).
  identityDetail(walletId: string, identity: string): Promise<IdentityDetail>;
  /** Keys and revision from Platform, then the balance; the detail after. */
  identityRefresh(walletId: string, identity: string): Promise<IdentityDetail>;
  identityRefreshAll(walletId: string): Promise<IdentityRefresh[]>;
  /** Any identity by id or username, read-only; `null` when Platform has none. */
  identityFind(walletId: string, query: string): Promise<FoundIdentity | null>;
  setMainIdentity(walletId: string, identity: string): Promise<null>;
  setMainName(walletId: string, identity: string, label: string | null): Promise<null>;
  /** Same-seed discovery under an `identityScan` grant; how many identities it found. */
  discoverIdentities(walletId: string, grant: string): Promise<number>;
  contestStatus(walletId: string, identity: string, label: string): Promise<ContestStatus>;
  /** Any identity's avatar thumbnail, verified against its profile (DP4-02); `null` without one or while
   * "Load contact pictures" is off; `avatar.hash_mismatch` and the fetch errors show initials. */
  dashpayAvatar(walletId: string, identity: string, size: AvatarSizeName): Promise<AvatarThumbnail | null>;
  // Edit Profile and the pictures toggle (DP4-03).
  dashpayTipAddresses(walletId: string, identity: string, username: string | null): Promise<TipAddresses>;
  dashpayUpdateTipAddress(walletId: string, identity: string, change: TipChange, grant: string): Promise<null>;
  dashpayPreviewTipAddress(walletId: string, identity: string, kind: TipKindName): Promise<string>;
  /** What the wallet's own `identity` publishes that isn't this wallet's; all `null` when every one is. */
  dashpayUnownedTipAddresses(walletId: string, identity: string): Promise<TipAddresses>;
  dashpayReplaceTipAddresses(walletId: string, identity: string, changes: TipChange[], grant: string): Promise<null>;
  dashpayProfileLimits(walletId: string): Promise<DashPayProfileLimits>;
  /** Publishes the whole profile under a `platformOp` grant; nothing to change uses no grant. */
  dashpayUpdateProfile(walletId: string, identity: string, edit: ProfileEditArgs, grant: string): Promise<null>;
  /** A file, URL or Gravatar as an engine-re-encoded candidate (DP4-02); a URL is fetched now. */
  dashpayPrepareAvatar(walletId: string, source: AvatarSourceArgs): Promise<AvatarCandidateInfo>;
  dashpayAvatarUploadAvailable(walletId: string): Promise<boolean>;
  /** Uploads a `file` candidate; the URL it is published under. */
  dashpayUploadAvatar(walletId: string, candidate: string): Promise<string>;
  /** "Load contact pictures" for the window's network (DP4-02 D17). */
  loadContactPictures(): Promise<boolean>;
  setLoadContactPictures(on: boolean): Promise<null>;
  creditsTopUpQuote(walletId: string, identity: string, duffs: number): Promise<TopUpQuote>;
  creditsTopUp(walletId: string, identity: string, duffs: number, grant: string): Promise<TopUpOutcome>;
  creditsPendingTopUps(walletId: string): Promise<PendingTopUp[]>;
  /** Top-up fundings whose outcome is unknown: Tools ▸ Repair resolves them. */
  creditsStuckTopUpFundings(walletId: string): Promise<StuckTopUpFunding[]>;
  creditsResumeTopUp(walletId: string, txid: string, grant: string): Promise<TopUpOutcome>;
  creditsResolveTopUp(walletId: string, txid: string): Promise<null>;
  /** DP6-02: what a withdrawal takes and pays out; `all` keeps the network's fee in reserve. */
  creditsWithdrawQuote(walletId: string, identity: string, amount: WithdrawAmount): Promise<WithdrawQuote>;
  /** Withdraws to a Dash address under the quote's `platformOp` grant. */
  creditsWithdraw(walletId: string, identity: string, to: string, amount: WithdrawAmount, grant: string): Promise<WithdrawOutcome>;
  /** C-routes D-C6: moving credits to the wallet's own Platform address; `all` keeps the fee in reserve. */
  creditsWithdrawToPlatformQuote(walletId: string, identity: string, amount: WithdrawAmount): Promise<WithdrawToPlatformQuote>;
  /** Moves credits to `to`, one of the wallet's own Platform addresses, under the quote's `platformOp` grant. */
  creditsWithdrawToPlatform(walletId: string, identity: string, to: string, amount: WithdrawAmount, grant: string): Promise<WithdrawToPlatformOutcome>;
  /** C-routes D-C3: what a top-up of `identity` from the Platform addresses gives, its fee and grant; `all` keeps the fee band on the first input. */
  creditsTopUpFromPlatformQuote(walletId: string, identity: string, amount: WithdrawAmount): Promise<TopUpFromPlatformQuote>;
  /** Tops up `identity` from the Platform addresses under the quote's `platformOp` grant. */
  creditsTopUpFromPlatform(walletId: string, identity: string, amount: WithdrawAmount, feeInput: PlatformAddressRow | null, grant: string): Promise<TopUpFromPlatformOutcome>;
  /** The page has the answer with `receipt`: a withdrawal, or a transfer to an own Platform address, that went through. */
  creditsWithdrawalReceived(walletId: string, receipt: string): Promise<null>;
  /** The identity's withdrawals on Platform, newest first. */
  creditsWithdrawals(walletId: string, identity: string): Promise<Withdrawal[]>;
  addressBook(walletId: string, purpose: AddressPurposeName | null): Promise<AddressBookEntry[]>;
  saveAddressBookEntry(walletId: string, address: string, label: string, purpose: AddressPurposeName, replace: boolean): Promise<AddressBookEntry>;
  deleteAddressBookEntry(walletId: string, address: string): Promise<null>;
  signMessage(walletId: string, address: string, message: string, grantId: string): Promise<string>;
  verifyMessage(address: string, signature: string, message: string): Promise<VerifyMessageResult>;
  analyzePsbt(walletId: string | null, psbt: string): Promise<PsbtAnalysis>;
  signPsbt(walletId: string, psbt: string, grantId: string): Promise<string>;
  broadcastPsbt(psbt: string, draft?: number): Promise<string>;
  /** dash-qt "Create Unsigned": the draft as a base64 PSBT; signs and reserves nothing. */
  draftCreateUnsigned(draft: number): Promise<string>;
  lockOutpoints(walletId: string, outpoints: OutPoint[]): Promise<null>;
  unlockOutpoints(walletId: string, outpoints: OutPoint[]): Promise<null>;
  // Files from the OS's dialogs (U-05 D2; screens go through app/files.ts).
  openFile(purpose: FilePurpose): Promise<OpenedFile | null>;
  saveFileAs(purpose: FilePurpose, suggestedName: string, data: string): Promise<string | null>;
  chooseFilePath(purpose: FilePurpose, save: boolean, suggestedName: string | null): Promise<string | null>;
  /** Deletes a phone's copy of a picked file: its import ended or was given up. */
  forgetPickedFile(path: string): Promise<null>;
  // Governance (MG-09 over BL-232's binding; mg-engine §2). Reads answer `governance.not_synced`
  // until a run reached `synced`; the clock, the info and the sync state need only the tip.
  governanceSyncEnabled(): Promise<boolean>;
  governanceSetSyncEnabled(enabled: boolean): Promise<null>;
  governanceSyncState(): Promise<GovernanceSyncState>;
  governanceResync(): Promise<null>;
  governanceClock(): Promise<GovernanceClock>;
  governanceInfo(): Promise<GovernanceInfo>;
  /** The next `count` superblocks (at most 24), for the proposal form. */
  governanceUpcomingSuperblocks(count: number): Promise<SuperblockDate[]>;
  governanceProposals(query: ProposalQuery): Promise<ProposalRow[]>;
  governanceProposal(hash: string): Promise<ProposalDetail>;
  /** The masternodes whose voting key the wallet's keychain derives, with their votes seen on `proposal`. */
  governanceVotingMasternodes(walletId: string, proposal: string): Promise<VotingMasternode[]>;
  /** One vote per masternode under one `governance` grant; one result each, in order. */
  governanceVote(walletId: string, proposal: string, outcome: VoteOutcomeName, masternodes: string[], grant: string): Promise<VoteCast[]>;
  governancePreviewProposal(walletId: string, draft: ProposalDraft): Promise<ProposalPreview>;
  /** Pays the 1 DASH fee under a `spend` grant and saves the proposal; it submits on its own. */
  governanceCreateProposal(walletId: string, draft: ProposalDraft, grant: string): Promise<MyProposal>;
  governanceMyProposals(walletId: string): Promise<MyProposal[]>;
  /** [Submit] (MG-06 D24). */
  governanceSubmitProposal(walletId: string, hash: string): Promise<MyProposal>;
  // Contested DPNS names (MG-11 over MG-07): need the SPV masternode list and Platform, not
  // governance sync.
  /** One page of open contests, the wallet's masternodes that can vote on names, the vote limit, and `nextCursor`. */
  governanceContestedNames(walletId: string, cursor: string | null): Promise<ContestedNames>;
  /** One name vote per masternode under one `governance` grant; one result each, in order. */
  governanceVoteName(walletId: string, label: string, choice: NameChoice, masternodes: string[], grant: string): Promise<NameVoteCast[]>;
  // My masternodes (MG-10 S1 over mn-engine §2.1–§2.2 and the keychain, m3-engine §2.5).
  mnListState(): Promise<MasternodeListState>;
  mnList(walletId: string): Promise<MasternodeOverview>;
  mnMasternode(walletId: string, proTxHash: string): Promise<MasternodeDetail>;
  /** Newest first; with `since` (Unix seconds), only those at or after it. */
  mnPayouts(walletId: string, proTxHash: string, since: number | null): Promise<MasternodePayout[]>;
  /** By ProTx hash or `ip[:port]`; refuses anything else. */
  mnFind(query: string): Promise<ListedMasternode[]>;
  mnEvonodeCredits(proTxHash: string): Promise<EvonodeCredits>;
  mnWithdrawalQuote(walletId: string, proTxHash: string): Promise<MnWithdrawalQuote>;
  mnReviewWithdrawal(request: MnWithdrawalRequest): Promise<MnWithdrawalReview>;
  mnWithdrawCredits(walletId: string, request: MnWithdrawalRequest, retryId: string | null, grant: string): Promise<MnWithdrawal>;
  mnWithdrawals(proTxHash: string): Promise<MnWithdrawal[]>;
  mnRecheckWithdrawal(id: string): Promise<MnWithdrawal>;
  mnMarkWithdrawal(id: string, mark: MnWithdrawalMark): Promise<MnWithdrawal>;
  mnTrack(proTxHash: string, label: string | null): Promise<ListedMasternode>;
  mnUntrack(proTxHash: string): Promise<UntrackOutcome>;
  mnSetLabel(proTxHash: string, label: string | null): Promise<null>;
  /** Needs an unlocked vault; the key is never echoed. */
  mnAttachKey(proTxHash: string, role: AttachedKeyRoleName, key: string): Promise<KeyCheckName>;
  mnDetachKey(proTxHash: string, role: AttachedKeyRoleName): Promise<boolean>;
  /** Many keys at once, one a line (`key` or `key:proTxHash`). `unlisted`: the user says what stands beside a
   * WIF is a ProTx hash, so one the wallet doesn't know as a masternode is looked up on Platform; of two 64-hex
   * values neither is. Needs an unlocked vault; no key is echoed. */
  mnImportKeys(text: string, unlisted: boolean): Promise<KeyImportLine[]>;
  /** The same from a file the app reads itself; `null` when the user cancelled. */
  mnImportKeysFile(unlisted: boolean): Promise<KeyImportLine[] | null>;
  mnKeys(walletId: string, role: MasternodeKeyRoleName, start: number, count: number): Promise<MasternodeKeyInfo[]>;
  /** Consumes a `revealSecret` grant; the result is secret and never cached. */
  mnRevealKey(walletId: string, role: MasternodeKeyRoleName, index: number, grant: string): Promise<RevealedMasternodeKey>;
  // Registration (MG-10 S2 over mn-engine §2.3).
  /** The keychain keys a registration of `kind` would use; public data only. */
  mnRegistrationKeys(walletId: string, kind: MasternodeTypeName): Promise<ProTxKeys>;
  /** Checks and plans; locks, issues and signs nothing. */
  mnPreviewRegistration(walletId: string, request: MnRegistrationRequest): Promise<MnRegistrationPreview>;
  /** FundNew or ExistingUtxo, under a `masternodeOp` grant. */
  mnRegister(walletId: string, request: MnRegistrationRequest, grant: string): Promise<ProTxOperation>;
  /** External: saves `needs_signature` with the message to sign. No grant. */
  mnPrepareExternalRegistration(walletId: string, request: MnRegistrationRequest): Promise<ProTxOperation>;
  mnRefreshExternalRegistration(walletId: string, operation: string): Promise<ProTxOperation>;
  mnSubmitExternalRegistration(walletId: string, operation: string, signature: string, grant: string): Promise<ProTxOperation>;
  mnReleaseCollateral(walletId: string, proTxHash: string): Promise<null>;
  mnLockCollateral(walletId: string, proTxHash: string): Promise<null>;
  /** Plans a ProUpRegTx (owner-signed: voting key, operator public key, payout); signs nothing (MG-10 S3). */
  mnPreviewUpdateRegistrar(walletId: string, request: UpdateRegistrarRequest): Promise<UpdateRegistrarPreview>;
  /** Signs with the owner key and sends, under a `masternodeOp` grant covering the preview's `totalDebit`. */
  mnUpdateRegistrar(walletId: string, request: UpdateRegistrarRequest, grant: string): Promise<ProTxOperation>;
  /** The wallet's ProTx operations, states derived on this read. */
  mnOperations(walletId: string): Promise<ProTxOperation[]>;
  /** Sends a signed operation that didn't go out again, under a `masternodeOp` grant covering its `debit`. */
  mnResendOperation(walletId: string, operation: string, grant: string): Promise<ProTxOperation>;
  /** Deletes an operation that was never handed to the network. */
  mnDiscardOperation(walletId: string, operation: string): Promise<null>;
  // Shared masternodes (MG-10b S5 over mn-engine §2.4): sessions up to approval.
  mnSharedCapability(walletId: string): Promise<SharedCapability>;
  mnSharedSessions(walletId: string): Promise<SharedSession[]>;
  /** Sessions whose stored record no longer reads; Discard frees one while `discardable`. */
  mnSharedUnreadable(walletId: string): Promise<UnreadableSession[]>;
  mnSharedSession(walletId: string, session: string): Promise<SharedSession>;
  /** A shared masternode's shares from history, with or without its session (MG-10 S6). */
  mnSharedShares(walletId: string, proTxHash: string): Promise<SharedShares>;
  /** Stored standbys, described; their signed bytes stay in Rust. */
  mnSharedStandby(walletId: string, proTxHash: string): Promise<Standby[]>;
  /** Reserves the coordinator's share and the fee; signs nothing. */
  mnSharedStart(walletId: string, request: StartSharedRequest): Promise<SharedOutcome>;
  mnSharedSetFee(walletId: string, session: string, fee: number): Promise<SharedOutcome>;
  /** Reserves exactly the share; signs nothing. */
  mnSharedJoin(walletId: string, session: string, request: JoinSharedRequest): Promise<SharedOutcome>;
  mnSharedMessage(walletId: string, session: string): Promise<SharedMessage>;
  /** Consumes a `masternodeOp` grant of 0. */
  mnSharedLock(walletId: string, session: string, revision: number, grant: string): Promise<SharedOutcome>;
  mnSharedUnlock(walletId: string, session: string): Promise<SharedOutcome>;
  /** Consumes a `masternodeOp` grant of 0. */
  mnSharedApprove(walletId: string, session: string, consentHash: string, grant: string): Promise<SharedOutcome>;
  /** Only while `discardable`; releases the reserved coins. */
  mnSharedDiscard(walletId: string, session: string): Promise<null>;
  /** Only while `abandonCharge` is set: spends every reserved coin back to the wallet under a
   * `masternodeOp` grant of that charge. */
  mnSharedAbandon(walletId: string, session: string, grant: string): Promise<SharedSession>;
  /** Only while `resendAbandonCharge` is set: the latest spend back's saved bytes again, under a
   * `masternodeOp` grant of that charge. */
  mnSharedResendAbandon(walletId: string, session: string, grant: string): Promise<SharedSession>;
  /** The same for a session this wallet can no longer read. */
  mnSharedAbandonUnreadable(walletId: string, session: string, grant: string): Promise<UnreadableSession>;
  /** Refused on mainnet (`app.shared_send_off`) before the engine. Grant: `masternodeOp{session.debit}`. */
  mnSharedSign(walletId: string, session: string, grant: string): Promise<SharedOutcome>;
  mnSharedSend(walletId: string, session: string, grant: string): Promise<SharedOutcome>;
  mnSharedImport(walletId: string, text: string, target: string | null): Promise<SharedImport>;
  /** The open dialog runs in dw-app; the file's text never reaches the renderer. `null` on cancel. */
  mnSharedImportFile(walletId: string, target: string | null): Promise<SharedImport[] | null>;
  // Shared masternode maintenance (MG-10 S6). Sends refuse on mainnet (`app.shared_send_off`).
  /** What a dissolution alone would build; signs nothing. */
  mnSharedPreviewDissolve(walletId: string, request: DissolveRequest): Promise<DissolvePreview>;
  /** A `masternodeOp` grant covering the preview's `totalDebit`. */
  mnSharedDissolve(walletId: string, request: DissolveRequest, grant: string): Promise<ProTxOperation>;
  /** A `masternodeOp` grant covering each own share's penalty and fee; sends nothing. */
  mnSharedCreateStandby(walletId: string, proTxHash: string, fee: number, grant: string): Promise<Standby[]>;
  /** The save dialog runs in dw-app and writes the file; only its name comes back. `null` on cancel. */
  mnSharedExportStandby(walletId: string, proTxHash: string, share: number, fee: number, grant: string): Promise<string | null>;
  mnSharedSendStandby(walletId: string, proTxHash: string, share: number, fee: number, variant: StandbyVariantName, grant: string): Promise<ProTxOperation>;
  /** A `masternodeOp` grant covering the fee. */
  mnSharedStartDissolveTogether(walletId: string, request: DissolveRequest, grant: string): Promise<SharedOutcome>;
  /** A `masternodeOp` grant of 0; reserves the fee coins. */
  mnSharedStartKeyChange(walletId: string, request: KeyChangeRequest, grant: string): Promise<SharedOutcome>;
  mnSharedApproveMaintenance(walletId: string, session: string, grant: string, acceptActorFee: boolean): Promise<SharedOutcome>;
  /** A dissolution together only (`app.shared_send_unsupported` for a key change). */
  mnSharedSendMaintenance(walletId: string, session: string, grant: string): Promise<MaintenanceSent>;
  walletconnectStatus(): Promise<WalletConnectStatus>;
  walletconnectPair(uri: string): Promise<WalletConnectPairing>;
  walletconnectProposals(): Promise<WalletConnectProposal[]>;
  walletconnectApproveProposal(proposalHandle: string, walletId: string): Promise<WalletConnectSession>;
  walletconnectRejectProposal(proposalHandle: string): Promise<null>;
  walletconnectSessions(): Promise<WalletConnectSession[]>;
  walletconnectDisconnect(topic: string): Promise<null>;
  walletconnectResetSavedSessions(): Promise<null>;
  walletconnectRetrySave(): Promise<null>;
  /** Subscribes to engine events; returns the unsubscribe function. */
  onEvent(listener: (event: AppEvent) => void): Promise<() => void>;
  /** Subscribes to the shell's events (menus, tray, deep links). */
  onShellEvent(listener: (event: ShellEvent) => void): Promise<() => void>;
  /** The clock and locale the screens format dates with (fixed in fixtures). */
  now(): Date;
  /** The display locale: names, prices and dates. */
  readonly locale: string | undefined;
  /** The system's own locale, for its region (the first local currency); never the UI language. */
  readonly regionLocale: string | undefined;
}

const KNOWN_CODES: ReadonlySet<string> = new Set(ERROR_CODES);

/** Every command rejects with an `AppError` (dw-app's error union). */
export function isAppError(e: unknown): e is AppError {
  return (
    typeof e === "object" &&
    e !== null &&
    typeof (e as { code?: unknown }).code === "string" &&
    KNOWN_CODES.has((e as { code: string }).code) &&
    typeof (e as { message?: unknown }).message === "string"
  );
}

/** True when `e` is an `AppError` with `code`. */
export function hasCode(e: unknown, code: ErrorCode): e is AppError {
  return isAppError(e) && e.code === code;
}

/** Seconds the vault asks to wait before the next attempt (`vault.throttled`,
 * `vault.wrong_passphrase`); 0 when it asks for none. */
export function retryAfterSecs(e: unknown): number {
  if (!isAppError(e)) return 0;
  if (e.data?.kind === "retryAfter") return e.data.secs;
  if (e.data?.kind === "wrongPassphrase") return e.data.retryAfterSecs ?? 0;
  return 0;
}

/** `app.pin_wrong`'s attempts left before the PIN is destroyed, from the first wrong one; `null` on a
 * wallet whose last attempt destroys nothing (or for any other error). */
export function pinAttemptsLeft(e: unknown): number | null {
  return isAppError(e) && e.data?.kind === "pinWrong" ? e.data.attemptsLeft : null;
}

