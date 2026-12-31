import type { Tree } from "../core";

export const activity = {
  /** Activity on a phone: one search field, the filters in a sheet, the active ones as chips. */
  list: {
    title: "Activity",
    search: "Search",
    searchLabel: "Search address, transaction id or label",
    /** A phone's narrower field. */
    exportCsv: "Export CSV",
    exporting: "Exporting…",
    exportEmpty: "There are no transactions to export yet.",
    exportRemoveRouteFilter: "Remove the masternode filter to export.",
    exportShielded: "Shielded activity is not exported.",
    shieldedHidden: "This view hides Shielded activity",
    showShielded: "Show Shielded activity",
    view: "View",
    modeList: "List",
    modeTable: "Table",
    filter: "Filters",
    /** The Filter button's name while filters are on. */
    filterOn: { one: "Filters, {count} on", other: "Filters, {count} on" },
    filterTitle: "Filters",
    /** The filter sheet's row that shows the tax category and the minimum amount. */
    moreFilters: "More filters",
    /** Its name while it is closed over a set tax category or minimum. */
    moreFiltersOn: { one: "More filters, {count} on", other: "More filters, {count} on" },
    type: "Type",
    transactionType: "Transaction type",
    date: "Date",
    minAmount: "Minimum amount",
    minAmountShort: "Min amount",
    minAmountInvalid: "Not an amount in {unit}: ignored",
    /** The chip of the minimum-amount filter; {amount} as typed, with its unit. */
    minAmountChip: "At least {amount}",
    /** A chip's remove button; {name} is the chip's text. */
    removeFilter: "Remove the filter {name}",
    clearAll: "Clear all",
    /** The filter sheet's close button once the matches are counted. */
    show: { one: "Show {count} transaction", other: "Show {count} transactions" },
    done: "Done",
    /** The tax category filter (history/taxCategory.ts), in the sheet and the window's filter row. */
    taxCategory: "Tax category",
    allCategories: "All categories",
    coinbaseIncome: "Coinbase income",
    loadFailed: "Could not load transactions",
    loading: "Loading transactions",
    loadingMore: "Loading more transactions…",
    loadMoreFailed: "Could not load more transactions.",
    countFooter: { one: "{count} transaction", other: "{count} transactions" },
    categories: {
      all: "All",
      sent: "Sent",
      received: "Received",
      shielded: "Shielded",
      mixing: "CoinJoin",
      rewards: "Rewards",
    },
    dateChoices: {
      all: "All",
      today: "Today",
      thisWeek: "This week",
      thisMonth: "This month",
      lastMonth: "Last month",
      thisYear: "This year",
    },
  },
  /** A transaction's label (QT-093); a phone calls it its note. */
  label: {
    title: "Label",
    placeholder: "Add a label",
    save: "Save",
    note: "Note",
    notePlaceholder: "Add a note",
  },
  /** The private note on a transaction, kept in the wallet and its backups. */
  note: {
    title: "Private note",
    placeholder: "Add a private note",
    save: "Save note",
    saved: "Saved.",
    failed: "The note couldn’t be saved. Try again.",
    /** A note this device kept from before notes moved into the wallet, which the wallet did not take:
     * it holds another note for the transaction, or this one is too long. Shown as it is. */
    earlier: "Earlier note on this device",
    removeEarlier: "Remove earlier note",
  },
  /** How a transaction counts for taxes. Internal: money that only moved between this wallet's own
   * coins (mixing, a payment to yourself). */
  tax: {
    title: "Tax category",
    /** The first option: the category the transaction gets by itself; {category} is one below. */
    automatic: "Automatic ({category})",
    income: "Income",
    expense: "Expense",
    transferIn: "Transfer in",
    transferOut: "Transfer out",
    internal: "Internal",
    failed: "The tax category couldn’t be saved. Try again.",
  },
  /** Activity ▸ Export: the file's format. */
  export: {
    title: "Export history",
    /** A filtered export leaves out what the filters hide: a tax file must say so before it is made. */
    intro: "Exports what your filters show.",
    format: "Format",
    core: "Dash Core CSV",
    taxReport: "Tax report",
    /** The file goes to an accountant or a tax service: the private notes in it are named. */
    taxReportHint: "Includes your private notes.",
    taxBit: "Tax software (TaxBit CSV)",
    export: "Export",
    exported: "Exported to {path}.",
    /** Dash Core's CSV is written by the engine, which doesn't know tax categories. */
    coreFiltered: "Off while a tax category filter is on.",
    failed: "The history could not be exported. {reason}",
  },
  abandon: {
    sweepResendHint: "Use Resend to finish moving these mixed coins.",
    sweepResendQuestion: "Send this move again? There's no new fee.",
    sweepResendConfirm: "Resend move",
    sweepResendCancel: "Keep abandoned",
    sweepResendUnknown: "Couldn't confirm it was sent.",
    spending: "Abandon this transaction? It may still go through. Before paying again, make sure it can no longer confirm, or you could pay twice.",
    notSpending: "Abandon this transaction? It stops counting toward your balance. If it confirms anyway, it counts again.",
    unknownInputs:
      "Abandon this transaction? If it confirms anyway, it counts again. If you sent this payment, make sure it can no longer confirm before paying again, or you could pay twice.",
    rescanFirst: "Restart DashPay Desktop, run Rescan from the wallet's birth, then try Abandon again.",
    /** Beside Abandon on a payment whose coin is pending because it may never confirm
     * (`coins.pendingUnproven`). */
    unprovenParentHint:
      "This payment may never confirm. If it stays unconfirmed, you can abandon it. If it confirms anyway, it counts again.",
    /** In an abandoned payment's details while a rescan checks a coin it spent before giving it back. */
    checkingSpentCoins:
      "Checking the coins this payment used. Unspent ones come back to your balance when it's done.",
    /** The engine refused with `rescan_in_progress`: after a chain fork it catches up for about a block. */
    catchingUp: "The wallet is catching up with the network. Try again once it has finished.",
    /** In the details of a payment the user sent that still shows as Pending, and why its Abandon was refused.
     * InstantSend had locked it before the update to this version, and the app waits to hear of the lock again. */
    lockAwaited: "The network has already accepted this payment, so it can't be abandoned. It will confirm by itself.",
    settledChild:
      "This can't be abandoned: a later transaction that depends on it has already confirmed.",
    platformFunding:
      "This can't be abandoned: it pays for a Platform transfer, top-up or username that hasn't finished. DashPay Desktop keeps sending it until it does.",
    /** A saved transaction of {wallet} doesn't read; more than one wallet is open. */
    recordUnreadable:
      "DashPay Desktop can't read one of the transaction records in {wallet}, so Abandon and Remove unconfirmed transactions are unavailable in every wallet until it's fixed. To fix it, you'll remove {wallet} and restore it from its recovery phrase. First make sure you have that phrase and your own copies of any masternode keys or shared-masternode standbys you added, because the phrase doesn't restore them. Then, in {settings} ▸ {walletTab}, remove {wallet} and restore it with {addWallet} and its phrase. Its coins come back once it syncs. Wait until it has finished syncing before you use Abandon or Remove unconfirmed transactions in any wallet.",
    /** As `recordUnreadable`, with only {wallet} open. */
    recordUnreadableOnly:
      "DashPay Desktop can't read one of the transaction records in {wallet}, so Abandon and Remove unconfirmed transactions are unavailable until it's fixed. To fix it, you'll remove {wallet} and restore it from its recovery phrase. First make sure you have that phrase and your own copies of any masternode keys or shared-masternode standbys you added, because the phrase doesn't restore them. Then, in {settings} ▸ {walletTab}: add another wallet (a new one is fine), remove {wallet}, and restore it with {addWallet} and its phrase. Its coins come back once it syncs. Wait until it has finished syncing before you use Abandon or Remove unconfirmed transactions. You can remove the extra wallet afterwards.",
    /** Above the confirm, while the payment holds its hold from before a restore (Q92 H2). */
    restoredHint:
      "This payment was pending before the upgrade and hasn't confirmed since.",
    /** Instead of Abandon, while the restored wallet data is still being checked. */
    restoredGate: "You can abandon this payment once the wallet has synced.",
  },
  /** A transaction DashPay Desktop dropped itself because it can never confirm: its chip and status
   * word, and the line its details show for where the engine says its coins are. */
  status: {
    droppedLabel: "Dropped",
    /** Every coin of the wallet's own it used is back in the balance. */
    dropped:
      "This payment can never confirm. Any of your own Dash it used is back in your balance.",
    /** The drop holds its coins; {whatCanIDo} is the link label under Home's held amount. */
    droppedHeld:
      "This payment can never confirm. Its coins are held for now. To get back any that weren't spent, open {whatCanIDo} under the held amount on Home.",
    /** A running rescan brings its coins back. */
    droppedReleasing:
      "This payment can never confirm. The coins it used come back when the current check finishes.",
    /** No scan running brings a coin back; {tools} is the Tools screen, {rescan} its Rescan button. */
    droppedRescan:
      "This payment can never confirm. To get back the coins it used, open {tools} and run {rescan} from the wallet's birth.",
    /** A coin's funding block is below the wallet's birth; {birthTitle} is Repair's birth field. */
    droppedRescanFrom:
      "This payment can never confirm. To get back the coins it used, open {tools} and set {birthTitle} to {height} or lower.",
    /** A coin came from a transaction that isn't in a block yet. */
    droppedAwaitingFunding:
      "This payment can never confirm. The coins it used come back if the payment that funded them confirms.",
    /** The never-valid incoming transaction itself. */
    droppedClaim: "This transaction was never valid. It no longer counts toward your balance.",
    /** Home's link under the held amount, until Home names it itself. */
    whatCanIDo: "What can I do?",
  },
  /** The notice of payments dropped because what they spent came from an incoming transaction that
   * was never valid, shown once their coins are back, until dismissed. */
  invalidSource: {
    /** Home's one line; Details says why, and that nothing left the wallet. */
    line: "Payment of {amount} didn't go through",
    /** Two or more. */
    lineSeveral: {
      other: "{count} payments didn't go through",
    },
    details: "Details",
    dismiss: "Dismiss",
    /** The payment's details, under its status. */
    detail:
      "This payment to {recipient} used Dash from an incoming transaction that was never valid, so it couldn't go through. Nothing left your wallet. If {recipient} still needs paying, send it again.",
    /** A phone's: the address is the To row's, right under it. */
    "detail@mobile": "This payment used Dash from an incoming transaction that was never valid. Nothing left your wallet.",
  },
  /** Transaction details ▸ Details (QT-090, IOS-032). */
  detail: {
    /** The address row of a sent and of a received transaction. */
    to: "To",
    receivedWith: "Received with",
    /** After an address the wallet owns. */
    ownAddress: "(own address)",
    /** A phone's mark after an output's address: one of this wallet's addresses, or its change. */
    ownChip: "Yours",
    changeChip: "Change",
    rawTransaction: "Raw transaction",
    /** The row's copy button. */
    copyRawTransaction: "Copy raw transaction",
    /** Expands or collapses the full raw transaction hex under the row. */
    showRawTransaction: "Show full",
    hideRawTransaction: "Hide",
    /** A phone's OS share sheet for the transaction: its id and explorer link. */
    share: "Share",
    shareTitle: "Dash transaction",
    title: "Transaction details",
    loading: "Loading transaction",
    /** The heading of a transaction nothing better names. */
    untitled: "Transaction",
    status: {
      abandoned: "Abandoned",
      conflicted: "Conflicted",
      notAccepted: "Not accepted",
      instantSend: "InstantSend",
      waiting: "Waiting for confirmation",
      /** A mined or masternode reward that can't be spent yet. */
      maturing: "Maturing",
      confirmed: "Confirmed",
    },
    openExplorer: "View in explorer",
    openingExplorer: "Opening the explorer…",
    explorerFailed: "Could not open the explorer.",
    confirmationCount: { one: "{count} confirmation", other: "{count} confirmations" },
    /** A reward's wait until it can be spent; `count` is the blocks still to come. */
    availableIn: { one: "Available in {count} more block", other: "Available in {count} more blocks" },
    /** What the payment was worth then; `value` is an amount of money with its currency. */
    fiatAtTheTime: "{value} at the time",
    fiatWhenSent: "{value} when sent",
    fiatWhenReceived: "{value} when received",
    /** Hover text of that value; `source` is a price provider's name. */
    priceFrom: "Price from {date}, {time}, from {source}",
    priceSources: { ctx: "rates.ctx.com", bitPayDashCentral: "BitPay and DashCentral" },
    actions: "Actions",
    abandon: "Abandon transaction",
    /** Leaves Abandon's question without abandoning. */
    keep: "Keep it",
    /** Sends an unconfirmed transaction to the network again. */
    resend: "Resend",
    abandoned: "The transaction was abandoned.",
    resent: "The transaction was sent to the network again.",
    /** After Resend. It says nothing of the first time, which may have worked. */
    notResent: "Couldn't send the transaction again. Try again in a moment.",
    sentToContact: "Sent to contact",
    receivedFromContact: "Received from contact",
    viewContact: "View contact",
    valueNow: "Value now",
    /** The text the payer's request or payment carried. */
    message: "Message",
    details: "Details",
    networkFee: "Network fee",
    confirmations: "Confirmations",
    block: "Block",
    transactionId: "Transaction ID",
    copyTransactionId: "Copy transaction ID",
    size: "Size",
    bytes: { one: "{count} byte", other: "{count} bytes" },
    inputs: "Inputs ({number})",
    outputs: "Outputs ({number})",
    /** Hover text of an input whose amount is unknown. */
    foreignInput: "Not a wallet input",
    /** After an output's address: the coins that came back to this wallet. */
    changeAddress: "(change)",
  },
  /** The details of a Shielded or Platform-address row, from its own activity record. */
  sourceDetail: {
    title: "Transaction details",
    loading: "Loading details…",
    /** The record left the list while its details were open. */
    gone: "This activity is no longer listed.",
    status: {
      confirmed: "Confirmed",
      pending: "Pending",
      notAccepted: "Not accepted",
    },
    /** The text the sender attached to a Shielded payment. */
    memo: "Memo",
    from: "From",
    to: "To",
    /** The wallet's own Platform address that a Platform row changed. */
    platformAddress: "Platform address",
    fee: "Fee",
    /** A Platform send whose fee is the estimate it was charged. */
    feeEstimated: "Fee (estimated)",
    platformBlock: "Platform block",
    copyAddress: "Copy address",
    /** A Platform payment that may still go through: its way out moves the same funds to the Dash wallet. */
    moveToCore: "Move to Dash wallet",
    /** A Shielded spend a scan found that moved only this wallet's own change: what it cost is its fee, which scan
     * data cannot tell. */
    amountUnknown: "A restore found this spend from your Shielded balance, but not how much it spent: everything it moved came back to you as change, and the network fee it paid can't be read from what a restore sees.",
    /** A generic pending Shielded payment or move awaiting confirmation (not a held refusal). */
    pendingShieldedSpend: "Don't send it again: Activity shows it until it's confirmed.",
    /** A Shielded payment Platform refused when it was sent. */
    refusal: {
      /** Its funds ({amount}) stay held until DashPay Desktop proves it can no longer go through. */
      held: "Dash Platform hasn't accepted this payment, but still may. Don't send it again: both could go through. The Shielded funds it uses ({amount}) stay held until it goes through or no longer can, which can take hours, or days when Shielded is quiet.",
      /** As `held`, with no amount known. */
      heldNoAmount:
        "Dash Platform hasn't accepted this payment, but still may. Don't send it again: both could go through. The Shielded funds it uses stay held until it goes through or no longer can, which can take hours, or days when Shielded is quiet.",
      /** After DashPay Desktop proved it can no longer go through. */
      released: "This payment can no longer go through. Its Shielded funds are spendable again.",
    },
  },
  /** Transaction titles, status chips, and Table mode labels (format/tx.ts). */
  tx: {
    received: "Received",
    sent: "Sent",
    sentToYourself: "Sent to yourself",
    coinJoinSend: "CoinJoin Send",
    masternodeReward: "Masternode reward",
    mined: "Mined",
    providerTransaction: "Provider transaction (ProTx)",
    shield: "Shield",
    unshield: "Unshield",
    topUp: "Top Up",
    withdraw: "Withdraw",
    identityRegistration: "Identity created",
    invitation: "Invitation",
    usernameRegistration: "Username {username}",
    chipPending: "Pending",
    chipInstantSend: "InstantSend",
    chipConflicted: "Conflicted",
    chipAbandoned: "Abandoned",
    chipNotAccepted: "Not accepted",
    locked: "Locked",
    today: "Today",
    yesterday: "Yesterday",
    contactTo: "to {name}",
    contactFrom: "from {name}",
    notAvailable: "(n/a)",
    table: {
      recvWithAddress: "Received with",
      recvFromOther: "Received from",
      recvWithCoinJoin: "Received via CoinJoin",
      sendToAddress: "Sent to",
      sendToSelf: "Payment to yourself",
      generated: "Mined",
      coinJoinMixing: "CoinJoin Mixing",
      coinJoinCollateralPayment: "CoinJoin Collateral Payment",
      coinJoinMakeCollaterals: "CoinJoin Make Collateral Inputs",
      coinJoinCreateDenominations: "CoinJoin Create Denominations",
      coinJoinSend: "CoinJoin Send",
      platformTransfer: "Platform Transfer",
      dustReceive: "Dust Receive",
      dataTransaction: "Data",
      masternodeRegistration: "Masternode Registration",
      masternodeUpdate: "Masternode Update",
      assetLock: "Asset Lock",
      otherType: "Other",
    },
  },
  /** Platform and Shielded activity row titles and status lines (history/sourceRows.ts). */
  sourceRow: {
    platformIncoming: "Received on Platform",
    platformOutgoing: "Sent from Platform",
    platformSend: "Sent to a Platform address",
    recovered: "Recovered from an unfinished transfer",
    registrationRefund: "Username payment refund",
    replaced: "Replaced by a retry",
    mayLand: "May still go through",
    amountUnknown: "Amount not known",
    shieldedSentToPlatform: "Sent to Platform",
    shieldedReceived: "Received in Shielded",
    shieldedSent: "Sent from Shielded",
    shieldedPaid: "Paid from Shielded",
    shieldedChange: "Shielded change",
    contactPayment: "Paid from Platform",
    cancelMove: "Cancel of an earlier move",
    cancelPayment: "Cancel of an earlier payment",
  },
} as const satisfies Tree;
