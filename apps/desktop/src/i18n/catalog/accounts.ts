import type { Tree } from "../core";

/** Accounts under a wallet: each has its own addresses, username, contacts and balance, and all of them share the
 * wallet's recovery phrase. "Wallet" and "account" are two different things in every language. */
export const accounts = {
  /** An account the user gave no name, in the wallet menu and Settings ▸ Wallets. `number` counts from 1. */
  numbered: "Account {number}",
  add: {
    /** A button beside "Add wallet", and the title of its sheet. */
    title: "Add account",
    body: "An account has its own addresses, username, contacts and balance. It uses the same recovery phrase as its wallet, so there is nothing new to back up.",
    /** Under the text above, and in Settings ▸ Wallets under a restored wallet without accounts. "Add account" is
     * the button. They come back one at a time, in their order. */
    back: "If this wallet had more accounts before, Add account brings back each one with its balance.",
    /** Under the text above. Other apps given the phrase show the first account only. */
    otherApps: "Other wallet apps show only the first account of a recovery phrase.",
    /** The choice of the wallet the account is added to, when there are several. */
    wallet: "Wallet",
    name: "Name (optional)",
    submit: "Add account",
    /** After it was added; `name` is "Account 2" or the user's name for it. */
    added: "{name} was added",
    /** Refused: three accounts in a row without a confirmed use, or not synced yet, as right after a restore. */
    empty: "Your last three accounts in this wallet are empty or still syncing. Use one of them first, or wait until they are synced.",
    limit: "This wallet has all the accounts it can have.",
  },
  remove: {
    title: "Remove account",
    /** `wallet`: the name of the wallet whose phrase it is. */
    question: "Remove {name} from this device? As long as you have {wallet} or its recovery phrase, Add account brings it back.",
    funded: "{name} holds {amount}. Once it is removed, only the recovery phrase of {wallet} (and BIP39 passphrase, if you set one) or a backup can bring these funds back.",
    "funded@mobile": "{name} holds {amount}. Only the recovery phrase of {wallet} (and extra recovery word, if you added one) or a backup can bring it back.",
    /** Above the list of all of a wallet's accounts with their balances, when the wallet is removed. */
    all: "This removes all of its accounts:",
    /** In that list, for an account whose balance isn't known yet. */
    unknown: "Balance not known yet",
  },
  /** In the recovery phrase sheet, for a wallet with several accounts. */
  phrase: "This recovery phrase restores every account of {wallet} in this app. After a restore, Add account brings back each one.",
  /** On the last screen after a wallet was restored from its phrase or a file. */
  afterRestore: "Did this wallet have more accounts? Add account in Settings ▸ Wallets brings back each one with its balance.",
  /** Before sending from one of the user's accounts to another of the same wallet. */
  linked: "Both accounts are yours. Unless you send from Shielded, anyone can see this payment, and it ties the two accounts together.",
} as const satisfies Tree;
