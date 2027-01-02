import type { Tree } from "../core";

export const home = {
  title: "Home",
  hero: {
    label: "Balance",
    show: "Show balance",
    hide: "Hide balance",
    unavailableTitle: "Not available until sync completes",
    unavailable: "Balance unavailable",
    /** A breakdown amount that could not be read; shown as "—", said to screen readers. */
    notAvailable: "not available",
    /** A breakdown amount still being read; shown as "…", said to screen readers. */
    loading: "loading",
    /** A phone's syncing glyph beside a balance's name, said to screen readers. */
    syncingMark: "syncing",
  },
  /** Home's notice on a phone or tablet of wallets that only the file or keys they were added with bring back: its title, on the row and over the sheet the row opens. The sentence under it is `settings.backups.keysOnly`. {wallet} is the wallet's name; {count} is how many wallets, when it is more than one. */
  keepFile: {
    title: "Keep the file or keys of {wallet}",
    titleMany: { one: "Keep the files or keys of {count} wallet", other: "Keep the files or keys of {count} wallets" },
  },
  /** A DashPay profile publishes a payment address that isn't this wallet's. `name` is "@" and the username. */
  ownAddress: {
    title: "Payments to {name} may go to someone else",
    titleUnnamed: "Payments to your profile may go to someone else",
    text: "Your DashPay profile shows a payment address that isn't in this wallet. An app you connected may have changed it.",
    fix: "Use my address",
    keep: "Keep it",
    done: "Your profile no longer shows that address. Disconnect apps you don't trust in Settings ▸ Advanced ▸ Connected apps.",
    /** One of several addresses is put back; the notice stays for the other. */
    some: "One address couldn't be changed yet. Try again in a moment.",
    notReady: "Your address isn't ready yet. Unlock the wallet, let it finish syncing, and try again.",
  },
  /** A payment from the Shielded balance (a swap's deposit, a merchant's payment) that was not sent after its Dash had moved to the Dash wallet, as when the app was closed in between. The title stands on a phone's row alone, the rest in the sheet it opens. */
  unsentPayment: {
    title: "A payment wasn't sent",
    arrived: "The Dash moved from your Shielded balance is in your Dash wallet. Your next payment can use it.",
    coming: "The Dash moved from your Shielded balance is on its way to your Dash wallet. Your next payment can use it.",
  },
  /** The hero's line above the balance. */
  sync: {
    syncing: "Syncing, balance may change",
    /** A phone's sync pill for `syncing`: the least text, never cut. */
    syncingShort: "Syncing",
    stopped: "Sync stopped",
    /** The start reads through the blocks stored on this device before it connects. */
    checking: "Checking blocks",
    /** A phone's sync pill for `checking`, beside a bar: the least text, never cut. */
    checkingShort: "Checking",
    notStarted: "Not synced yet",
    unreadable: "Can't check sync",
    unknownSyncing: "Syncing balance",
    unknownNotSynced: "Not synced yet",
    /** No network, or no peer answering: what is shown may be out of date. */
    offline: "No connection",
  },
  /** The sync held back until the phone is on Wi-Fi. */
  wifiWait: {
    title: "Waiting for Wi-Fi",
    /** The download had begun, and Wi-Fi went away. */
    paused: "Download paused until Wi-Fi is back",
    /** Something on its way, such as a payment, ends first. */
    later: "The sync will wait for Wi-Fi once what is under way is done",
    now: "Download now",
  },
  /** A notice on a phone's Home while a long catch-up runs: the bold title, and one line under it. */
  keepOnScreen: {
    title: "Keep DashPay on the screen",
    text: "Syncing stops when you leave the app.",
  },
  /** The breakdown under the hero: each pool's name and what it is. */
  pools: {
    core: { title: "Dash", subtitle: "Dash wallet" },
    mixing: { title: "Mixing", subtitle: "CoinJoin in progress" },
    mixed: { title: "Mixed", subtitle: "CoinJoin funds" },
    shielded: { title: "Shielded", subtitle: "Private balance" },
    platform: { title: "Platform", subtitle: "Platform addresses" },
  },
  mixed: { mixing: "Mixing" },
  poolInfo: {
    /** A pool's sheet gives the whole amount (a phone shows balances shortened, W4). */
    exact: "Exact balance: {amount}",
    /** A phone's balance sheet: the first line, every balance together. */
    total: "Total",
    /** A phone's balance sheet's title: it lists every balance. */
    balances: "Balances",
    mixing: { title: "Mixing balance" },
    mixed: { title: "Mixed balance" },
    core: { title: "Dash" },
    shielded: { title: "Shielded balance" },
    platform: { title: "Platform addresses" },
  },
  /** The Core row's subtitle: what is still arriving, and what is held. Parts joined by `separator`. */
  core: {
    pending: "{amount} pending",
    /** On its way to the Dash wallet from Platform or Shielded (`incoming_transfers`). */
    arriving: "{amount} arriving",
    /** On its way to a balance not read yet: in the total, so in the row that holds it. */
    moving: "{amount} moving between balances",
    pendingExcluded: "{amount} held",
    pendingDetail: "Included in your balance while it confirms",
    pendingExcludedDetail: "Not included until it's confirmed",
    immature: "{amount} immature",
    locked: "{amount} locked",
    separator: " · ",
    /** Under a balance offered for spending that is lower than Home's Dash: what of Home's figure it leaves out. */
    gap: {
      coinjoin: "{amount} in CoinJoin",
      /** CoinJoin denominations on ordinary addresses, including coins still being mixed. */
      denominated: "{amount} mixed",
      reserved: "{amount} reserved",
      /** Coins locked in coin control (dash-qt "Lock unspent"). */
      locked: "{amount} locked",
      /** The rest of the difference, when no named part accounts for it. */
      unavailable: "{amount} not available now",
    },
    /** Coins a dropped payment holds back, every one of known value. */
    heldUnfinished: "{amount} held by a stopped payment",
    /** As `heldUnfinished`, when some held coins' value is unknown: {amount} sums the known ones. */
    heldUnfinishedAtLeast: "At least {amount} held by a stopped payment",
    /** No held coin's value is known; {count} is how many are held. */
    heldUnfinishedUnvalued: {
      one: "A coin held by a stopped payment",
      other: "{count} coins held by a stopped payment",
    },
    /** The link beside the held line that opens `heldUnfinished.wayOut…`. */
    heldWhatCanIDo: "What can I do?",
  },
  /** What to do about the coins a dropped payment holds. A wallet a recovery phrase restores is
   * removed and added again, scanning the whole chain (the …Single texts when it is the only open
   * wallet); one added from a seed without a phrase, or from a wallet.dat with legacy address
   * ranges, is kept (`keep…`). While a transaction that uses a held coin isn't final, any other
   * waits (`waiting`). The labels are the app's own. */
  heldUnfinished: {
    waiting:
      "This payment was stopped, but the coins it was using are still held. A transaction using some of them isn't final yet. When it is, this shows how to get the rest back. Until then, don't remove or restore {wallet}.",
    wayOut:
      "This payment was stopped, but the coins it was using are still held. To get back any coins the payment didn't spend, you'll remove {wallet} and restore it from its recovery phrase. First make sure you have that phrase, and its BIP39 passphrase if the wallet was created with one. That isn't the passphrase you unlock DashPay Desktop with: the same words without it restore a different wallet. Check too whether you added {wallet} as {coreCompat}, because you need to choose the same again. Keep your own copies of any masternode keys or shared-masternode standbys you added, because the phrase doesn't restore them. Removing {wallet} also unlocks any coins you locked with {lockUnspent} in {tools} ▸ {coinSelection}, so note which they are and lock them again before you send or mix. Then, in {settings} ▸ {walletTab}, remove {wallet} (if it asks you to open another wallet first, do that), and restore it with {addWallet} and its phrase. Open {optionsTitle}, enter the BIP39 passphrase if it has one, set {coreCompat} the same way as before, and under {scanFrom}, choose The beginning. It scans the whole chain again, which can take a long time. Coins the payment didn't spend come back once it has finished syncing. Until then, coins {wallet} has already spent can show as unspent, so don't send anything from it until syncing finishes: the network won't accept a payment that uses one of them. If the unfinished payment was replaced by a newer version that hasn't confirmed yet, a coin only that newer version uses can also come back as unspent. Spending it conflicts with that payment, and only one of the two goes through.",
    wayOutSingle:
      "This payment was stopped, but the coins it was using are still held. To get back any coins the payment didn't spend, you'll remove {wallet} and restore it from its recovery phrase. First make sure you have that phrase, and its BIP39 passphrase if the wallet was created with one. That isn't the passphrase you unlock DashPay Desktop with: the same words without it restore a different wallet. Check too whether you added {wallet} as {coreCompat}, because you need to choose the same again. Keep your own copies of any masternode keys or shared-masternode standbys you added, because the phrase doesn't restore them. Removing {wallet} also unlocks any coins you locked with {lockUnspent} in {tools} ▸ {coinSelection}, so note which they are and lock them again before you send or mix. Then, in {settings} ▸ {walletTab}, remove {wallet}. If it asks you to open another wallet first, open it, remove {wallet}, and restore it with {addWallet} and its phrase. Otherwise DashPay Desktop shows {welcomeTitle} once {wallet} is removed: choose {welcomeRestore} and enter its phrase. Open {optionsTitle}, enter the BIP39 passphrase if it has one, set {coreCompat} the same way as before, and under {scanFrom}, choose The beginning. It scans the whole chain again, which can take a long time. Coins the payment didn't spend come back once it has finished syncing. Until then, coins {wallet} has already spent can show as unspent, so don't send anything from it until syncing finishes: the network won't accept a payment that uses one of them. If the unfinished payment was replaced by a newer version that hasn't confirmed yet, a coin only that newer version uses can also come back as unspent. Spending it conflicts with that payment, and only one of the two goes through.",
    wayOutWatchOnly:
      "This payment was stopped, but the coins it was using are still held. To get back any coins the payment didn't spend, you'll remove {wallet} and add it again as a watch-only wallet. First make sure you have its extended public key (the wallet that signs for it can show it) and your own copies of any masternode keys or shared-masternode standbys you added, because the key doesn't restore them. Removing {wallet} also unlocks any coins you locked with {lockUnspent} in {tools} ▸ {coinSelection}, so note which they are and lock them again before you send or mix. Then, in {settings} ▸ {walletTab}, remove {wallet} and add it again with {addWatchOnly} and that key. It scans the whole chain again, which can take a long time. Coins the payment didn't spend come back once it has finished syncing. Until then, coins {wallet} has already spent can show as unspent, so don't create a payment from it until syncing finishes: the network won't accept a payment that uses one of them. If the unfinished payment was replaced by a newer version that hasn't confirmed yet, a coin only that newer version uses can also come back as unspent. Spending it conflicts with that payment, and only one of the two goes through.",
    wayOutWatchOnlySingle:
      "This payment was stopped, but the coins it was using are still held. To get back any coins the payment didn't spend, you'll remove {wallet} and add it again as a watch-only wallet. First make sure you have its extended public key (the wallet that signs for it can show it) and your own copies of any masternode keys or shared-masternode standbys you added, because the key doesn't restore them. Removing {wallet} also unlocks any coins you locked with {lockUnspent} in {tools} ▸ {coinSelection}, so note which they are and lock them again before you send or mix. Then, in {settings} ▸ {walletTab}: add another wallet (a new one is fine), remove {wallet}, and add it again with {addWatchOnly} and that key. It scans the whole chain again, which can take a long time. Coins the payment didn't spend come back once it has finished syncing. Until then, coins {wallet} has already spent can show as unspent, so don't create a payment from it until syncing finishes: the network won't accept a payment that uses one of them. If the unfinished payment was replaced by a newer version that hasn't confirmed yet, a coin only that newer version uses can also come back as unspent. Spending it conflicts with that payment, and only one of the two goes through. You can remove the extra wallet afterwards.",
    keepRaisedLookahead:
      "Keep {wallet}. Restoring it from its phrase may leave some addresses out. The coins this payment was using are still held. The rest of the wallet works as usual.",
    keepNoPhrase:
      "This payment was stopped, but the coins it was using are still held. Keep {wallet}: it has no recovery phrase, so removing it deletes its keys from this computer. The held coins are still yours. The rest of {wallet} works as usual.",
    "keepNoPhrase@mobile": "This payment was stopped, but the coins it was using are still held. Keep {wallet}: it has no recovery phrase, so removing it deletes its keys from this device. The held coins are still yours. The rest of {wallet} works as usual.",
    keepLegacy:
      "This payment was stopped, but the coins it was using are still held. Keep {wallet}: it came from a Dash Core wallet.dat, and restoring it from a phrase would leave some coins out. The held coins are still yours. The rest of {wallet} works as usual.",
  },
  /** The Shielded row's subtitle while a payment that may still go through holds part of it.
   * `amount` is the held total with its unit; `count` the payments holding it. */
  shielded: {
    /** The Shielded row's subtitle while a sync pass runs on a ready account, such as the refresh after a transfer. */
    syncing: "Syncing, balance may change",
    /** While the last sync pass of a ready account failed: the balance may lack a recent move's change. */
    stale: "Balance may be out of date",
    pending: "Pending history (in + out): {amount}",
    credits: { one: "{amount}", other: "{amount}" },
    held: {
      one: "{amount} held for a payment",
      other: "{amount} held for {count} payments",
    },
  },
  platform: {
    outgoing: "Outgoing pending · cached balance",
    held: "Outgoing unconfirmed · cached balance",
    incoming: "Incoming pending · cached balance",
    bothPending: "Transfers pending · cached balance",
    unverified: "Unverified · cached balance",
  },
  shortcuts: {
    label: "Shortcuts",
    receive: "Receive",
    send: "Send",
    backup: "Back up",
    scan: "Scan",
    transfer: "Transfer",
    payContact: "Pay contact",
    requestAmount: "Request",
    swap: "Swap",
    stores: "Stores",
    atms: "ATMs",
    buyDash: "Buy Dash",
    coinJoin: "CoinJoin",
    shielded: "Shielded",
    walletConnect: "WalletConnect",
    activity: "Activity",
    lock: "Lock",
    /** A phone's tile, over Send, while the wallet has a backup to make: its recovery phrase was never backed up
     * (the tile opens the phrase and its check), or its funds need a backup file (it opens Settings ▸ Backups).
     * The verb "back up", never a word for "copy" or "file"; one line, as short as the other titles. */
    backupTile: "Back up",
    /** The bar's own button, and its long press, open the editor. */
    edit: "Edit shortcuts",
    /** What each destination does, in the editor's list. */
    hints: {
      receive: "Show your address and QR code",
      send: "Pay an address, a contact or a link",
      scan: "Pay from a QR code",
      transfer: "Move Dash between your balances",
      payContact: "Pay someone in your contacts",
      requestAmount: "Ask for a set amount with a QR code",
      swap: "Swap Dash and other coins",
      stores: "Places to spend Dash",
      atms: "Buy or sell Dash for cash",
      buyDash: "Buy Dash with a card or bank",
      coinJoin: "Mix coins for more privacy",
      shielded: "Move Dash into your Shielded balance",
      backup: "Back up your recovery phrase",
      walletConnect: "Connect to a web app",
      activity: "See all your transactions",
      lock: "Lock the wallet now",
    },
    editor: {
      title: "Edit shortcuts",
      /** The bar's slots, as buttons; {position} counts from 1, {name} is what is in it. */
      slot: "Shortcut {position}: {name}",
      slots: "Shortcuts on Home",
      /** The list under the slots; {position} is the chosen slot. */
      choose: "Use for shortcut {position}",
      onHome: "On Home",
      /** Why the editor can't change the Back up tile's slot, or move or replace what it covers, until the backup is made. */
      tileWhy: "Back up first",
      moveLeft: "Move left",
      moveRight: "Move right",
      reset: "Use the defaults",
      done: "Done",
      failed: "Your shortcuts couldn’t be saved. Try again.",
    },
  },
  phraseBackup: {
    title: "Back up your wallet",
  },
  backupReminder: {
    title: "Back up your wallet",
    /** Shown once the phrase is backed up (or the wallet has none to back up): the action opens Settings ▸ Backups. */
    text: "Save a backup file and keep it with your recovery phrase.",
    backup: "Back up now",
    later: "Remind me tomorrow",
    dismiss: "Dismiss",
  },
  invitation: {
    title: "You have a DashPay invitation",
    inviter: "Invited by {name}",
    ready: "Claim it to get your DashPay username.",
    claimed: "This invitation has already been claimed.",
    expired: "This invitation has expired.",
    invalid: {
      malformed: "This invitation link is broken.",
      wrongNetwork: "This invitation is for another Dash network.",
      assetLockNotFound: "This invitation isn't ready yet. Try again later.",
    },
    loading: "Checking this invitation…",
    failed: "Could not check this invitation. Try again.",
    claim: "Claim invitation",
    dismiss: "Dismiss",
  },
  history: {
    title: "History",
    /** `percent` has one decimal. */
    syncing: "Syncing {percent}%",
    filter: "Filter",
    failed: "Could not load transactions",
    tryAgain: "Try again",
    loading: "Loading transactions",
    seeAll: "See all transactions",
    /** The History header's link to Activity on a phone. */
    seeAllShort: "See all",
    /** A phone's History before the first payment: one line, no card. */
    none: "No payments yet",
    bip39Restored: "This wallet was restored with a BIP39 passphrase. If it's empty but shouldn't be, remove it and restore again with the exact passphrase.",
  },
  /** The pending transfers sheet: a lock's transaction ID, copied. */
  unfinished: { copyTxid: "Copy transaction ID" },
  /** Why Finish, Try again or Transfer can't be tapped: a watch-only wallet, also one a new PIN was set for without its recovery phrase. */
  keysFirst: "Add this wallet's keys first.",
  /** The banner when the network has upgraded past this version (a security notice). */
  advisory: {
    label: "App update available",
    text: "The network has upgraded. Check for an app update.",
    link: "GitHub releases",
    dismiss: "Dismiss",
    openFailed: "Could not open the releases page.",
  },
  /** The app is connected, but the sync has not moved for minutes. In place of `historyGap`, whose
   * buttons it has. `title` is also a phone's one-line notice; the sheet it opens says `text`. The sync
   * progress sheet says `text` too. */
  syncStuck: {
    title: "Sync is stuck",
    text: "DashPay is connected, but syncing hasn't moved for a while. Restart DashPay Desktop first. If that doesn't help, reset chain data and resync. Your wallets and keys are kept. A resync can take a while, and you can't send until it finishes.",
  },
  /** Open wallets whose history starts before the block data this install keeps: their earlier
   * payments are missing until chain data is reset. `wallet` is a wallet's name. */
  historyGap: {
    title: "Older payments aren't shown yet",
    /** A phone's one-line notice; the sheet it opens says the rest. */
    short: "Older payments not shown",
    oneWallet: "Payments in “{wallet}” before block {height} aren't shown yet, so its balance may be missing coins.",
    wallets: {
      other: "Payments in {count} wallets before block {height} aren't shown yet, so their balances may be missing coins.",
    },
    action: "Reset chain data and resync to fetch them. Your wallets and keys are kept. You can't send until it finishes.",
    notNow: "Not now",
  },
  /** An unfinished Dash Core export's unencrypted temporary file, found at the start. */
  exportStaging: {
    /** Toast: the start deleted it. */
    deleted: "An unfinished Dash Core export was deleted. Export again if you still need it.",
    /** Banner, until dismissed: the start could not delete it; `{path}` is its full path. */
    notDeleted: "An unfinished export couldn't be deleted. It isn't encrypted and can hold your private keys. Delete it yourself: {path}",
    label: "Unfinished export",
    dismiss: "Dismiss",
  },
} as const satisfies Tree;
