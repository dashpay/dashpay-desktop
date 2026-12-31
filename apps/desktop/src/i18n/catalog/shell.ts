import type { Tree } from "../core";

export const shell = {
  /** The compact (phone) layout's shell: top bar, tab bar, the money actions and More. */
  mobile: {
    back: "Back",
    tabs: {
      label: "Main",
      dashpay: "DashPay",
      more: "More",
      /** The tab bar's centre button: opens Send, Receive, Scan and Transfer. */
      money: "Send or receive",
    },
    money: {
      title: "Move money",
      send: "Send",
      receive: "Receive",
      scan: "Scan",
      transfer: "Transfer",
      swap: "Swap",
    },
    more: {
      title: "More",
      search: "Search",
      searchLabel: "Search More",
      noResults: "Nothing matches “{query}”.",
      dashpay: "DashPay",
      lock: "Lock wallet",
      sync: "Sync status",
      discreetOn: "Show balances",
      discreetOff: "Hide balances",
      profileJoin: "Pay friends by their username",
      profileOpen: "View and edit your profile",
      /** The profile card while a username is being registered or contested. */
      profilePending: "Your username is on its way",
      help: "Help & support",
      masternodes: "Masternodes and governance",
      usernameVoting: "Username voting",
      coinJoinSettings: "CoinJoin settings",
      /** The hub's list of power-user features, pushed over it. */
      advanced: "Advanced",
      /** What a More row is for: the words search finds it by, and the line under it where its name alone would mislead. */
      hints: {
        swap: "Trade Dash for other coins",
        coinJoin: "Mix your coins for privacy",
        explore: "Gift cards, stores, ATMs and buying Dash",
        masternodes: "Your masternodes and budget votes",
        marketplace: "Buy and sell usernames",
        usernameVoting: "Vote with your masternodes",
        walletConnect: "Connect testnet apps",
        general: "Display and language",
        security: "Passphrase, locking and recovery phrase",
        wallets: "Add, rename and remove wallets",
        coinjoin: "Mixing rounds and amount",
        backups: "Back up, export and import",
        advanced: "Wallet behaviour, gift cards, DashPay accounts, connected apps and reset",
        about: "Version, license and support",
        information: "Network, version and sync details",
        console: "Run wallet commands",
        peers: "Who this wallet is connected to",
        repair: "Find missing payments",
        addressBook: "Saved and receiving addresses",
        signVerify: "Prove you own an address",
        psbt: "Sign transactions made elsewhere",
        coinSelection: "Choose which coins to spend",
        settings: "Display, wallets, backups and about",
        help: "Contact support, report a problem",
        tools: "Network, console, PSBT and more",
        advancedGroup: "Masternodes, tools and WalletConnect",
        contact: "Send us a report with app details",
        issues: "Public: never share your recovery phrase",
        /** Words search finds Import keys by. */
        importKeys: "Private key, HD seed",
        xpub: "xpub",
      },
    },
  },
  sidebar: {
    label: "Main",
    /** The sidebar's toggle; `shortcut` is Ctrl+B or ⌘B. */
    collapse: "Collapse sidebar ({shortcut})",
    expand: "Expand sidebar ({shortcut})",
    updateAvailable: "Update available",
    restartToUpdate: "Restart to update",
    waiting: { one: "{count} waiting", other: "{count} waiting" },
  },
  toolbar: {
    wallet: "Wallet",
    walletNamed: "Wallet, {name}",
    manageWallets: "Manage wallets",
    notifications: "Notifications",
    notificationsUnread: { one: "Notifications, {count} unread", other: "Notifications, {count} unread" },
    showBalance: "Show balance",
    hideBalance: "Hide balance",
    lockWallet: "Lock wallet",
    myProfile: "My profile",
    myProfileNamed: "My profile, {name}",
    usernameNotLoaded: "Username not loaded",
    noUsername: "No username",
    updating: "Updating…",
    contestPending: "{name} · Pending",
    registeringName: "{name} · Registering",
    registering: "Registering…",
  },
  status: {
    connecting: "Connecting…",
    notSyncing: "Not syncing",
    /** The start reads through the blocks stored on this device before it connects; a percentage can follow. */
    checkingData: "Checking stored blocks…",
    upToDate: "Up to date",
    synchronizing: "Synchronizing with network…",
    syncProgress: "Sync progress",
    hd: "HD",
    peers: { one: "{count} peer", other: "{count} peers" },
    offline: "Offline",
    synced: "Synced",
    syncing: "Syncing",
    /** The sync button while a Platform or Shielded sync did not finish (nothing still syncing). */
    incomplete: "Incomplete",
    /** The status bar's state while the network is up to date and Platform's first sync runs. */
    syncingPlatform: "Syncing Platform…",
    /** The status bar's state while the network is up to date and Shielded's first scan runs. */
    syncingShielded: "Syncing Shielded…",
    platformIncomplete: "Platform isn't synced yet",
    shieldedIncomplete: "Shielded isn't synced yet",
    /** Platform's or Shielded's sync status could not be read. */
    platformUnread: "Couldn't check Platform's sync",
    shieldedUnread: "Couldn't check Shielded's sync",
    unlockFully: "Unlock fully",
    lock: {
      noVault: "No keys",
      noKeys: "Watch-only",
      unencrypted: "Not encrypted",
      locked: "Locked",
      unlockedMixingOnly: "Unlocked for mixing only",
      unlocked: "Unlocked",
    },
    /** The status bar's sync item is a button that opens Sync progress. */
    showSync: "Show sync progress",
    /** Accessible name for the status bar's left sync indicator when no percentage is shown. */
    showSyncState: "{state} — Show sync progress",
    /** Accessible name for the status bar's left sync indicator while syncing with a percentage. */
    showSyncPercent: "{state} {percent} — Show sync progress",
  },
  /** Sync progress (IOS-023): each SPV phase, the latest block, the peers. */
  sync: {
    /** Sync progress's list of the syncs the wallet waits on, above the network's phases. */
    items: {
      title: "Syncs",
      core: "Dash network",
      platform: "Platform",
      shielded: "Shielded",
      syncing: "Syncing…",
      /** Shielded's first scan; `percent` is formatted. */
      scan: "{percent} scanned",
      unlock: "Unlock to sync",
      unlockFully: "Unlock fully to sync",
      watchOnly: "Not available in a watch-only wallet",
      /** Platform or Shielded until the Dash network has synced far enough for them. */
      network: "Waiting for the Dash network",
      platformIncomplete: "Not synced yet. It tries again the next time you start DashPay Desktop.",
      /** The contacts' payment accounts, built one by one after Platform answered. */
      contacts: { one: "Setting up contacts ({count} left)", other: "Setting up contacts ({count} left)" },
      contactsPaused: { one: "{count} contact isn't set up yet. It tries again in a few minutes.", other: "{count} contacts aren't set up yet. It tries again in a few minutes." },
      /** Under Shielded and under Platform: a failed Shielded or Platform-address pass, or a DashPay start Platform left unanswered. Tried again by itself. */
      shieldedIncomplete: "Not synced yet. It tries again shortly.",
      unread: "Couldn't check this sync. It tries again shortly.",
    },
    phase: {
      headers: "Block headers",
      filterHeaders: "Filter headers",
      filters: "Block filters",
      masternodes: "Masternode list",
    },
    done: "Done",
    /** Under "Up to date" while the status bar holds it through a new block (the rows may read 99.9%). */
    processingBlock: "Processing the latest block…",
    /** A phone's first scan or a long catch-up: it stops while the app is away. */
    keepOpen: "Keep DashPay on the screen. Syncing stops when you leave the app.",
    waiting: "Waiting",
    /** `current` and `target` are block heights; `percent` is formatted. */
    progress: "{current} of {target} ({percent})",
    /** Block filters while the wallet's blocks are looked through: the block it is at. */
    scanAt: "{current} of {target}",
    /** Blocks read for this wallet since the sync started. */
    blocksRead: "Blocks read",
    /** Under the state after a minute of looking through past blocks. */
    scanLong: "Looking for this wallet's payments in past blocks. With many transactions this can take hours. Keep DashPay Desktop open: closing it can repeat some of this work.",
    /** The same on a phone, where the look stops while the app is away. */
    "scanLong@mobile": "Looking for this wallet's payments in past blocks. With many transactions this can take hours. Keep DashPay on the screen: syncing stops when you leave the app, and some of this work can repeat.",
    /** The scan began again further back. */
    scanWentBack: "Older blocks are being checked again, for example for payments from your contacts.",
    latestBlock: "Latest block",
    latestBlockValue: "{height} · {time}",
    chainlock: "Latest ChainLocked block",
    peers: "Connected peers",
    /** The check of the stored blocks (`status.checkingData`) hangs, before the sync begins. */
    checkStuck: "The check of the stored blocks has stopped moving. Close the app and open it again. If that doesn't help, restart this device.",
    stalled: { one: "No progress for {count} minute. Check your internet connection.", other: "No progress for {count} minutes. Check your internet connection." },
  },
} as const satisfies Tree;
