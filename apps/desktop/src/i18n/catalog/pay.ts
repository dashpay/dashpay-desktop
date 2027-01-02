import type { Tree } from "../core";

export const pay = {
  /** A payment that waits for Dash on its way to the Dash wallet needs the sync. Said in its review, before anything is approved. */
  sync: {
    starting: "The wallet is still starting. You can send this payment in a moment.",
    late: "The wallet is taking longer than usual to start. Nothing was paid. You can wait here or try again later.",
    checking: "The wallet is checking its stored blocks. This can take a few minutes. You can send this payment after that.",
    stopped: "Syncing has stopped, so this payment can't be sent. Nothing was paid.",
    /** A phone's sync waits for Wi-Fi, or is about to once another payment is sent. `pay.sync.wifi` follows. */
    onHold: "Syncing waits for Wi-Fi, so this payment can't be sent. Nothing was paid.",
    /** The wallet gave no answer whether it syncs. In the review it goes once there is one. */
    unread: "Can't check right now whether the wallet is syncing. Nothing was paid. Try again in a moment.",
    /** The sync stopped once Dash was moved for the payment, and before the payment itself was sent. */
    moved: "Nothing was paid. The Dash for this payment is in your Dash wallet or on its way there. It shows once the sync runs. Then pay again from your Dash wallet.",
    /** The same where it is not known whether that Dash was moved. */
    movedUnknown: "Nothing was paid. The Dash for this payment may be on its way to your Dash wallet. If it is, it shows once the sync runs. Look there before you pay again. If it is there, pay from your Dash wallet.",
    /** Follows each text about a stopped sync, as a sentence of its own. */
    restart: "To start the sync again, restart the app.",
    /** In its place where the sync waits for Wi-Fi. `{now}`: the button on Home that syncs over mobile data, "Download now". */
    wifi: "To sync again, connect to Wi-Fi, or choose {now} on Home.",
  },
  notSelectable: {
    reserved: "Reserved by a payment in progress",
    locked: "Locked",
    immature: "Immature",
    notSpendable: "Not spendable",
  },
  mixedFee: "Mixed coins are spent whole, so the {fee} left over goes to fees.",
  mixedFeeUnknown: "Mixed coins are spent whole, so what's left over goes to fees.",
  address: {
    shielded: "This is a shielded address. This wallet cannot send to shielded addresses yet.",
    /** A Shielded address while the wallet can send from Shielded: From is the Shielded balance. */
    shieldedRoute: "This is a Shielded address.",
    otherNetwork: "This address is not valid on this network.",
  },
  available: {
    any: "Available",
    mixed: "Available (fully mixed)",
    selected: "Available (selected coins)",
  },
  overNormal: {
    exceeds: "The amount exceeds the {spendable} a normal payment can spend.",
    mixed: "To spend fully mixed coins, choose Advanced ▸ Fully mixed funds only (CoinJoin).",
    mixingWithMixed: "Coins still being mixed can be spent that way once mixing finishes.",
    mixing: "Coins still mixing can't be sent yet. Once mixed, send them with Fully mixed funds only.",
    stalledWithMixed: "Denominations this wallet cannot mix use Selected coins there, which can link your coins.",
    stalledWithMixing: "Denominations this wallet cannot mix use Advanced ▸ Selected coins, which can link your coins.",
    stalled: "Denominations this wallet cannot mix stay apart; choose Advanced ▸ Selected coins to spend them, which can link your coins.",
  },
  /** A phone's amount row says a refusal of the amount in one line, true by itself (the window and a
   * screen reader keep the full sentence); what else there is to say goes under Options. */
  amountLine: {
    moreThanCanSend: "More than you can send",
    tooSmall: "Too small to send",
    tooSmallForFee: "Too small to cover the fee",
    enterMoreThanZero: "Enter more than 0",
    notValid: "Not a valid amount",
    atMost: "At most {spendable}",
    notEnoughForFee: "Not enough left for the fee",
    /** The same, with the fee the engine gave: the figure and its unit are one, never split. */
    notEnoughForFeeAmount: "Not enough left for the {fee} fee",
    onlyMixed: "Only {available} mixed",
    noDash: "No Dash to send",
    /** Max from a balance the engine would not quote; why goes under Options. */
    maxRefused: "Max can't be sent",
    enterInCurrency: "Enter an amount in {currency}",
    enterInUnit: "Enter an amount in {unit}",
    tooLargeToConvert: "Too large to convert",
    tryAgainSoon: "Try again in a few minutes.",
  },
  /** The engine's send refusals, by code (dash-qt's send-dialog texts). */
  error: {
    noRecipients: "Enter an address and an amount.",
    invalidAddress: "The recipient address is not valid. Please recheck.",
    platformAddress: "This is a Dash Platform address. Send to it from Platform, not from this wallet.",
    duplicateAddress: "Duplicate address found: addresses should only be used once each.",
    invalidAmount: "The amount to pay must be larger than 0.",
    dustAmount: "The amount is too small to send: it is below the dust threshold.",
    tooSmallAfterFee: "The amount is too small to pay its share of the fee.",
    exceedsBalance: "The amount exceeds your balance.",
    withFeeExceedsBalance: "The total exceeds your balance when the transaction fee is included.",
    withFeeExceedsBalanceFee: "The total exceeds your balance when the {fee} transaction fee is included.",
    insufficientMixed: "Not enough fully mixed funds.",
    insufficientMixedAvailable: "Not enough fully mixed funds: {available} available.",
    outpointUnavailable: "A selected coin is no longer available. Choose the coins again.",
    absurdFee: "The fee is absurdly high.",
    absurdFeeAmount: "A fee of {fee} is considered an absurdly high fee.",
    txTooLarge: "The transaction is too large. Send a smaller amount, or choose fewer coins.",
    /** The payment would spend Dash at the end of too long a chain of unconfirmed payments: the network refuses it. */
    tooLongChain: "This payment spends Dash from too many payments that are still confirming. Try again after the next block.",
    invalidChangeAddress: "The custom change address is not valid.",
    watchOnly: "This is a watch-only wallet: it cannot sign payments.",
    vaultLocked: "The wallet is locked. Unlock it to send.",
    grantInvalid: "The authorization expired. Send again.",
    changed: "The payment changed. Review it again.",
    preparedSpent: "Its coins were spent meanwhile. Review the payment again.",
    noPeers: "No connection to the Dash network. The payment was not sent.",
    rejected: "The network rejected the transaction. The payment was not sent.",
    rejectedReason: "The network rejected the transaction: {reason}. The payment was not sent.",
    broadcastUnknown: "The payment may have been sent: the network did not answer in time.",
    cancelled: "The payment was cancelled before anything was sent.",
    heldUntilRestart:
      "Not sent, but its coins stay reserved until you restart DashPay Desktop. Then abandon it in Activity to get them back.",
    recordUnreadable:
      "Quit DashPay Desktop and open it again.",
    contactLocked: "Another payment to this contact may have been sent. Try again once it's settled.",
    pendingIncoming: "Accept the contact request first, or use Accept and pay.",
    privateRequest: "They sent you a private contact request, which this version can't pay. You can ignore it in Contacts.",
    ineligible: "This contact cannot be paid now.",
    self: "This is you.",
    noIdentity: "Your DashPay account isn't available. Try again once DashPay has synced.",
    platformUnreachable: "Could not reach Dash Platform. Try again.",
    /** A contact payment whose contact's data the wallet could not check in time (H-09). */
    contactUnchecked: "The wallet is still syncing, so nothing was sent. Try again in a few minutes.",
    contactUnpayable: "This contact can't be paid right now, so nothing was sent. Try again later.",
    /** A contact payment whose contact's data did not match what the Dash network proves (H-09). */
    contactMismatch: "This contact's payment details couldn't be confirmed, so nothing was sent. Try again later.",
    leaseRevoked: "The wallet locked during the payment.",
    unlockAndRetry: "Unlock the wallet and try again.",
    storage: "The payment could not be recorded in this wallet.",
    noRetryHere: "The payment may have been sent, and it can no longer be retried here.",
    orderStarted: "A payment for this order was already started. Check Activity before you pay again.",
    swapSent: "This swap was already sent. Don't pay its deposit address again.",
    /** A gift card's price in Dash is far over its value: refused before anything is signed. */
    farOver: "This price is far more than the card is worth. Get a new price.",
    waitsForIncoming: "This payment has to arrive within minutes. Choose coins that aren't waiting for an incoming payment to confirm.",
  },
  /** Notices on the Pay form: the payment waits on the wallet, nothing went wrong. */
  notice: {
    /** A contact payment refused while the contact's payment details aren't checked yet: after a
     * launch until the first DashPay pass, or while the check can't finish (H-09). Nothing is ever
     * sent to an unchecked contact. */
    contactsUpdating: "The wallet is still syncing, so nothing was sent. Try again in a moment.",
    contactUnpayable: "This contact can't be paid right now, so nothing was sent. Try again later.",
    /** Runs the estimate again and reopens the review, where Send runs the check again. */
    tryAgain: "Try again",
  },
  incomplete: "Enter an address and an amount first.",
  /** The contact form has no address field: only the amount is missing. */
  incompleteContact: "Enter an amount first.",
  /** The amount is there, and nobody to pay yet: nothing entered, or a name typed and none picked from the list. */
  incompleteRecipient: "Choose a recipient first.",
  checking: "Checking the payment…",
  auth: {
    throttled: "Too many attempts.",
    wrongPassphrase: "The passphrase you entered was incorrect.",
    failedAttempts: { one: "{count} failed attempt.", other: "{count} failed attempts." },
  },
  form: {
    amount: "Amount ({unit})",
    availableLine: "{label}: {amount} {unit}",
    /** A phone's one line under the amount (W4); what is pending is behind `availableInfo`. */
    availableShort: "{amount} {unit} available",
    availableInfo: {
      open: "About your available balance",
      title: "Available to send",
      available: "You can send {amount}.",
      pending: "{amount} is still arriving. You can send it once it confirms.",
    },
    max: "Max",
    subtractFee: "Subtract fee from amount",
    offer: "With Subtract fee it would send {amount}.",
    turnOnSubtractFee: "Turn on Subtract fee",
    networkFee: "Network fee {amount}",
    /** A phone's fee too small to say in eight decimals, with no price to say it in money. */
    feeUnder: "under {amount} {unit}",
    /** A phone's fee, shortened, with no price to say it in money. */
    feeAbout: "about {amount} {unit}",
    /** `amount`: what leaves the wallet, the fee included, with its unit. */
    total: "Total {amount}",
    review: "Review",
    /** The disclosure holding the address payment's Label and Message, or a contact payment's note. */
    addNote: "Add note",
    /** The disclosure holding coin control and the unsigned transaction (PSBT). */
    advanced: "Advanced",
    chooseCoins: "Choose the coins to send with.",
    enterRate: "Enter a custom fee rate.",
    enterChangeAddress: "Enter the custom change address.",
  },
  /** The phone's one Options row, which opens the note, added recipients and Advanced in a sheet. */
  options: {
    title: "Options",
    hint: "Note, more recipients, fee and coins",
    feeFromAmount: "Fee from amount",
    note: "Note",
    recipients: { one: "{count} more recipient", other: "{count} more recipients" },
    advanced: "Advanced",
  },
  /** Added recipients (QT-052): one payment to several addresses. */
  more: {
    add: "Add recipient",
    /** `number`: its place in the payment, 2 for the first added one. */
    recipient: "Recipient {number}",
    remove: "Remove",
    clearAll: "Clear all",
    platform: "A Dash Platform address can't be added to a payment. Send to it on its own.",
    shielded: "A shielded address can't be one of several recipients. Send to it on its own.",
  },
  /** The recipient is paid privately, and whether the Shielded balance can pay couldn't be read. */
  shieldedMissing: {
    /** `balance` and `from` are what the form calls them: "Dash wallet" and "From". */
    choose: "Your Shielded balance couldn't be checked. To pay {name} without it, choose {balance} under {from}.",
    /** The same where the Dash wallet can't pay them either. */
    alone: "Your Shielded balance couldn't be checked.",
  },
  /** Above Review, while a payment whose balance was left to the wallet waits for the Shielded balance. {balance} and
   * {from} are what the form calls them: "Dash wallet" and "From". Never show an amount here. */
  shieldedComes: {
    /** After the app started, also while it is offline. */
    start: "Your Shielded balance is still syncing. To pay without it, choose {balance} under {from}.",
    /** After a payment from it, once that has taken a while. */
    back: "Your Shielded balance is still updating after your last payment. To pay without it, choose {balance} under {from}.",
    /** It can't be read. */
    unread: "Your Shielded balance couldn't be checked. To pay without it, choose {balance} under {from}.",
  },
  /** An earlier payment from the Dash wallet to the same person's Shielded address, with no result yet. */
  earlier: {
    /** While the network is asked about it. */
    checking: "Checking your earlier payment…",
    /** Its Dash was used and nothing shows that it arrived. Never say that it failed: only they can tell. */
    ask: "Did {name} get your earlier payment of {amount}? The app can't tell, so ask them first. If they did, paying again pays them twice.",
    askAddress: "Did your earlier payment of {amount} to this address arrive? The app can't tell, so ask the recipient first. If it did, paying again pays them twice.",
    askNoAmount: "Did {name} get your earlier payment? The app can't tell, so ask them first. If they did, paying again pays them twice.",
    askAddressNoAmount: "Did your earlier payment to this address arrive? The app can't tell, so ask the recipient first. If it did, paying again pays them twice.",
    arrived: "It arrived",
    notArrived: "It didn't arrive",
    /** In the payment's details and the transfers, once answered; `change` opens the two answers again. */
    saidArrived: "You said it arrived.",
    saidNotArrived: "You said it didn't arrive.",
    change: "Change answer",
    /** The answer was not needed: its arrival showed meanwhile. */
    shown: "Your earlier payment of {amount} arrived.",
    /** The same where its amount is not known. */
    shownNoAmount: "Your earlier payment arrived.",
    /** The user had said it didn't. */
    arrivedAfterAll: "Your earlier payment arrived after all, so this one wasn't sent.",
    unchecked: "Couldn't check the earlier payment just now. Try again.",
    /** It may still go through, and only finishing it ends the wait. */
    finish: "Your earlier payment of {amount} to {name} may still go through. Finish it before you pay them again.",
    finishGo: "Finish payment",
    syncing: "The wallet is still syncing, so it can't check your earlier payment to {name} yet. Try again once it has finished.",
    /** It may still go through, and the user may pay all the same. Titled "An earlier payment may still go through". */
    warn: "Your earlier payment of {amount} to {name} may still go through. If you pay again, they could get both.",
    warnAddress: "Your earlier payment of {amount} to this address may still go through. If you pay again, the recipient could get both.",
    warnNoAmount: "An earlier payment to {name} may still go through. If you pay again, they could get both.",
    warnAddressNoAmount: "An earlier payment to this address may still go through. If you pay again, the recipient could get both.",
    /** The wallet's records don't say whom it was to. Its amount is never known then. */
    nobody: "An earlier payment from your Dash wallet may still go through, and the app can't tell who it was to. If it was to {name}, they could get both.",
    nobodyAddress: "An earlier payment from your Dash wallet may still go through, and the app can't tell who it was to. If it was to this address, the recipient could get both.",
    /** The same of a payment from the Shielded balance. `nobody`: the wallet's records don't say whom it was to. */
    shielded: {
      warn: "Your earlier payment of {amount} from your Shielded balance to {name} may still go through. If you pay again, they could get both.",
      warnAddress: "Your earlier payment of {amount} from your Shielded balance to this address may still go through. If you pay again, the recipient could get both.",
      warnNoAmount: "An earlier payment from your Shielded balance to {name} may still go through. If you pay again, they could get both.",
      warnAddressNoAmount: "An earlier payment from your Shielded balance to this address may still go through. If you pay again, the recipient could get both.",
      nobody: "An earlier payment of {amount} from your Shielded balance may still go through, and the app can't tell who it was to. If it was to {name}, they could get both.",
      nobodyAddress: "An earlier payment of {amount} from your Shielded balance may still go through, and the app can't tell who it was to. If it was to this address, the recipient could get both.",
      /** The new payment has several recipients. */
      nobodySeveral: "An earlier payment of {amount} from your Shielded balance may still go through, and the app can't tell who it was to. If it was to one of these addresses, the recipient could get both.",
      nobodyNoAmount: "An earlier payment from your Shielded balance may still go through, and the app can't tell who it was to. If it was to {name}, they could get both.",
      nobodyAddressNoAmount: "An earlier payment from your Shielded balance may still go through, and the app can't tell who it was to. If it was to this address, the recipient could get both.",
      nobodySeveralNoAmount: "An earlier payment from your Shielded balance may still go through, and the app can't tell who it was to. If it was to one of these addresses, the recipient could get both.",
    },
    /** The records of the payments from the Shielded balance can't be read. The app knows of none: never say that there is one. */
    unread: {
      title: "Earlier payments can't be checked",
      address: "The app can't check right now whether an earlier payment from your Shielded balance to this address may still go through. If one does, the recipient could get both.",
      /** The new payment has several recipients. */
      several: "The app can't check right now whether an earlier payment from your Shielded balance to one of these addresses may still go through. If one does, that recipient could get both.",
      /** They could be read at Review, and no longer when it was sent. */
      refused: "The app can't check right now whether an earlier payment may still go through, so this one wasn't sent. Review it again before sending.",
    },
    /** Several, from whichever balances: it names none. */
    warnSeveral: {
      one: "Your earlier payment to {name} may still go through. If you pay again, they could get both.",
      other: "Your {count} earlier payments to {name} may still go through. If you pay again, they could get all of them.",
    },
    warnSeveralAddress: {
      one: "Your earlier payment to this address may still go through. If you pay again, the recipient could get both.",
      other: "Your {count} earlier payments to this address may still go through. If you pay again, the recipient could get all of them.",
    },
    /** The engine refused the new payment, the approval not used: what it found of an earlier one to them. */
    reviewAgain: "An earlier payment may still go through. Review this payment again before sending.",
    unconfirmedAgain: "The app can't tell if an earlier payment arrived. Review this payment again before sending.",
  },
  /** Finishing a payment whose recipient was paid again after it. */
  finish: {
    title: "Finish this payment?",
    again: "You paid {name} again after this payment. If you finish it, they can get both.",
    againAddress: "You paid this address again after this payment. If you finish it, the recipient can get both.",
    /** `count`: the later payments, two or more (`one` is never shown). */
    several: {
      one: "You paid {name} {count} more time after this payment. If you finish it, they can get all of them.",
      other: "You paid {name} {count} more times after this payment. If you finish it, they can get all of them.",
    },
    severalAddress: {
      one: "You paid this address {count} more time after this payment. If you finish it, the recipient can get all of them.",
      other: "You paid this address {count} more times after this payment. If you finish it, the recipient can get all of them.",
    },
    /** Which address it went to is not known: never say that it was this one. */
    unnamed: "The details of another payment are missing. It may have gone to this address too.",
    /** The same where the payment is to a username: whom the other one went to is not known. */
    unnamedUser: "The details of another payment are missing. It may have gone to {name} too.",
    /** Above the whole address it goes to. `{name}` is a username. */
    receives: {
      another: "{name} receives at another address now. This payment still goes to the earlier one:",
      nowhere: "{name} no longer receives in Shielded. This payment still goes to the earlier address:",
      unread: "Couldn't check whether {name} still receives at this address.",
    },
    /** The payments' rows; `last`: the last of several. */
    row: { first: "This payment", again: "Paid again", last: "Last payment" },
    /** A row's value. `amount`: the amount with its unit, or the mask while balances are hidden; `when`: a day with its time. */
    amountWhen: "{amount}, {when}",
    /** The engine refused it: another payment to them came after the review. */
    changed: "You paid them again since you opened this payment. Check it before finishing.",
    unread: "Couldn't check whether you paid them again. Try again.",
  },
  duplicate: {
    title: "Duplicate address",
    text: "You're paying the same address twice. Continue?",
    yes: "Yes",
  },
  recipient: {
    form: "Payment",
    /** Under a picked recipient on a phone: what kind of address it is. */
    kind: {
      core: "Dash address",
      shielded: "Shielded address",
      platform: "Platform address",
      external: "{chain} address",
    },
    /** Any address: a Dash one pays here, another coin's continues in Swap. */
    placeholder: "Username, any address",
    /** Shown when the app has another open wallet to send to directly. */
    placeholderWithWallets: "Name or any address",
    contacts: "Contacts",
    wallets: "My wallets",
    myWallet: "My wallet",
    watchOnly: "Watch-only",
    walletClosed: "This wallet is no longer open.",
    /** The note on a payment to another open wallet: it is copied to that wallet too. */
    walletNoteHint: "Kept with the transaction in this wallet and the wallet it pays.",
    /** Opens Transfer: a move between the wallet's own balances. */
    myself: "Myself",
    /** The phone's suggestion rows, under the field on focus. */
    myselfLong: "Move between my balances",
    addressBookRow: "Address book",
    suggestions: "Recipient suggestions",
    recent: "Recent contacts",
    network: "Dash usernames",
    clear: "Clear recipient",
    checking: "Checking recipient…",
    /** Under a typed name once its list of matches has closed and none was picked. */
    choose: "Choose a recipient from the list.",
    /** The suggestions' group of address-book entries whose label holds the typed name. */
    saved: "Saved addresses",
  },
  toAddress: {
    form: "Send to an address",
    linkUsername: "The link names the payee {username}. The name is not verified.",
    payTo: "Send to",
    placeholder: "Dash address",
    addressBook: "Address book…",
    label: "Label",
    labelHint: "Saved to your address book with the address.",
    /** Instead of `labelHint`, while the field holds the name a payment link or a scanned code gave. */
    linkLabelHint: "This name comes from the link and isn't saved. To save a name, write your own.",
    message: "Message",
    messageHint: "Kept with the transaction in this wallet; not sent to the payee.",
    reviewPsbt: "Review PSBT",
  },
  /** Pay ▸ To an address: a QR code from the camera, the screen or an image (IOS-043; the buttons are components.qrSources). */
  scan: {
    hint: "You can also paste or drop a QR code image into Send to.",
    /** A phone says under the empty field what it takes (W4): on Mainnet, another crypto's address too (the swap). */
    "hint@mobile": "Pay a username, a Dash address or another crypto address.",
    /** `hint` on a network without the swap. */
    hintDashOnly: "You can also paste or drop a QR code image into Send to.",
    "hintDashOnly@mobile": "Pay a username or a Dash address.",
    reading: "Reading the image…",
    capturing: "Select a region of the screen…",
    noPayment: "There is no Dash address or payment link in this QR code.",
  },
  psbt: {
    summary: "Unsigned transaction (PSBT)",
    watchOnly:
      "Export this payment to sign it in another wallet. To pay directly with a Trezor, connect it once through Settings → Wallets → Add wallet.",
    note: "Nothing is signed or sent. Copy or save the PSBT and sign it in another wallet.",
    create: "Create unsigned transaction (PSBT)",
  },
  coins: {
    payWith: "Send with",
    choice: {
      any: "Any available funds",
      mixed: "Fully mixed funds only (CoinJoin)",
      selected: "Selected coins",
    },
    minutes: { one: "{minutes} minute", other: "{minutes} minutes" },
    hours: { one: "{hours} hour", other: "{hours} hours" },
    /** The word after a block count, chosen by `count`. */
    target: { one: "{time} ({blocks} block)", other: "{time} ({blocks} blocks)" },
    rateMissing: "Enter a fee rate in DASH per kB.",
    rateMin: "The fee rate must be at least {rate} {unit}/kB (the minimum relay fee).",
    rateMax: "The fee rate must be at most {rate} {unit}/kB.",
    loading: "Loading coins",
    loadFailed: "Could not load the coins: {error}",
    none: "This wallet has no coins yet.",
    noMatches: "No coins match your search.",
    search: "Search coins",
    selectAll: "Select all",
    selectNone: "Select none",
    insufficient: "Insufficient funds! The selected coins do not cover the amount and the fee.",
    fee: "Transaction fee",
    recommended: "Recommended",
    targetLabel: "Confirmation time target",
    custom: "Custom",
    rate: "Fee rate ({unit}/kB)",
    customChange: "Custom change address",
    changeAddress: "Change address",
    changePlaceholder: "Dash address for the change",
    /** The coin list's own sheet, and the button that opens it. */
    choose: "Choose coins",
    done: "Done",
    paste: "Paste",
    /** The coins chosen, in a few words. */
    chosen: { one: "{count} coin · {amount}", other: "{count} coins · {amount}" },
    /** A phone's Advanced rows: the chosen coins, the fee and its value at a custom rate. */
    coinsRow: "Coins",
    /** The Coins row while the wallet picks them (Send with: any available funds). */
    coinsAutomatic: "Automatic",
    feeRow: "Fee",
    feeCustom: "{rate} {unit}/kB",
    /** A phone's Change address row value without a custom address. */
    changeAutomatic: "Automatic",
  },
  confirm: {
    /** The row under the total that opens the fee's target, the coins used and, in a window, Create unsigned. */
    details: "Details",
    using: {
      any: "Any available funds",
      mixed: "Fully mixed funds only",
      selected: "Selected coins",
    },
    selectedCoins: { one: "{count} selected coin", other: "{count} selected coins" },
    needPassphrase: "Enter your passphrase to send this payment.",
    title: "Confirm payment",
    trezor: {
      review: "Check the address, amount and fee on your Trezor. Approving on the device sends the payment.",
      address: "Use a Dash address. Trezor can’t send to Shielded or Platform addresses.",
      swap: "Trezor can’t sign swaps. Choose a software wallet to swap Dash.",
      passphrase: "DashPay passphrase",
      send: "Confirm on Trezor",
      preparing: "Preparing payment…",
      signing: "Waiting for approval on your Trezor…",
      checking: "Checking the signed payment…",
      unsupported: "Your Trezor can’t sign this payment. Check the available coins and fee, then review it again.",
      unknown: "We couldn’t confirm whether the payment was sent.",
      earlier: "This payment may already have been sent. Check Activity before paying again.",
      incomplete: "Your Trezor didn’t finish signing. Nothing was sent.",
    },
    titleUnsigned: "Unsigned transaction",
    acceptQuestion: "Accept {name}'s contact request and send this payment?",
    unsignedQuestion:
      "Check the payment. Nothing is signed or sent: this creates a PSBT to sign in the wallet that holds the keys.",
    payTo: "Send to",
    contactRequest: "Contact request",
    acceptedWith: "Accepted with this payment",
    note: "Note",
    networkFee: "Network fee",
    feeRate: "Fee rate",
    feeRateValue: "{rate} {unit}/kB",
    feeTarget: "Confirmation target",
    feeCustom: "Custom rate",
    usingLabel: "Using",
    changeTo: "Change to",
    total: "Total",
    subtractNote: "The fee is subtracted from the amount: the payee receives the amount above.",
    /** A payment to several recipients: one of them may pay the fee from its amount. */
    /** `amount`: what was taken from that recipient's entered amount. */
    /** `address`: always the address, whatever name stands beside it. */
    subtractNoteMany: "{amount} of the fee is subtracted from {address}'s amount: each recipient receives the amount shown.",
    /** Under a name that a payment link or a scanned code gave for the address above it. */
    linkLabel: "Name from the link, not verified",
    /** The row of each recipient in a payment to several. */
    recipients: { one: "{count} recipient", other: "{count} recipients" },
    changeNote: "The total includes the change: the custom change address may not belong to this wallet.",
    mixed: {
      coins: { one: "This payment spends {count} mixed coin.", other: "This payment spends {count} mixed coins." },
      manyCoins: "Spending 10 or more mixed coins at once weakens your privacy. Consider a smaller amount.",
      noChange: "The {amount} left over goes to the network fee.",
      largeLeftOver: "The {amount} left over goes to the network fee. Raise the amount to lose less.",
    },
    unmixed: "These coins aren't mixed, so this payment can be traced. To pay privately, choose Fully mixed funds only.",
    /** Beside the fully mixed line: the payment spends both. */
    unmixedSome: "Some of these coins aren't mixed, so this payment can be traced. To pay privately, choose Fully mixed funds only.",
    /** A normal payment that also spends fully mixed coins (funds review P1). */
    fullyMixed: "This payment also spends fully mixed coins.",
    /** Its Dash left the Shielded balance for an earlier payment that wasn't sent. */
    waitsForMoved: "Waits for Dash on its way from your Shielded balance.",
    /** The same as a small line under the balance in a window's Using row: "Shielded balance". */
    usingWaits: "Waits for Dash still on its way",
    checkingPolicy: "Checking the payment settings",
    passphrase: "Passphrase",
    wait: "Too many attempts. Try again in {secs} s.",
    waitAfterError: "Try again in {secs} s.",
    walletUnknown: "This wallet could not be read, so it cannot send now.",
    walletUnknownUnsigned: "This wallet couldn't be read, so it can't send now. Create unsigned still works.",
    createUnsigned: "Create unsigned",
    waitMoment: "Wait a moment before trying again.",
    checkingNetwork: "Checking the network’s requirements…",
    sending: "Sending…",
    /** A payment the Shielded balance makes or funds takes longer than a moment: its steps, listed under a progress
     * bar in Confirm payment while it is sent, done ones ticked. */
    steps: {
      /** The list's name, for a screen reader. */
      label: "Payment steps",
      check: "Checking the payment",
      /** The longest step: a proof is computed on this device. */
      prepare: "Preparing the payment",
      /** Sent to Dash Platform, which confirms it: the last step of a payment Shielded makes itself. */
      confirm: "Confirming on the network",
      /** The DASH for the payment is on its way to the Dash wallet: comes before "Sending the payment". */
      arrive: "Getting your DASH ready",
      send: "Sending the payment",
      /** Under the steps. */
      usual: "Usually takes less than a minute.",
      /** In its place after a minute. */
      long: "This is taking longer than usual. Keep the app open.",
    },
    /** Its Dash arrived after the authorization ran out, and only a new one signs the payment. */
    fundedAgain: "The DASH for this payment is in your Dash wallet now, and the payment needs to be confirmed again.",
    /** Send's label while a contact payment waits for the contact's data to be checked (H-09). */
    checkingContact: "Checking contact…",
    /** While Create Unsigned works: nothing is signed or sent. */
    creatingUnsigned: "Creating the unsigned transaction…",
    acceptAndPay: "Accept and pay",
    send: "Send",
  },
  /** A payment request (BIP70): a `dash:` link whose request the merchant serves and signs. */
  /** From on Send, on a swap and on a payment request (payFunds.ts, sendFunds.ts). */
  funds: {
    /** The wallet picks the balance; one of the next three says which it takes. */
    any: "Any balance",
    shielded: "Comes from your Shielded balance.",
    core: "Comes from your Dash wallet.",
    both: "Comes from your Shielded balance and Dash wallet.",
    /** Send, where all balances that can pay together are short. `amount` with its unit. */
    most: "You can send up to {amount} now.",
    /** The same, naming where the rest is. `rest`: a list such as "0.20 DASH pending · 1.00 DASH in Platform balance". */
    mostRest: "You can send up to {amount} now. The rest: {rest}.",
    /** Max, where the balance picked has nothing to send and "Mixed" has. `mixed` and `from` are what the form calls them:
     * the balance "Mixed" and the list "From". */
    inMixed: "The Dash you can send is in {mixed}. To send it, choose {mixed} under {from}.",
    /** A part of that list, beside "0.20 DASH pending" and "2.22 DASH in CoinJoin". */
    inPlatform: "{amount} in Platform balance",
    /** Beside a picked balance that is too small: goes back to the wallet's own choice ("Any balance"). */
    useAny: "Use any balance",
    /** Dash may have moved for an earlier payment that was not sent; the wallet could not read whether it did. */
    unchecked: "The wallet couldn't check whether Dash already moved for an earlier payment, so nothing was moved or paid now. Try again.",
  },
  request: {
    title: "Payment request",
    /** `host`: where the request is fetched from. */
    loading: "Getting the payment request from {host}…",
    loadingNoHost: "Getting the payment request…",
    merchant: "Merchant",
    verified: "Verified",
    /** The certificate's name was checked; `host` is where the request came from. */
    verifiedNote: "Its identity was checked with the merchant’s certificate.",
    unverified: "Not verified",
    unverifiedNote: "Nobody confirms who sent this request. Send only if you trust {host}.",
    requestedFrom: "Requested from",
    memo: "Message",
    payTo: "Send to",
    /** `count`: how many outputs the request pays. */
    payToMany: "Send to ({count})",
    total: "Total",
    feeNote: "The network fee comes on top.",
    expires: "Expires",
    /** `time`: minutes and seconds, or hours and minutes, left. */
    expiresIn: "in {time}",
    expiredNow: "Expired",
    noExpiry: "Does not expire",
    review: "Review payment",
    paid: "You already paid this request.",
    paidTxid: "Transaction ID",
    expired: "This payment request has expired. Ask the merchant for a new one.",
    tryAgain: "Try again",
    payAddress: "Send to the address instead",
    fallbackNote: "Paying this address directly may not match your order. If you already paid this request, don't send again.",
    fallbackSent: "You already sent to this address. Check your history before you send again.",
    back: "Back to Send",
    watchOnly: "This watch-only wallet cannot sign payments.",
    /** After Dash moved from Shielded for the request, when the payment was not sent. */
    fundedMoved: "Nothing was paid. What moved from your Shielded balance is in your Dash wallet now, or on its way there. Review the payment again to send it.",
    /** The Send form, for a pasted or scanned payment request link. */
    offer: "This is a payment request from {host}.",
    offerNoHost: "This is a payment request.",
    open: "Open payment request",
    /** Why a payment request could not be opened, by `Bip70Failure`. */
    failure: {
      invalidLink: "This payment request link could not be read.",
      insecureUrl: "This payment request isn't secure (https), so it wasn't opened.",
      fetchFailed: "The payment request could not be loaded. Check your connection and try again.",
      tooLarge: "This payment request is too large, so it wasn't opened.",
      malformed: "The payment request could not be read.",
      unsupportedSignature: "The payment request is signed in a way DashPay Desktop does not support.",
      badSignature: "This payment request's signature isn't valid: it may have been changed. Don't send this payment.",
      untrustedCertificate: "The merchant can't be confirmed: their certificate isn't trusted.",
      certificateExpired: "The merchant can't be confirmed: their certificate has expired or isn't valid yet.",
      expired: "This payment request has expired. Ask the merchant for a new one.",
      /** `network`: the network the request names. */
      wrongNetwork: "This payment request is for another network ({network}).",
      unsupportedOutput: "The payment request asks you to send to an address this wallet cannot send to.",
      invalidAmount: "The payment request asks for an amount that is not valid.",
      noPaymentUrl: "This payment request can't be paid here.",
    },
    /** The merchant's answer, said with the sent payment. */
    ack: {
      acknowledged: "The merchant confirmed the payment.",
      /** Over the merchant's own words, on lines of their own under `acknowledged`. */
      memo: "Message from the merchant",
      notAcknowledged: "Sent, but the merchant may not have been told. Keep the transaction ID in case they ask.",
    },
    /** dw-app's `uri.payment_request_*` refusals. */
    error: {
      expired: "This payment request has expired. The payment was not sent.",
      paid: "This wallet has already sent a payment for this request. Nothing was sent again.",
      changed: "The payment request is no longer open. Open its link again.",
    },
  },
  result: {
    title: {
      sent: "Payment sent",
      unknown: "Payment status unknown",
      failed: "Payment not sent",
    },
    unknownText: "{text} Check Activity before you pay again.",
    /** A payment that spends a coin someone else sent before that payment confirmed. */
    waits: "Waits for the incoming payment to confirm.",
    networkFee: "Network fee",
    txid: "Transaction ID",
    copyTxid: "Copy transaction ID",
    show: "Show in Activity",
    /** The phone's sent state: who was paid, under the amount. */
    to: "To {name}",
    view: "View details",
    toMany: { one: "{count} recipient", other: "{count} recipients" },
    close: "Close",
    sending: "Sending…",
    retry: "Try again",
    back: "Back to payment",
    /** The signed plan said more than the review: nothing was sent, and Review again shows the new one. */
    changed: "The payment changed.",
    /** Where the result has no Review again (a gift card's or a request's own review). */
    changedHint: "Review it again.",
    reviewAgain: "Review again",
    sendingTitle: "Sending payment",
    sendingText: "The payment is being sent. Its result shows here.",
    /** Under "Payment not sent", by the engine's reason (B-29): what happened and what to do. */
    notSent: {
      noPeers: "No connection to the Dash network. Try again once connected.",
      rejected: "The Dash network refused this payment. You can change it and send again.",
      preparedSpent: "Its coins were spent meanwhile. Review the payment again.",
      cancelled: "The payment was cancelled. Review it and send it again.",
      heldUntilRestart: "Its coins stay reserved until you restart DashPay Desktop. Then abandon it in Activity to get them back.",
      /** The payment's handle was closed before it was sent (a lock or a network switch). */
      closed: "The wallet closed this payment. Send it again.",
      storage: "This wallet could not record the payment. Try again.",
      contactLocked: "Another payment to this contact may have been sent. Try again once it's settled.",
      locked: "The wallet locked first. Unlock it and try again.",
      requestExpired: "This payment request has expired.",
      requestPaid: "A payment for this request was already started from this wallet. Check Activity.",
      requestChanged: "The payment request is no longer open. Open its link again.",
      general: "Go back and try again.",
      /** A gift card order, with no sentence of its own: it may have been paid before. */
      order: "Check the order before you pay again.",
      /** A contact payment's prepare step failed, with no sentence of its own (an Accept and pay's accept may have gone out). */
      contactPrepare: "No money was sent. Try again.",
    },
    /** The engine's code for a payment that was not sent, under Details. */
    errorCode: "Error code",
    copyError: "Copy error code",
  },
  contact: {
    watchOnly: "A watch-only wallet cannot pay contacts.",
    noOwner: {
      error: "Could not read DashPay's state",
      registering: "Your username is being registered",
      registeringText: "You can pay your contacts once Dash Platform confirms it.",
      watchOnly: "No DashPay contacts",
      join: "Join DashPay",
      waitingForSync: "You can join DashPay once the wallet has synced.",
      createUsername: "This wallet hasn't joined DashPay. Join to pay by username.",
    },
    groups: {
      contacts: "My contacts",
      requests: "Contact requests",
    },
    noOneFound: "No one found",
    searchFailed: "Could not search",
    peopleFound: { one: "{count} person found on DashPay", other: "{count} people found on DashPay" },
    rowAcceptAndPay: "Accept and pay",
    rowBroken: "Payments cannot be sent right now",
    foundSend: "You can pay {name} once they accept your contact request.",
    foundRequested: "Contact request sent. You can pay {name} once they accept.",
    banner: {
      readFailed: "Could not read this contact: {error}",
      gone: "This user is no longer in your contacts.",
      notContacts: "You can pay this user once you are contacts.",
      enableThenAccept: "Enable DashPay first. Then you can accept and send.",
      paymentLock: "A payment to this contact may have been sent. Check it again before you pay again.",
      paymentLockPlatform: "A payment to this contact from your Platform balance may have been sent.",
      paymentLockShielded: "A payment to this contact from your Shielded balance may have been sent.",
      mixingOnly: "The wallet is unlocked for mixing only. Unlock it fully to pay.",
      request: "They sent you a contact request. Accept and pay accepts it and pays in one step.",
    },
    resolve: {
      sent: "The payment was sent. You can pay this contact again.",
      notSent: "The payment was not sent. You can pay this contact again.",
      unknown: "Still not known. Check again once the wallet has synced.",
    },
    accepted: "You and {name} are now contacts.",
    nothingPaid: "Nothing was paid.",
    starting: "Starting DashPay…",
    joinLine: "Join DashPay to pay people by their username.",
    join: "Join DashPay",
    retry: "Try again",
    toAddress: "Send to an address",
    toAddressInstead: "Send to an address instead",
    pickerError: "Could not read your contacts: {error}",
    loading: "Loading contacts…",
    noOneMessage: "No contact or DashPay username starts with “{text}”.",
    noMatch: "No contacts match",
    noMatchMessage: "Search by name or username.",
    clear: "Clear search",
    updatingTitle: "Your contacts are being updated",
    noContacts: "No contacts yet",
    keepTyping: "Keep typing to search DashPay usernames.",
    typeUsername: "Type a username above to find someone on DashPay.",
    search: "Search contacts or a username",
    updating: "Your contacts are being updated.",
    notOnDashPay: "Sending to someone who is not on DashPay?",
    frequent: "Frequent contacts",
    form: "Send to {name}",
    change: "Change",
    note: "Note",
    noteHint: "Kept with the transaction in this wallet; not sent to the contact.",
    reading: "Reading the contact…",
    openInContacts: "Open in Contacts",
    showTransaction: "Show transaction",
    checking: "Checking…",
    checkAgain: "Check again",
    unlock: "Unlock",
    pay: "Send to {name}",
    /** The title of the sheet that confirms a payment to a contact and gives its result: one line, "To {name}" is enough. */
    payTitle: "Send to {name}",
    acceptAndPay: "Accept and pay",
    /** The "From" step (C-funding D-C5, P16): each form starts on a source that can pay, never remembered. */
    from: {
      title: "From",
      /** The form started on `source` (a row's label) because the Dash wallet is empty and it can pay. */
      chosenForYou: "Selected because {source} has funds that can pay this recipient.",
      core: "Dash wallet",
      shielded: "Shielded balance",
      platform: "Platform balance",
      mixedEmpty: "No fully mixed funds available to send.",
      /** Mixed holds coins, none of them free to send, and some CoinJoin coins (mixed or not) are held after a mixing session. */
      mixedHeld: "None of your mixed coins can be sent right now. Some are held after mixing: Return to wallet on the CoinJoin page frees them.",
      /** Mixed holds coins, none of them free to send now, and none is held after a mixing session. */
      mixedBusy: "None of your mixed coins can be sent right now. They're confirming, locked, or in use.",
      /** What Mixed can send did not read. */
      mixedUnread: "Could not read what Mixed can send.",
      mixedAvailable: "{amount} available to send",
      notOffered: "Not available on this network yet.",
      empty: "No balance to send from.",
      acceptsToo: "Accept and pay can only use your Dash wallet balance.",
      /** `name` the payee, `amount` and `received` with their unit, `source` a row's label. */
      confirm: "Send {amount} to {name} from your {source}. They receive about {received}. Network fee {fee}.",
      /** `total` the amount and the network fee, with its unit. */
      total: "About {total} leaves your {source}: {amount} to {contact} and about {fee} in Platform fees.",
      sent: "The payment is on its way to {name}’s wallet.",
      unknown: "We couldn't confirm this payment. It may still go through. Don't pay again until it's settled.",
      notSent: "The payment was not sent. You can pay this contact again.",
      belowMinimum: "The smallest payment from here is {min}. Send a smaller amount from your Dash wallet.",
      movePending: "Another Platform transfer is still being confirmed. Try again when it is done.",
      shieldedPending: "An earlier Shielded payment is still being checked. Try again when it's settled.",
      /** `shieldedPending` while what holds the payment back is a hold: no "Try again". */
      shieldedHeld: "Part of your Shielded balance is held by an earlier payment that may still go through. You can send from Shielded once it settles.",
      /** The same on a phone, in the row of "Any balance" in the From sheet, which has room for two lines. */
      shieldedHeldShort: "An earlier payment holds part of your Shielded balance.",
    },
  },
  /** As `transfer.status`, for a payment from the Platform addresses. */
  status: {
    settledUnknown: {
      title: "Settled with another payment or move",
      text: "Only one of this payment and another one from the same Platform addresses went through. Check whether the recipient was paid before paying again.",
    },
  },
  /** Pay ▸ From Shielded (PayFromShielded.tsx): to a Shielded address, or out to a Dash address. */
  shielded: {
    title: "Send from Shielded",
    /** Only for a Shielded address: a Dash address takes no memo. */
    memo: "Memo (optional)",
    memoHint: "Up to 32 bytes. DashPay Desktop doesn't show incoming memos.",
    memoTooLong: "The memo is too long.",
    oneRecipient: "Shielded sends to one recipient at a time. Remove the others to send from Shielded.",
  },
  platform: {
    title: "Send from Platform",
    intro: "This is a Dash Platform address. It is paid from your Platform balance.",
    from: "From your Platform balance: {balance}",
    empty: "Your Platform balance is empty.",
    max: "Everything on your Platform addresses. The fee comes out of the amount.",
    fee: "Platform fee usually about {fee}",
    feeFromAmount: "Platform fee usually about {fee}, from the amount",
    quoting: "Working out the fee…",
    enterAmount: "Enter an amount first.",
    rows: {
      from: "From",
      fromValue: "Your Platform balance",
      to: "To",
      amount: "Amount",
      amountEverything: "{amount}, everything",
      fee: "Platform fee",
      feeSource: "Fee taken from",
      totalExact: "Taken from Platform",
      recipientGets: "Recipient gets, about",
    },
    feeValue: "usually about {fee}",
    feeSource: 'The fee is taken from the "Fee taken from" address. It\'s usually about {fee}, and at most {keeps}.',
    feeFromAmountNote: "The fee comes out of the amount, so the recipient gets a little less.",
    confirmText: "Dash Platform pays the address below. This cannot be undone.",
    go: "Confirm & send",
    running: { title: "Sending…", text: "Dash Platform confirms the payment. You can close this: Activity shows it." },
    done: {
      title: "Sent",
      confirmed: "Dash Platform confirmed the payment.",
      debit: "{amount} left your Platform balance, including the fee.",
      debitAbout: "About {amount} left your Platform balance, including the fee.",
      text: "{taken} left your Platform balance, the fee included. Activity shows the payment.",
      textAbout: "About {taken} left your Platform balance, the fee included. Activity shows the payment.",
    },
    pending: {
      title: "Waiting for Platform",
      text: "Not confirmed yet. Activity shows it when it is. Don't pay again until then.",
    },
    failed: {
      title: "Did not go through",
      text: "Not taken in time. It may still go through; Activity shows it if it does. Until then, only this same payment can be retried.",
    },
    replaced: { title: "Replaced by a retry", text: "This payment was replaced by a retry. Activity shows the retry." },
    settled: {
      went: { title: "Sent", text: "That payment went through. Activity shows it." },
      refused: { title: "Not sent", text: "Dash Platform refused this payment. Nothing was sent; you can send it again." },
    },
    noRetry: "This can't be retried from here. Check Activity, then send again if it didn't go through.",
    waiting: "A payment or move from Platform isn't confirmed yet. Send again once Activity shows it went through.",
    held: "An earlier payment from Platform may still go through. Wait for it, or retry that same payment.",
    heldMove: "A move to your Dash wallet may still go through. Wait for it, or move again from Transfer.",
    heldOther: "An earlier payment or move from Platform may still go through. Wait for it to finish.",
    expired: "This payment's details expired. Review it again.",
    quoteChanged: "Balances changed since you reviewed this payment; review it again.",
    reviewAgain: "Review again",
    retry: "Retry this payment",
    retrying: "Working out the fee…",
    back: "Back",
    close: "Close",
    view: "View in Activity",
    went: "That payment went through.",
    retryNote: "This retries your earlier payment. If that one went through, nothing more is sent.",
    earlier: "An earlier payment of {amount} to {to} may still go through.",
    retryThat: "Retry that payment",
    gone: "That payment can no longer go through. Check the amount and send again.",
    recipient: {
      core: "This is a Dash address. Send to it from your Dash wallet.",
      shielded: "This is a shielded address. You can't send to it from Platform yet.",
      network: "This Platform address is for another network.",
      own: "This is one of your own Platform addresses.",
      /** Someone else's address of a type Dash Platform no longer pays. */
      oldAddress: "This Platform address is too old to receive. Ask for a new one.",
      invalid: "This is not a valid Platform address. Please recheck.",
    },
    outOfRangeMin:
      "The amount, and what it takes from each Platform address, must be at least {min}. Try another amount, or Max.",
    outOfRange: "Dash Platform does not take a payment of this amount.",
    trustMismatch: "Your Platform addresses couldn't be verified. Nothing was sent.",
  },
  /** Non-Dash cryptocurrency address detected on the Pay screen, handing off to Dash DEX. */
  external: {
    subtitle: "Enter the amount. The swap converts it and delivers {symbol} to this address.",
    networkAsset: "Network & asset",
    denomination: "Amount denomination",
    available: "{label}: {amount}",
    uriAmountHint: "Payment request asks for {amount} {symbol}.",
    continueInDex: "Continue in Dash DEX",
    mainnetOnly: "Cross-chain swaps via Dash DEX are available on Mainnet only.",
    enterAmount: "Enter the {unit} amount to swap first.",
    loadingPrice: "Loading {unit} price…",
    priceUnavailable: "{unit} price is unavailable.",
    hiddenDiscreet: "Hidden while discreet mode is on.",
    invalidAssetAmount: "Enter a valid {symbol} amount.",
    amountTooSmall: "Amount is too small to swap.",
    exceedsBalance: "Amount exceeds your spendable balance.",
    watchOnly: "This watch-only wallet cannot sign Dash DEX swaps.",
  },
  /** Every source to every kind of address (sendMatrix.ts, SendRoute.tsx). */
  route: {
    /** A source that pays this kind of address only through the address's own balance. */
    moveFirst: {
      toShielded: "{source} can't send to a Shielded address directly. Move funds to your Shielded balance, then send from there.",
      toPlatform: "{source} can't send to a Platform address directly. Move funds to your Platform balance, then send from there.",
      mixedToPlatform: "Mixed funds can't go to Platform directly. Move them to Shielded first, then to Platform.",
      actionShielded: "Move to Shielded",
      actionCore: "Move to Dash wallet",
      actionPlatform: "Move to Platform",
    },
    memo: "Use your Shielded balance to include a memo, or clear the memo to pay from your Dash wallet.",
    /** The Dash wallet pays a Shielded address from coins the user chose: they hold too little. */
    coinsShort: "Your selected coins hold {available}. This payment takes {needed} with the fee.",
    /** One of the chosen coins cannot pay a Shielded address. */
    coinsUnusable: "A selected coin can't pay a Shielded address. Choose confirmed coins that aren't locked, mixed or in use.",
    unknown: "Check Activity before sending again.",
    pendingTitle: "Payment pending",
    pendingNote: "Check Pending transfers on Home before sending again.",
    pendingTo: "Payment pending to {recipient}.",
    sentToShielded: "Sent to Shielded",
    recipientUnavailable: "This payment is paused until the wallet can verify its recipient.",
    restoreTitle: "Recover to your own wallet?",
    restoreText: "The original recipient of {amount} in Shielded transfers is unknown. Any unclaimed funds will go to your own Shielded balance, less fees. This won’t pay anyone else.",
    restoreConfirm: "Recover to my wallet",
    oneRecipient: "Remove the other recipients to send from your {source}.",
    confirm: {
      to: "To",
      amount: "Amount",
      from: "From",
      back: "Back",
      /** What a payment from chosen coins uses: none but these, and not always all of them. */
      onlyCoins: { one: "Only your selected coin", other: "Only your {count} selected coins" },
    },
    sheet: {
      sendingTo: "Sending to {recipient}",
      sentTo: "Sent to {recipient}",
      keepsGoing: "You can close this. The payment keeps going.",
    },
    /** What a payment's sheet says of its state. */
    card: {
      title: "Payments",
      to: "{amount} from your {source}",
      moving: "Payment pending. This can take a few minutes.",
      movingAuto: "Sending… This can take a few minutes.",
      /** The sync stopped while the first step was on its way, or may have been; `pay.sync.restart` follows. `{resume}`:
       * the button that goes on where the payment does not by itself. */
      movingSyncOff: "Not paid yet. The Dash for this payment may be on its way to your Dash wallet. If it is, it shows once the sync runs, and the payment goes on by itself or when you choose {resume}.",
      /** The sync stopped once the first step was in, before the payment itself was sent; `pay.sync.restart` follows. */
      readySyncOff: "Not paid yet. The Dash for this payment is in your Dash wallet. The payment goes on by itself once the sync runs, or when you choose {resume}.",
      ready: "Resume this payment to send it to the recipient.",
      /** Cancel was chosen for a payment that may have been sent, and waits until another one is: in place of what is
       * said of this one, its buttons off. */
      cancelWaits: "Waiting for another payment to finish sending.",
      awaitingPassphrase: "Quick unlock didn’t send this payment. Choose {resume} to send now, or unlock with your wallet passphrase to let it send automatically.",
      readyAuto: "Sending… Keep your wallet unlocked and connected.",
      readyAutoOpen: "Sending… Waiting for a network connection.",
      autoRefused: "Couldn't send automatically. {reason}",
      readyShort: "There are fewer funds available than expected. Resuming will use other funds in your Dash wallet to pay {amount}.",
      sent: "Payment sent.",
      /** No answer says whether the network took it, as after an ordinary payment's `pay.result.title.unknown`. `{resume}`:
       * the button that hands the same transaction over again. */
      unknown: "This payment may have been sent. The app can't tell yet. {resume} sends the same payment again, so the recipient can't be paid twice.",
      /** As `unknown`, and the wallet has lost the transaction, so nothing can be sent again. */
      unknownGone: "This payment may have been sent. The app can't tell, and it can't send the payment again.",
      notMoved: "Payment failed. Nothing was sent.",
      notMovedArrived: "Nothing was sent to the recipient. The funds are in your Dash wallet.",
      notMovedUnknown: "Nothing was sent to the recipient. Check your {source} before trying again.",
      cancelledMoved: "Payment cancelled. Any funds already withdrawn stay in your Dash wallet.",
      cancelledNotMoved: "Cancelled. Nothing was moved or sent.",
      cancelledUnknown: "Payment cancelled. Any funds that arrive will stay in your Dash wallet.",
      cancelledNoRecord: "Payment cancelled. Check your {source} for any withdrawals.",
      finish: "Resume",
      finishing: "Sending…",
      cancel: "Cancel",
      dismiss: "Dismiss",
    },
    /** A two-step payment as one pending payment: its history row, its sheet, Home's line when in trouble. */
    pending: {
      title: "Payment",
      to: "To",
      chip: "Pending",
      /** In place of `chip` in history: nothing was sent, and only the user sends it now. */
      chipNotSent: "Not sent",
      /** In place of `chip` in history: it may have been sent. */
      chipUnknown: "Status unknown",
      notMoved: "Payment of {amount} didn't go through",
      refused: "Couldn't send {amount}",
      /** Step 2 was handed over and no answer came: it may have gone out. */
      unknown: "Can't tell yet whether {amount} was sent",
      /** Ready a long while, and only the user's Finish sends it. */
      waiting: "Payment of {amount} is waiting for you",
      short: "Not enough arrived to send {amount}",
      late: "Payment of {amount} is taking longer than usual",
    },
    cancelAsk: {
      title: "Cancel this payment?",
      text: "The recipient won't be paid. Moved funds stay in your Dash wallet.",
      confirm: "Cancel payment",
      /** The button that goes back and changes nothing. "it" is the payment. */
      keep: "Keep it",
      /** Under "Cancel this payment?" and "Dismiss this payment?", of a payment that may have been sent. "it" is the payment. */
      mayGo: "It may still go through. Before paying again, make sure it can no longer confirm, or you could pay twice.",
      /** Over the button "Dismiss", which only puts the payment out of sight. */
      dismissTitle: "Dismiss this payment?",
    },
    refused: {
      open: "Another payment is pending. Wait for it to finish or cancel it first.",
      /** Opens that other payment's sheet. */
      show: "View payment",
      changed: "The fees changed. Check the amounts and start again.",
      cancelled: "This payment was cancelled.",
      retry: "Payment unavailable. Try again in a moment.",
      /** Cancel was chosen for a payment that may have been sent, and gave up, as another one took too long to send. Under
       * that payment until it is cancelled or resumed, so it can be read much later. */
      cancelGaveUp: "Not cancelled: another payment was still being sent. Try again.",
      short: "Add funds to your Dash wallet to resume this payment, or cancel it.",
      failed: "Payment failed. Try again or cancel the payment.",
      passphrase: "Enter your passphrase to resume this payment.",
    },
  },
} as const satisfies Tree;
