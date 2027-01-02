import type { Tree } from "../core";

export const app = {
  /** The splash while the engine opens the network, and the window before the wallets are read. */
  loadingWallet: "Loading wallet…",
  tryAgain: "Try again",
  walletsFailed: "Could not load the wallets",
  /** The splash when the network cannot be opened. `error` is the engine's message. */
  openFailure: {
    tooNew: "A newer version of DashPay Desktop wrote this wallet. Open it with that version; nothing was changed. ({error})",
    "tooNew@mobile":
      "A newer version of DashPay Desktop wrote this wallet. Update DashPay Desktop to open it; nothing was changed. Don't remove the app: that deletes the wallet data on this phone. ({error})",
    failed: "DashPay Desktop could not open the wallet: {error}",
  },
  /** Instead of the wallet when the session before (a close, a network switch) still holds its data. */
  storageInUse: {
    title: "DashPay Desktop is still closing your wallet data",
    text: "DashPay Desktop is still closing your wallet data. Your funds are safe. Try again in a moment, or restart DashPay Desktop to finish.",
    "text@mobile":
      "DashPay Desktop is still closing your wallet data. Your funds are safe. Try again in a moment, or close DashPay Desktop and open it again to finish.",
    /** When trying again can't help until a restart. */
    textRestartOnly: "DashPay Desktop is still closing your wallet data. Your funds are safe. Restart DashPay Desktop to finish.",
    "textRestartOnly@mobile":
      "DashPay Desktop is still closing your wallet data. Your funds are safe. Close DashPay Desktop and open it again to finish.",
    tryAgain: "Try again",
    restart: "Restart DashPay Desktop",
    "restart@mobile": "Close DashPay Desktop",
    /** A phone, under the same title, after Quit or Close DashPay was tapped and until the app is gone. */
    closing: "DashPay Desktop closes by itself when that's done. Your funds are safe.",
  },
  /** File ▸ Open URI… */
  openUri: {
    title: "Open URI",
    field: "Payment request or link",
    open: "Open",
  },
  about: {
    title: "About DashPay Desktop",
    version: "Version",
    engine: "Engine",
    network: "Network",
  },
  /** A lock the engine refused, as a toast. `error` is the engine's message. */
  lockFailed: "Could not lock: {error}",
  /** A command this build of dw-app does not have, where the screen needs it. */
  unavailableInBuild: "This is not available in this build.",
  /** The placeholder text of a route that is not built yet. */
  notYet: {
    explore: "Spend & buy is not available yet.",
  },
  /** Why a link was not opened. */
  link: {
    /** `error` is the engine's message. */
    failed: "Could not open the link: {error}",
    whileWiping: "The link was not opened: close “Delete all wallet data?” first",
    addressRequest: "DashPay Desktop does not hand addresses to other apps",
    dashConnect: "DashConnect links are not supported",
    integration: "Exchange links are not supported",
    notALink: "This is not a link DashPay Desktop can open",
    tooLong: "This link is too long to open",
    /** There is no wallet yet, or the app has only just started. "Ready": set up and open. */
    notSaved: "This invitation couldn't be saved. Open the link again once your wallet is ready.",
    payment: {
      doubleSlash: "This payment link starts with dash:// — Dash links start with dash: alone",
      notDashUri: "This is not a Dash payment link",
      unparsable: "This payment link could not be read",
      invalidAddress: "The address in this payment link is not valid on this network",
      invalidAmount: "The amount in this payment link is not valid",
    },
  },
  /** The links a window kept for later ("Links you opened"). */
  savedLinks: {
    title: "Links you opened",
    open: "Open",
    remove: "Remove",
    later: "Later",
    /** The toast for a link kept while there is no wallet yet. */
    saved: "Link saved. It opens once your wallet is set up.",
    /** The toast for an invitation opened during onboarding. */
    invitationSaved: "Invitation saved. It is waiting for you once your wallet is set up.",
    gone: "This link is no longer saved.",
    loadFailed: "Could not read the saved links.",
    /** The stash keeps an invitation an open claim holds. */
    held: "This invitation is being claimed. Finish that claim first.",
    kind: { payment: "Payment request", contact: "Contact", invitation: "DashPay invitation" },
    /** When the link was kept. */
    opened: {
      justNow: "Opened just now",
      minutes: { one: "Opened {count} minute ago", other: "Opened {count} minutes ago" },
      hours: { one: "Opened {count} hour ago", other: "Opened {count} hours ago" },
      yesterday: "Opened yesterday",
      days: { one: "Opened {count} day ago", other: "Opened {count} days ago" },
    },
  },
  /** A file call that failed. */
  file: {
    dialog: "The file dialog could not be shown.",
    tooLarge: "The file is too large.",
    read: "The file could not be read.",
    write: "The file could not be saved.",
  },
  /** A spend refused while the wallet's filter scan is replayed. */
  rescan: {
    running: "The wallet is catching up. You can send once it's done.",
    interrupted: "The last check was interrupted. Finish it in Repair ▸ Rescan before sending.",
    /** Toast at a start that found block data missing: the wallets are scanned again from there. */
    blocksMissed: "Some blocks were missed. The wallet is checking them again now. You can send once it's done.",
  },
  /** Every coin of the Dash wallet is held until a rescan checks what a chain reorganization gave back. */
  rescanHold: {
    text: "Your Dash is held until a check finishes. Run Rescan from the wallet's birth in Repair.",
    action: "Rescan",
  },
  /** Home and Pay, while the first start after an update replays this wallet from its birth. */
  upgradeReplay: {
    label: "Checking history after the update",
    text: "Checking this wallet's history after the update. You can send when it's done, usually in a few minutes.",
  },
  /** The confirm sheets when the fees are a tenth of the amount or more. */
  feeWarning: {
    most: "Most of this goes to fees.",
    percent: "Fees are {percent}% of this amount.",
  },
  /** Amount entry in fiat. `currency` is a currency code ("EUR"). */
  fiat: {
    toggle: "Enter the amount in {unit}",
    notFresh: "Prices are over 30 minutes old: enter the amount in DASH.",
    unavailable: "Prices unavailable: enter the amount in DASH.",
    notKept: "The {currency} amount couldn't be converted. Enter it in DASH.",
    tooLarge: "That amount is too large to convert to DASH.",
    /** `example` is a number as typed: "12.50", or "1250" for a currency with no minor unit. */
    invalid: "Enter an amount in {currency}, for example {example}.",
  },
  /** Shown by React error boundaries instead of a blank window when a screen, sheet or the app throws during render. */
  errorBoundary: {
    screenTitle: "Something went wrong on this screen",
    screenMessage: "This screen couldn't be shown. Anything already started keeps running; check Activity to see its status. Reload the screen, or go to another one.",
    sheetTitle: "Could not display this panel",
    sheetMessage: "This couldn't be shown. Anything already started keeps running. Try again or close it.",
    sheetMessageNoClose: "This couldn't be shown. Anything already started keeps running. Try again.",
    rootTitle: "Something went wrong",
    rootMessage: "Something went wrong showing this screen. Anything already started keeps running. Reload the window, or copy the details to report it.",
    "rootMessage@mobile": "Something went wrong showing this screen. Anything already started keeps running. Reload the app, or copy the details to report it.",
    reloadScreen: "Reload screen",
    goHome: "Go to Home",
    tryAgain: "Try again",
    close: "Close",
    checkActivity: "Check Activity",
    transferMessage: "Something went wrong showing this transfer. Check Activity to see whether it was sent.",
    lockFailed: "Could not lock the wallet. Try locking again before continuing.",
    reloadWindow: "Reload window",
    "reloadWindow@mobile": "Reload app",
    copyDetails: "Copy details",
    details: "Technical details",
  },
} as const satisfies Tree;
