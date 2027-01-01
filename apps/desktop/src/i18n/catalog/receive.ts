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
  /** Receive ▸ Shielded: sets up a public fundraiser page (another site), which needs an address and the viewing key. */
  fundraising: {
    title: "Set up a fundraiser",
    /** Under the title on the row that opens it. */
    note: "Show what you raised, not who gave",
    intro: "A public fundraiser page shows how much has come in. For that it needs a viewing key, which lets anyone see what this wallet's Shielded balance receives.",
    loading: "Getting the fundraiser's address",
    /** No scan has completed since the app started: whether the wallet was used is not known yet. */
    checking: "Checking whether this wallet's Shielded balance has been used before. If it has, its past payments will be public too.",
    /** The last scan failed; the wallet tries again by itself. */
    unchecked: "Couldn't check whether this wallet's Shielded balance has been used before. If it has, its past payments will be public too. The wallet keeps trying.",
    /** Dash only: past token payments are not known here, and the next step says that they show. */
    unused: "No Dash has come into this wallet's Shielded balance before. Keep the wallet for the fundraiser only.",
    /** "Change": what a payment out of Shielded brings back to the wallet. */
    used: {
      one: "This wallet's Shielded balance has been used before. {count} past payment would be public too, so a separate wallet is better.",
      other: "This wallet's Shielded balance has been used before. {count} past payments, change included, would be public too, so a separate wallet is better.",
    },
    createWallet: "Create a separate wallet",
    useThis: "Use this wallet",
    terms: {
      title: "What the viewing key shows",
      receives: "Everything you receive",
      receivesText: "The amount, time and message of every payment and token that reaches this wallet's Shielded balance, at any of its addresses, past and future.",
      spends: "When you spend",
      /** The last sentence names Send's choices as its picker does (`pay.contact.from.shielded`, `pay.contact.from.core`). */
      spendsText: "People see the change each payment out of Shielded leaves you, which can show how much you sent. Moves between Shielded and your other balances or a regular Dash address are public and can be tied to you. Send uses the Shielded balance first unless you pick the Dash wallet.",
      addresses: "Which addresses are yours",
      addressesText: "Anyone who has another of this wallet's Shielded addresses can tell the fundraiser is yours.",
      private: "Not who gave",
      privateText: "Donors who pay from a Shielded balance stay anonymous, and so do the Shielded addresses you pay. Nobody can spend your money with the key.",
      forever: "You can't take it back",
      foreverText: "Once the key is public, it shows all of this for good.",
    },
    confirm: "Confirm it's you to see the address and the viewing key.",
    show: "Show address and key",
    showing: "Opening…",
    protectionFailed: "DashPay Desktop could not keep this window out of screenshots and screen sharing, so it will not show the viewing key until it can.",
    "protectionFailed@mobile": "DashPay Desktop could not keep this screen out of screenshots and screen sharing, so it will not show the viewing key until it can.",
    ready: "Copy both to your fundraiser page. What people give arrives in this wallet's Shielded balance.",
    address: "Fundraiser address",
    copyAddress: "Copy address",
    key: "Viewing key",
    copyKey: "Copy viewing key",
    again: "You can open this again at any time. The address and the key stay the same.",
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
    // A saved request opened after Dash Platform stopped paying addresses of its kind; only Remove is left for it.
    ended: "This request can't be paid any more. Its Platform address is too old to receive.",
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
