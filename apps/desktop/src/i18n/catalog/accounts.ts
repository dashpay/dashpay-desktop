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
    /** In Settings ▸ Wallets, under a wallet restored from its phrase that has no further accounts here. "Add
     * account" is the button. */
    back: "Accounts this wallet had before don't come back by themselves. Add account brings them back one by one.",
    /** In the sheet, under the text above, when the chosen wallet was restored from its phrase. */
    earlier: "This may bring back an account the wallet had before, with its balance once it has synced. Its name doesn't come back. An empty account doesn't mean there are no more: add them one by one.",
    /** Under the text above. Other apps given the phrase show the first account only. */
    otherApps: "Other wallet apps show only the first account of a recovery phrase.",
    /** The choice of the wallet the account is added to, when there are several. */
    wallet: "Wallet",
    name: "Name (optional)",
    submit: "Add account",
    /** After it was added; `name` is "Account 2" or the user's name for it. */
    added: "{name} was added",
    /** Refused. They may still hold a Shielded or Platform balance, so they aren't called empty. */
    empty: "None of your last three accounts in this wallet has a confirmed payment or a username yet. Use one of them before you add another.",
    /** Refused: the same, but they aren't all synced (or the app is offline), so it isn't known yet whether they were used. */
    notSynced: "Your last three accounts in this wallet aren't all synced yet, so one of them may have been used before. Keep them open and the app online until they are synced, then try again.",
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
    /** Refused: an account was added or went while the sheet was open. Nothing was removed. */
    changed: "This wallet's accounts have changed, so nothing was removed. Close this and check them before you remove the wallet.",
  },
  /** In the recovery phrase sheet, for a wallet with several accounts. */
  phrase: "This recovery phrase restores every account of {wallet} in this app. After a restore, add them one by one with Add account.",
  /** On the last screen after a wallet was restored from its phrase or a file. */
  afterRestore: "Did this wallet have more accounts? They don't come back by themselves. Bring them back one by one with Add account in Settings ▸ Wallets.",
  /** Before sending from one of the user's accounts to another of the same wallet. */
  linked: "Both accounts are yours. Unless you send from Shielded, anyone can see this payment, and it ties the two accounts together.",
  /** Before giving a username from one of them to another. */
  linkedTransfer: "Both accounts are yours. Anyone can see this transfer, and it ties the two accounts together.",
} as const satisfies Tree;
