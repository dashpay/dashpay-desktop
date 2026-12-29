import type { Tree } from "../core";

export const receive = {
  copyAddress: "Copy address",
  /** A phone's address is a button that copies it. */
  copyAddressOf: "Copy the address {address}",
  copyUsernameOf: "Copy the username {username}",
  /** The OS share sheet, on a phone. */
  share: "Share",
  /** A phone's one primary action on Receive: the share sheet, with the payment link. */
  shareAddress: "Share address",
  selector: {
    label: "Receive in",
    dash: "Dash",
    platform: "Platform",
    shielded: "Shielded",
  },
  qr: {
    tooLong: "Too much text for a QR code. Shorten the label or message.",
    failed: "Could not draw the QR code: {error}",
    ofAddress: "QR code of {address}",
  },
  dash: {
    title: "Your Dash address",
    loadFailed: "Could not load the receiving address: {error}",
    loading: "Loading address",
    linkNotReady: "The payment link is not ready yet.",
    copyLink: "Copy link",
    newAddress: "New address",
    /** Under a phone's code while nothing has been paid to it. */
    watching: "Waiting for a payment",
    gapLimit: "All your new addresses are waiting for payments. Use one of them.",
  },
  platform: {
    title: "Your Platform address",
    warning: "Most Dash wallets and exchanges cannot pay this address.",
    loading: "Loading Platform address",
    loadFailed: "Could not load the Platform address: {error}",
    /** Where a build keeps the Platform addresses off, in place of the address, its QR code and Copy. */
    mainnetOff: "Platform addresses don't work on this network yet. Use your Dash address.",
  },
  shielded: {
    title: "Your Shielded address",
  },
  fundraising: {
    open: "Fundraising address and viewing key",
    entry: "Raising money on a fundraiser site? It needs an address of its own and this wallet's viewing key.",
    title: "Fundraising address and viewing key",
    intro: "A fundraiser site shows how much its address has received. Give it this address and this wallet's viewing key. Payments to the address go to your Shielded balance, and you spend them like any other.",
    loading: "Loading the fundraising address",
    address: "Fundraising address",
    addressNote: "This is not the address Receive shows. Use it only for the fundraiser.",
    copyAddress: "Copy fundraising address",
    qr: "QR code of the fundraising address {address}",
    key: "Viewing key",
    hidden: "The viewing key is hidden.",
    show: "Show viewing key",
    statementTitle: "Before you publish the viewing key",
    statement: {
      sees: "It shows the amount, time and message of every payment this wallet's Shielded balance receives, at any of its addresses, past and future.",
      tokens: "On networks with shielded tokens, it also shows the tokens this wallet receives.",
      addresses: "Anyone with the key can also tell whether a shielded address is this wallet's, so anyone who has another of its shielded addresses, such as the one Receive shows, can tell the fundraiser is yours.",
      final: "It cannot be taken back.",
      limits: "It cannot spend. For payments from and to other shielded addresses, it does not show who paid or whom this wallet pays.",
      change: "It does show the change from this wallet's own shielded payments, so it shows when the wallet spends and how much it keeps, which can be enough to work out how much it sent.",
      public: "Money moved into Shielded from a Core address, a Platform address or an identity balance, or out to one, is public: anyone can see where it came from or went and the amount, and the key shows it was this wallet.",
    },
    separate: "Best is a wallet made only for the fundraiser, so the key shows nothing else.",
    received: {
      one: "This wallet's Shielded balance has been used before: there is 1 past payment the key would show too. Create a separate wallet for the fundraiser.",
      other: "This wallet's Shielded balance has been used before: there are {count} past payments and change amounts the key would show too. Create a separate wallet for the fundraiser.",
    },
    checking: "Still checking what this wallet's Shielded balance has received. If it has received money before, the key would show that too. Create a separate wallet for the fundraiser.",
    createWallet: "Create a wallet for the fundraiser",
    understand: "I understand what publishing the key shows",
    protection: {
      checking: "Checking whether this window can be kept out of screenshots and screen sharing…",
      on: "While the key is shown, this window is kept out of screenshots and screen sharing.",
      failed: "DashPay Desktop could not keep this window out of screenshots and screen sharing, so it will not show the key until it can.",
    },
    needsPassphrase: "Enter your passphrase to show the key.",
    showKey: "Show key",
    showing: "Showing…",
    copyKey: "Copy viewing key",
    hide: "Hide viewing key",
    screenWarning: "The key hides again when this window loses focus or the wallet locks.",
  },
  /** A payment to the code on show, said in its place on a phone. */
  moment: {
    title: "Payment received",
    /** A payment seen, not yet InstantSend-locked or confirmed: the payer can still take it back. */
    seen: "Confirming {amount}",
    seenDiscreet: "Confirming a payment",
    /** A payment that can no longer land: double-spent, abandoned or not accepted. */
    dead: "{amount} not received",
    deadDiscreet: "A payment was not received",
  },
  request: {
    title: "Request payment",
    intro: "All fields are optional.",
    private: "Shielded requests omit your username.",
    unavailable: "A receiving address is not available yet.",
    label: "Label",
    amount: "Amount ({unit})",
    amountPlaceholder: "Any amount",
    amountZero: "Enter an amount above 0, or leave it empty.",
    message: "Message",
    includeUsername: "Include my username in this request",
    clear: "Clear",
    loadingUsername: "Loading…",
    enterAmount: "Enter an amount first.",
    create: "Create",
    /** A phone's one optional row for what the request is for (its message), and its sheet. */
    note: "Note",
    /** Under the phone's Note: the note travels in the request's link and code. */
    noteHint: "The payer sees this.",
    /** The phone's row that opens this form in a sheet. */
    phoneTitle: "Request an amount",
  },
  sheet: {
    /** The address is the sheet's content, not its title. */
    title: "Payment request",
    /** A phone's one action under the request's code. */
    share: "Share request",
    /** A phone removes a request from its sheet. */
    remove: "Remove request",
    qrLabel: "QR code of the payment request to {address}",
    link: "Link",
    copyLink: "Copy payment link",
    address: {
      dash: "Dash address",
      platform: "Platform address",
      shielded: "Shielded address",
    },
    amount: "Amount",
    label: "Label",
    message: "Message",
    username: "DashPay username",
  },
  list: {
    title: "Requests",
    loadFailed: "Could not load the requests: {error}",
    loading: "Loading requests…",
    empty: "Ask for an amount with a code or a link, and see here when it's paid.",
    /** A phone's empty list says what the feature is (W4). */
    date: "Date",
    label: "Label",
    message: "Message",
    requested: "Requested ({unit})",
    actions: "Actions",
    noLabel: "(no label)",
    noMessage: "(no message)",
    noAmount: "(no amount requested)",
    /** A phone's row for a request with no label. */
    anyAmount: "Any amount",
    show: "Show",
    removeLabel: "Remove the request {request}",
    remove: "Remove",
  },
} as const satisfies Tree;
