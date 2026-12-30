import type { Tree } from "../core";

export const components = {
  /** What a PIN step approves, above its dots (components/stepSummary.tsx): the action with its amount
   * on one line, never cut; to whom or on what on a second line, cut in the middle. */
  pinStep: {
    action: {
      send: "Send {amount}",
      shield: "Shield {amount}",
      unshield: "Unshield {amount}",
      topUp: "Top Up {amount}",
      withdraw: "Withdraw {amount}",
      move: "Move {amount}",
      return: "Return {amount}",
    },
    /** What arrives when the review says "about" or "at least" of it. */
    actionAbout: {
      send: "Send about {amount}",
      shield: "Shield about {amount}",
      unshield: "Unshield about {amount}",
      topUp: "Top Up about {amount}",
      withdraw: "Withdraw about {amount}",
      move: "Move about {amount}",
      return: "Return about {amount}",
    },
    actionAtLeast: {
      send: "Send at least {amount}",
      shield: "Shield at least {amount}",
      unshield: "Unshield at least {amount}",
      topUp: "Top Up at least {amount}",
      withdraw: "Withdraw at least {amount}",
      move: "Move at least {amount}",
      return: "Return at least {amount}",
    },
    /** The second line: whom or what for, after each action. */
    tail: {
      send: "to {who}",
      /** A contact, with what tells two of one name apart (its `@username` or short id). */
      sendContact: "to {name} {sub}",
      shield: "to {who}",
      unshield: "to {who}",
      topUp: "to {who}",
      withdraw: "to {who}",
      move: "to {who}",
      return: "to {who}",
      cancel: "to {who}",
      /** An app's name is its own claim: quoted, as App Connect's review shows it, with “ and ” in every language. */
      signIn: "to “{who}”",
      app: "“{who}”",
      vote: "on {what}",
    },
    signIn: "Sign in, up to {amount}",
    signInNoLimit: "Sign in",
    cancelTransfer: "Cancel this transfer of {amount}",
    finish: "Finish this transfer of {amount}",
    /** Finish transfers / Finish all, with the most their PIN approves. */
    finishTransfers: "Finish transfers, up to {amount}",
    /** A registration's Continue: the most its PIN approves; its username on the second line. */
    continueRegistration: "Continue registration, up to {amount}",
    combine: "Combine {coins} coins, fee {amount}",
    /** A PSBT the wallet signs: what its inputs from this wallet pay in all. */
    signTotal: "Sign, total {amount}",
    recover: "Recover {amount}",
    recoverTo: "to your own Shielded balance",
    recoverToPlatform: "to your Platform balance",
    buy: "Buy for {amount}",
    list: "List for {amount}",
    delist: "Remove from sale",
    transferName: "Transfer this name",
    nameTo: "{name} to {who}",
    saveProfile: "Save your profile",
    publishTip: "Publish this payment address",
    /** The usernames, or the identity's ID, stand on the line under it. */
    takeOver: "Move this identity to your wallet",
    removeTip: "Remove this payment address",
    ownAddress: "Put your own address back",
    disconnect: "Disconnect",
    disconnectFee: "Disconnect, fee {amount}",
    startRegistration: "Start a new registration",
    register: "Register, {amount}",
    vote: { yes: "Vote Yes", no: "Vote No", abstain: "Vote Abstain" },
    changeKeys: "Change keys or payout",
    resendUpdate: "Resend change, up to {amount}",
    createProposal: "Create this proposal",
    setUp: "Set up this masternode",
    sendAgain: "Resend, up to {amount}",
    sendAgainExact: "Resend, {amount}",
    abandonShare: "Abandon share, {amount}",
    /** A shared masternode's steps: what each sends or signs, with the most it may take. */
    shared: {
      lock: "Lock the terms",
      approve: "Approve",
      approveFee: "Approve, fee {amount}",
      sendDissolution: "Send dissolution",
      sign: "Sign, up to {amount}",
      send: "Send, up to {amount}",
      resend: "Resend, up to {amount}",
      dissolve: "Dissolve share, up to {amount}",
      dissolveTogether: "Dissolve together, fee {amount}",
      createStandby: "Create standby, up to {amount}",
      exportStandby: "Save standby copy",
      sendStandby: "Send standby, up to {amount}",
      sendStandbyOther: "Send standby",
      keyChange: "Start key change",
    },
  },

  sheet: {
    close: "Close",
  },
  passphrase: {
    passphrase: "Passphrase",
    new: "New passphrase",
    repeat: "Repeat the passphrase",
    checking: "Checking…",
    strength: "Strength: {strength}",
  },
  /** The app PIN's pad (components/PinPad.tsx). */
  pin: {
    entered: "{count} of {total} entered",
    /** Under the dots after a refused PIN, as they shake. */
    wrong: "Wrong PIN",
    pad: "PIN pad",
    delete: "Delete",
  },
  toast: {
    dismiss: "Dismiss",
  },
  /** A phone's date picker (components/DateField.tsx): its header's buttons. */
  datePicker: {
    choose: "Choose the month and year",
    prev: { days: "Previous month", months: "Previous year", years: "Earlier years" },
    next: { days: "Next month", months: "Next year", years: "Later years" },
  },
  /** The search at the top of a long list of choices (a currency, a language). */
  choices: {
    search: "Search",
    noMatch: "No match",
  },
  /** A phone's − and + beside a whole-number setting; `name` is the setting's. */
  stepper: {
    less: "Decrease {name}",
    more: "Increase {name}",
  },
  /** The ways to read a QR code, one group of equal buttons wherever a screen takes one. */
  qrSources: {
    group: "Scan a QR code",
    camera: "Camera",
    screen: "Screen",
    /** Ends a screen-region pick under way. */
    cancelScreen: "Cancel",
    image: "Image",
  },
  /** Scan with Camera: the live-preview sheet the Camera source opens. */
  camera: {
    title: "Scan with Camera",
    preview: "Camera preview",
    hint: "Hold the QR code in front of the camera.",
    camera: "Camera",
    /** A camera the system gives no name. */
    unnamed: "Camera {n}",
    /** The picker before the system says which camera the preview uses. */
    default: "Default camera",
    starting: "Starting the camera…",
    tryAgain: "Try again",
    /** A phone whose shell opens the app's page in the OS settings, where the camera is turned back on. */
    openSettings: "Open Settings",
    denied: "DashPay Desktop is not allowed to use the camera.",
    deniedMac: "Turn on DashPay Desktop in System Settings ▸ Privacy & Security ▸ Camera, then try again.",
    deniedWindows: "Turn on camera access for desktop apps in Settings ▸ Privacy & security ▸ Camera, then try again.",
    deniedLinux: "If DashPay Desktop runs in a sandbox such as Flatpak or Snap, allow it to use the camera in your system's settings, then try again.",
    deniedIos: "Allow the camera in Settings ▸ DashPay.",
    deniedAndroid: "Allow the camera in Settings ▸ Apps ▸ DashPay.",
    noCamera: "No camera was found.",
    noCameraDetail: "Connect a camera, or open or paste an image of the QR code.",
    unavailable: "The camera could not be started.",
    unavailableDetail: "Another app may be using it. Close that app, or open or paste an image of the QR code.",
    unsupported: "Camera scanning is not available on this system.",
    unsupportedDetail: "The camera isn't supported here. Open or paste an image of the QR code instead.",
    paused: "The camera is off.",
    pausedDetail: "It turned off when DashPay Desktop went into the background.",
  },
  /** The phone's full-screen scanner (ScanScreen). */
  scanner: {
    title: "Scan QR code",
    paste: "Paste",
    image: "Choose image",
    torchOn: "Turn on the flashlight",
    torchOff: "Turn off the flashlight",
    nothingToPaste: "There is no text on the clipboard.",
    noCode: "No QR code was found in this image.",
    unknown: "Not a Dash code.",
  },
  /** The amount keypad on a phone (AmountInput). */
  keypad: {
    label: "Amount keypad",
    delete: "Delete",
    point: "Decimal point",
  },
  copy: {
    copied: "Copied",
    failed: "Could not copy",
    /** A copy button's name, made from the noun a screen passes ("address"). */
    value: "Copy {label}",
  },
  review: {
    copyAddress: "Copy address",
  },
  phrase: {
    preparing: "Preparing…",
    failed: "The recovery phrase can't be shown right now. Try again.",
    failedKeys: "This screen can't be opened right now. Try again.",
    tryAgain: "Try again",
    label: "Recovery phrase",
    copy: "Copy recovery phrase…",
    copyWarning: "Writing your phrase down is safer. Other apps can read your clipboard, and clipboard history can save or sync the words across devices. Anyone with them can take your Dash. Paste only into a trusted password manager. Passphrases aren’t included.",
    copyAnyway: "Copy anyway",
    copied: "Copied. After pasting, clear your clipboard and its history.",
    suggestions: "Suggestions",
    /** A phone's count of the words typed, of the phrase's length. */
    count: "{count} of {total}",
    /** A phone's button that puts the whole phrase from the clipboard into the field. */
    paste: "Paste",
    pasteEmpty: "The clipboard has no text to paste.",
    valid: "The recovery phrase is valid.",
    bip39: "BIP39 passphrase (optional)",
    /** A phone calls the BIP39 passphrase what it is to a first-time user: a word added to the phrase. */
    "bip39@mobile": "Extra recovery word (optional)",
    showBip39: "Show BIP39 passphrase",
    "showBip39@mobile": "Show extra recovery word",
    hideBip39: "Hide BIP39 passphrase",
    "hideBip39@mobile": "Hide extra recovery word",
    wallets: "Wallets",
    index: "{count}",
  },
  /** DataList on a phone: a table's rows as a list, its sort in a sheet. */
  dataList: {
    sortedBy: "Sorted by {column}",
    sortTitle: "Sort by",
    ascending: "Ascending",
    descending: "Descending",
    sortHint: "Choose the selected column again to reverse the order.",
  },
  coins: {
    caption: "Coins of this wallet",
    select: "Select",
    status: "Status",
    amount: "Amount ({unit})",
    party: "Address / Label",
    mixingRounds: { one: "{count} mixing round", other: "{count} mixing rounds" },
    change: "Change",
    use: "Use {amount} {unit} at {party}",
    useAll: "Use every coin at {address}",
    count: { one: "{count} coin", other: "{count} coins" },
    quantity: "Quantity",
    fee: "Fee",
    afterFee: "After fee",
    bytes: "Bytes",
    summaryChange: "Change",
    /** A coin a payment from before a restore sent, while that payment is unconfirmed (Q92 H1): the
     * Status cell's word, and the sentence it shows as its tooltip and description. */
    pendingUnproven: {
      short: "Pending",
      text: "This coin isn't spendable until the payment that sent it confirms.",
    },
    /** In Send's list, the Status of a coin on the CoinJoin account, or for a payment to a Shielded address of any
     * mixed coin: a payment from chosen coins doesn't take it, so it can't be ticked. "Fully mixed funds only" pays from those coins. */
    coinjoin: "CoinJoin coin",
    /** Someone else's payment, neither InstantSend-locked nor confirmed: only coin control spends
     * it, and a payment from it confirms after it. The Status cell's word and its tooltip. For a payment to
     * a Shielded address the word alone, also of the wallet's own change: that payment doesn't take it. */
    notLocked: {
      short: "Not locked yet",
      text: "A payment from this coin waits for the payment that brought it to confirm.",
    },
  },
  date: {
    /** A date and its time of day, each already formatted for the display locale. */
    at: "{date} at {time}",
    /** Earliest bound on an undated Shielded row's time in its details sheet. */
    after: "After {date}",
    /** Latest bound on an undated Shielded row's time in its details sheet. */
    before: "Before {date}",
    /** Bounded date window for an undated Shielded row spanning two calendar days, in its details sheet. */
    between: "{from} – {to}",
    /** Bounded time window on one calendar day in a row's details sheet. */
    betweenOnDay: "{date}, {from} – {to}",
  },
  history: {
    /** A CoinJoin round, collateral or denomination in the history: past activity, right with mixing off. */
    coinjoin: "CoinJoin",
    mixingGroup: { one: "CoinJoin · {count} transaction", other: "CoinJoin · {count} transactions" },
    /** The card for rows whose day is not known (as the phone wallets say it). */
    undated: "Date unknown",
    immature: "Immature, {blocks} blocks left",
    chainLocked: "ChainLocked",
    confirmations: { one: "{count} confirmation", other: "{count} confirmations" },
    caption: "Transactions",
    status: "Status",
    date: "Date",
    type: "Type",
    party: "Address / Label",
    amount: "Amount ({unit})",
    value: "Value ({currency})",
  },
  empty: {
    noTransactions: { title: "There are no transactions to display", "title@mobile": "No payments yet", message: "Payments you receive and send show up here." },
    historySyncing: { title: "Your history is still syncing", message: "Payments show up here as the wallet catches up." },
    historyStarting: { title: "The wallet is still starting", message: "Payments show up here once it has caught up." },
    historyStopped: { title: "Syncing has stopped", message: "Payments show up here once the wallet is syncing again." },
    historyUnreadable: { title: "Could not tell whether the wallet has caught up", message: "Payments show up here once that can be checked." },
    activityFiltered: { title: "Nothing matches these filters", },
    activitySearch: { title: "No results for “{query}”", },
    contacts: { title: "No contacts yet", },
    notifications: { title: "No notifications yet", },
    notificationsNoIdentity: { title: "No notifications yet", },
    addressSend: { title: "No sending addresses yet", },
    addressReceive: { title: "No receiving addresses yet", },
    addressSearch: { title: "No entry matches the search", },
    coins: { title: "No coins yet", },
    coinsStarting: { title: "The wallet is still starting", },
    coinsSyncing: { title: "Coins are still syncing", },
    coinsStopped: { title: "Syncing has stopped", },
    coinsUnreadable: { title: "Could not tell whether the wallet has caught up", },
    coinsHidden: { title: "Every coin here is a CoinJoin coin", },
    peers: { title: "No peers are connected", message: "Check your internet connection. The wallet keeps looking for peers." },
    join: { title: "Join DashPay", },
    wallet: { title: "No wallet on this network yet", message: "Create or restore a wallet to get started." },
    action: {
      receive: "Receive Dash",
      tryAgain: "Try again",
      clearFilters: "Clear filters",
      addContact: "Add contact",
      join: "Join DashPay",
      addAddress: "Add address",
      clearSearch: "Clear search",
      showAllCoins: "Show all coins",
    },
  },
} as const satisfies Tree;
