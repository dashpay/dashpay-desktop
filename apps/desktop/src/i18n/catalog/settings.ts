import type { Tree } from "../core";

export const settings = {
  tabs: {
    general: "General",
    currency: "Local currency",
    security: "Security",
    wallets: "Wallets",
    coinjoin: "CoinJoin",
    backups: "Backups",
    advanced: "Advanced",
    about: "About",
  },
  notSaved: "The settings could not be saved.",
  general: {
    display: "Display",
    retainFilters: "Keep downloaded block filters",
    "retainFilters@mobile": "Keep block filters",
    retainFiltersHint: "When you add an older wallet, DashPay reuses saved filters and downloads only the missing ones. A full mainnet cache takes about 1.3 GB and grows over time.",
    appearance: "Appearance",
    themeSystem: "System",
    themeLight: "Light",
    themeDark: "Dark",
    themeForced: {
      light: "Light until the next start.",
      dark: "Dark until the next start.",
    },
    unit: "Unit",
    decimals: "Decimal places",
    /** A phone's Settings ▸ Advanced card that holds Unit and Decimal places. */
    amounts: "Amounts",
    subtractFee: "Subtract fee from amount",
    language: "Language",
    languageSystem: "System default ({language})",
    /** A phone's Language row while it follows the system. */
    languageSystemShort: "System ({language})",
    /** A saved language this build does not ship; the app follows the system instead. */
    languageUnavailable: "{tag} (not available, using System default)",
    showMasternodes: "Show masternodes",
    masternodesAuto: "Auto",
    masternodesOn: "On",
    masternodesOff: "Off",
    governanceAskTitle: "Load governance data?",
    governanceAskText: "Also load proposals and votes from the network? Governance data is off for this network.",
    governanceTurnOn: "Turn on",
    /** Settings ▸ Advanced on a phone: proposals and votes loaded from the network (on by default there). */
    governanceData: "Governance data",
    resetCard: "Reset",
    resetOptions: "Reset options",
    reset: "Reset",
    resetTitle: "Confirm options reset",
    resetMessage: "Display settings go back to their defaults.",
    resetDone: "The options were reset.",
    wallet: "Wallet",
    spendUnconfirmedChange: "Spend unconfirmed funds",
    "spendUnconfirmedChange@mobile": "Spend unconfirmed change",
    dust: "Dust attack protection",
    dustOn: "Hide small received coins",
    dustThreshold: "Threshold (duffs)",
    "dustThreshold@mobile": "Threshold",
    /** A phone's dust threshold choice. */
    dustDuffs: "{amount} duffs",
    dustInvalid: "The dust threshold must be between 1 and 1,000,000 duffs.",
    network: "Network",
    dataDirectory: "Data directory",
    dataDirectoryCopy: "Copy data directory",
    unavailable: "Not available yet.",
  },
  currency: {
    title: "Local currency",
    off: "Off",
    switchLabel: "Show values",
    emptyList: "The list of currencies fills after the first update.",
    noMatch: "No currency matches the search.",
    search: "Search currencies",
    searchPlaceholder: "Search by name or code",
    list: "Currencies",
    /** A phone's row that opens the currency list. */
    row: "Currency",
    chosen: "{code}, {name}",
    /** A phone's currency list: the few most people pick, then every currency. */
    common: "Common",
    all: "All currencies",
  },
  privacy: {
    title: "Privacy",
    contactPictures: "Load contact pictures",
    usernameInRequests: "Username in requests",
  },
  updates: {
    title: "Updates",
    auto: "Check for updates automatically",
    /** The one outside contact the update check makes: named, as rates and Explore name theirs. */
    autoHint: "Checks GitHub daily.",
    /** In place of "Checks GitHub daily." while "Get release candidates" is on. */
    autoHintCandidates: "Checks GitHub every 6 hours.",
    candidates: "Get release candidates",
    check: "Check for updates",
    checking: "Checking for updates…",
    upToDate: "DashPay Desktop is up to date.",
    found: "DashPay Desktop {version} is available.",
    downloaded: "DashPay Desktop {version} is downloaded and ready to install.",
    notes: "Release notes",
    install: "Download and install",
    installAndRestart: "Install and restart",
    downloading: "Downloading DashPay Desktop {version}…",
    downloadingPercent: "Downloading DashPay Desktop {version}… {percent}%",
    installing: "Installing DashPay Desktop {version}…",
    installed: "DashPay Desktop {version} is installed. Restart DashPay Desktop to use it.",
    restart: "Restart now",
    restartRequiredTitle: "Restart DashPay Desktop",
    restartRequired: "The update couldn't be installed. Restart DashPay Desktop to keep using it; your wallet was saved.",
    foundToast: "DashPay Desktop {version} is available. See Settings ▸ About.",
    releasesPage: "Open the releases page",
    unavailable: {
      notInThisBuild: "This build doesn't update itself. Get new versions from the releases page.",
      flatpak: "This copy of DashPay Desktop was installed from a Flatpak bundle, which does not update itself. To update it, download the new bundle from the releases page and install it the way you installed this one, for example with “flatpak install --user”. Your wallets are kept.",
      packageManager: "This copy of DashPay Desktop was installed from a package. Install the new package from the releases page to update it.",
      notInstalled: "This copy can't update itself. Get new versions from the releases page.",
      moveToApplications: "DashPay Desktop is running from the disk image or a temporary location, so it cannot update itself. Move it to the Applications folder and open it from there.",
      noStableFeed: "This release candidate does not update itself to stable releases. Turn on Get release candidates to update it to newer release candidates, or install stable releases from the releases page.",
    },
    failed: {
      check: "Couldn't reach the update server. Check your connection and try again.",
      notPublished: "No update information has been published for the latest release yet. Try again later, or see the releases page.",
      download: "The update could not be downloaded. Try again.",
      signature: "The update did not pass its signature check, so nothing was installed.",
      install: "The update could not be installed. Try again, or open Release notes to download it from its release page.",
      state: "The update on offer changed. Check for updates again.",
      browser: "The browser could not be opened.",
    },
    busy: {
      startup: "DashPay Desktop is still starting. Try again in a moment.",
      payment: "A payment is being sent. Try again once it has gone.",
      mixing: "CoinJoin is mixing. Stop mixing first, then try again.",
      platform: "A DashPay action is still running. Try again once it's done.",
      unknown: "DashPay Desktop is busy. Try again when it has finished.",
    },
  },
  backups: {
    backUp: "Back up wallet…",
    "backUp@mobile": "Back up wallet",
    exportCore: "Export for Dash Core…",
    "exportCore@mobile": "Export for Dash Core",
    importFile: "Import a wallet file…",
    "importFile@mobile": "Import a wallet file",
    importKeys: "Import keys…",
    "importKeys@mobile": "Import keys",
    /** The phone's row for the number of automatic backups kept per wallet. */
    keep: "Backups to keep",
    keepOff: "Off",
    wallet: "Wallet",
    /** What Settings ▸ Backups ▸ Import reads. */
    /** Shows the automatic-backup folder in the system file manager. */
    showFolder: "Show Folder",
    /** A backup was written; `path` is its file. */
    backedUp: "The backup was written to {path}.",
    "backedUp@mobile": "The backup was saved. Keep the file safe: you need its passphrase to restore it.",
    /** A phone whose share sheet can't tell whether the backup was saved (Android; on an iPhone all but Save to Files), over `savedIt`. */
    backedUpUnsure: "Did you save the backup? The app can't tell. Keep the file safe: you need its passphrase to restore it.",
    /** The share sheet closed and sent the backup nowhere: the sheet offers it again. */
    backupNotSaved: "The backup wasn't saved outside the app. Try again and choose where to save it.",
    /** Under `backedUpUnsure`: the user says it was. */
    savedIt: "I saved it",
    /** Show Folder before any automatic backup made the folder. */
    noFolderYet: "No backups yet. The first automatic backup creates the folder.",
    /** The folder exists but no file manager opened it; its path is on the same card with a copy button. */
    showFolderFailed: "The backup folder couldn't be opened. Copy its path and open it in your file manager.",
    /** Import a wallet file: the system's open dialog fills the path. */
    browse: "Choose File…",
    cardBackupTitle: "Back up",
    cardExportTitle: "Dash Core",
    cardImportTitle: "Import",
    cardAutomaticTitle: "Automatic backups",
    /** On a phone: every backup in the app's own folder, a row each. */
    cardInAppTitle: "Backups in the app",
    /** Such a row: one the app made by itself, or one of "Back up wallet". `when`: a date and time. */
    listedAutomatic: "Automatic, {when}",
    listedYours: "Made by you, {when}",
    /** The sheet of one of them. */
    listedTitle: "Backup of {wallet}",
    /** `when`: a date and time. */
    listedMade: "Made {when} on {network}.",
    /** Why that sheet offers no Restore. */
    listedPresent: "This wallet is in the app, so there is nothing to restore.",
    /** The same sheet, of a removed wallet that has a newer backup. */
    listedOlder: "A newer backup of this wallet is in the list. This one lacks the notes, gift cards and swaps since then.",
    /** The same sheet, on a phone whose PIN or lock opens the wallets now. */
    listedOpensWith: "This backup opens only with a passphrase the wallet had before, never with the PIN. One made while it had a PIN can't be opened.",
    /** Restoring a backup after several wrong passphrases for it; unlocking the wallet has a count of its own. `wait`: a time, "6 minutes". */
    backupThrottled: "Too many wrong passphrases for this backup. Try it again in {wait}.",
    /** After a wallet without a phrase came back from a backup inside the app. */
    inAppOnly: "This wallet's backup is only inside the app and goes with it. Save a copy outside the app.",
    /** A backup inside the app that is gone since the list was read: a newer one took its place. */
    listedGone: "This backup is no longer in the app. Choose another one from the list.",
    /** A backup's wallet that was removed; its name is sealed in the file. `id`: the start of its id. */
    removedWallet: "Removed wallet {id}",
    /** Hands the backup to the share sheet: a copy outside the app. */
    saveCopy: "Save a copy",
    restoreListedTitle: "Restore from a backup",
    noWalletToBackUp: "No wallet on this network has keys to back up.",
    noWalletToExport: "No wallet on this network has keys to export.",
    keepForEachWallet: "Backups to keep for each wallet",
    keepNoneOff: "None (off)",
    folder: "Folder",
    file: "File",
    copyFolder: "Copy backup folder",
    copyBackupPath: "Copy backup path",
    copyExportPath: "Copy export path",
    noAutomaticYet: "No automatic backup yet.",
    /** A wallet this phone's PIN, biometric or lock protects, in the place of its backup files. */
    phraseOnly: "Your recovery phrase is this wallet's backup.",
    keysOnly: "Its backup is the file or keys you added it with. Keep them.",
    /** Under `keysOnly` on Settings ▸ Backups: that file or those keys are lost, and the wallet still opens. */
    keysLost: "If you no longer have them, make a dumpwallet file (Settings ▸ Advanced ▸ Export for Dash Core). DashPay can import that file. It has no password: anyone who gets it can take your Dash.",
    sheetTitle: "Back up {wallet}",
    exportSheetTitle: "Export {wallet} for Dash Core",
    done: "Done",
    writeBackup: "Write backup",
    importFileTitle: "Import a wallet file",
    filePathLabel: "The file's full path",
    enterFilePath: "Enter the file's full path.",
    enterBackupPassphrase: "Enter the backup passphrase.",
    /** For a Dash Core wallet.dat file. */
    enterWalletDatPassphrase: "Enter the wallet.dat passphrase.",
    continue: "Continue",
    confirmingFile: "Confirm in file dialog…",
    confirmInDialog: "Confirm this file in the file dialog to continue.",
    confirmCancelled: "No file was chosen. Confirm the file in the file dialog to continue.",
    chooseFileRequired: "Choose the file with Choose File… to continue.",
    walletNameOptional: "Wallet name (optional)",
    back: "Back",
    restore: "Restore",
    importAction: "Import",
    importKeysTitle: "Import keys",
    keyKindGroup: "Kind of key",
    hdSeedHexField: "HD seed (128 hex digits)",
    keyKinds: {
      hdSeed: "HD seed (hex)",
      descriptors: "listdescriptors true",
    },
    checking: "Checking…",
    fileFormat: "File format",
    formats: {
      dumpWallet: "dumpwallet file",
      descriptors: "importdescriptors JSON",
      walletDat: "wallet.dat",
    },
    exportAction: "Export",
    files: {
      backupPassphraseHint: "You need this passphrase to restore the backup.",
      backupUnlocked: "The backup is protected with your wallet passphrase.",
      psbtFile: "This is a partially signed transaction. Open it in Tools ▸ PSBT.",
      unknownFile: "DashPay Desktop does not recognise this file. It reads DashPay Desktop backups, dumpwallet files and wallet.dat files.",
      unknownNetwork: "a network this version does not know",
      emptyBackup: "This backup holds no wallet.",
      backupPassphrase: "Backup passphrase",
      walletDatPassphrase: "wallet.dat passphrase",
      summaryBackup: {
        one: "A DashPay Desktop backup of {count} wallet.",
        other: "A DashPay Desktop backup of {count} wallets.",
      },
      summaryDumpWallet: "A Dash Core dumpwallet file.",
      summaryWalletDatEncrypted: "An encrypted Dash Core wallet.dat.",
      /** A phone gets only a copy of the file: Dash Core's unwritten changes beside it, which stop a computer's import, can't be seen. */
      walletDatCopy: "Close Dash Core before you copy its wallet.dat. A copy made while it runs can miss the last changes.",
      summaryWalletDat: "A Dash Core wallet.dat.",
      summaryPsbt: "A partially signed transaction.",
      summaryUnknown: "An unknown file.",
      restored: {
        one: "The wallet was restored.",
        other: "{count} wallets were restored.",
      },
      imported: {
        one: "The wallet was imported with {count} label.",
        other: "The wallet was imported with {count} labels.",
      },
      keysNotImported: {
        one: "{count} key outside the HD wallet was not imported. Move its coins to this wallet from Dash Core.",
        other: "{count} keys outside the HD wallet were not imported. Move their coins to this wallet from Dash Core.",
      },
      labelsNotImported: {
        one: "{count} address-book label was not imported.",
        other: "{count} address-book labels were not imported.",
      },
      scriptsNotImported: {
        one: "{count} script, such as a multisig address, was not imported. Move its coins to this wallet from Dash Core.",
        other: "{count} scripts, such as multisig addresses, were not imported. Move their coins to this wallet from Dash Core.",
      },
      // Import summary. Amount from the source file, which may include immature mining rewards.
      p2pkAmount: "The saved file shows {amount} in unspent coins paid directly to a public key. These coins aren’t shown in this wallet. When they’re available in Dash Core, send them to an address from this wallet’s Receive screen.",
      p2pkUnknownAmount: "The saved file shows coins paid directly to a public key that this wallet doesn’t show. It doesn’t establish how much is unspent. In Dash Core, send any available coins to an address from this wallet’s Receive screen.",
      invalidSeedHex: "Enter a 64-byte HD seed (128 hexadecimal digits).",
      invalidXprv: "This is not an extended private key (tprv or xprv) of this network.",
      invalidDescriptors: "Paste the whole output of listdescriptors true.",
      exportedFile: "{keys} keys were written to {path}. Keep this file safe: it holds your private keys.",
      exportedShare: "{keys} keys were offered to the share sheet; the app keeps no copy. Keep any copy you made safe: it holds your private keys.",
      exportWarning: "This file holds your private keys. Anyone who gets it can take your Dash.",
      /** Where a wallet is exported to Dash Core, or comes from its file, phrase or keys. "Window ▸ Repair ▸ Rescan Chain" are
       * the names in Dash Core's own window: each language has Dash Core's own words for them, English where it has none. */
      alsoInCore:
        "If you use this wallet in Dash Core too, Dash Core can miss payments you make here. It can then show too much Dash, and a payment from it may never confirm. Before you pay from Dash Core, unlock the wallet there and choose Window ▸ Repair ▸ Rescan Chain.",
      /** In the place of `alsoInCore` for an export as a dumpwallet file, before and after it is written. The file
       * holds the recovery phrase and the seed too, but Dash Core reads only the listed keys: never say that the file
       * holds only these keys. */
      onlyTheseKeys:
        "From this file, Dash Core takes only the keys your wallet has now. It won't see Dash at addresses the wallet makes later. To use the wallet in both, export it in another format.",
      keepTitle: "Keep fewer automatic backups?",
      keepConfirm: { one: "Keep {count}", other: "Keep {count}" },
      keepCount: {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup in {dir} at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups in {dir} at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too.",
      },
      keepCountDefault: {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup in the backup folder at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups in the backup folder at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too.",
      },
      "keepCountDefault@mobile": {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup on this device at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups on this device at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too.",
      },
      keepCountShown: {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup in {dir} at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts {shown} of them; there can be more.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups in {dir} at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts {shown} of them; there can be more.",
      },
      keepCountShownNone: {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup in {dir} at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts none of them; there can be more.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups in {dir} at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts none of them; there can be more.",
      },
      keepCountDefaultShown: {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup in the backup folder at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts {shown} of them; there can be more.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups in the backup folder at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts {shown} of them; there can be more.",
      },
      "keepCountDefaultShown@mobile": {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup on this device at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts {shown} of them; there can be more.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups on this device at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts {shown} of them; there can be more.",
      },
      keepCountDefaultShownNone: {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup in the backup folder at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts none of them; there can be more.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups in the backup folder at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts none of them; there can be more.",
      },
      "keepCountDefaultShownNone@mobile": {
        one: "Keeping {count} for each wallet deletes all but each wallet's newest automatic backup on this device at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts none of them; there can be more.",
        other: "Keeping {count} for each wallet deletes all but each wallet's newest {count} automatic backups on this device at that wallet's next automatic backup. Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too. The list shown counts none of them; there can be more.",
      },
      warningMnemonicNotCoreCompatible: "Dash Core cannot rebuild this wallet from its recovery phrase. The exported keys still work, but keep this wallet's phrase for DashPay Desktop.",
      warningCoinJoinLegacy: "Dash Core before v20 does not scan the CoinJoin account: mixed coins may not show there.",
    },
    automaticFailed: {
      title: "The latest automatic backup failed",
      body: "Couldn't back up {wallet} automatically on {date}. Your funds are safe. Make a backup now with Back up wallet…, and check the backup folder has free space.",
      "body@mobile": "Couldn't back up {wallet} automatically on {date}. Your funds are safe. Make a backup now with Back up wallet…, and check this device has free storage.",
      toast: "An automatic backup failed. Open Settings ▸ Backups to see what to do.",
    },
  },
  dashpay: {
    title: "DashPay",
    joined: "Your DashPay account",
    notJoined: "Not joined",
    profile: "My profile",
    join: "Join DashPay",
  },
  coinjoin: {
    title: "CoinJoin",
    /** The card of the mixing numbers: rounds, target balance, sessions, inputs. */
    mixing: "Mixing",
    restore: "Restore",
  },
  wallets: {
    title: "Wallet",
    addWallet: "Add wallet",
    addWatchOnly: "Add watch-only wallet",
    showPhrase: "Show recovery phrase…",
    list: "Your wallets",
    loading: "Loading…",
    open: "Open",
    closed: "Closed",
    watchOnly: "Watch-only",
    openAtStart: "Open when DashPay Desktop starts",
    openWallet: "Open",
    closeWallet: "Close",
    rename: "Rename",
    phrase: "Recovery phrase",
    xpub: "Extended public key",
    remove: "Remove wallet",
    openAnotherFirst: "Open another wallet first.",
    openAnotherToClose: "Open another wallet first to close this one.",
    openAnotherToRemove: "Open another wallet first to remove this one.",
    openAnotherToCloseOrRemove: "Open another wallet first to close or remove this one.",
    noLoadStates: "Closed wallets are not shown: this engine does not list them yet.",
    nameRule: "A wallet name is 1 to 64 characters.",
    nameCharacters: "A wallet name can't contain control characters or text direction marks.",
    renameTitle: "Rename wallet",
    name: "Name",
    removeTitle: "Remove wallet",
    removeConfirm: "Remove wallet",
    removeQuestion:
      "Remove {name} from this computer? To restore it you'll need its recovery phrase (and BIP39 passphrase, if set) or a backup.",
    "removeQuestion@mobile": "Remove {name} from this device? To restore it you'll need its recovery phrase (and extra recovery word, if you added one) or a backup.",
    removeBackupQuestion:
      "Remove {name} from this computer? Only a backup made before removal, or the file or keys you added it with, can restore it.",
    "removeBackupQuestion@mobile": "Remove {name} from this device? Only a backup made before removal, or the file or keys you added it with, can restore it.",
    /** A wallet this phone's PIN, biometric or lock protects: no backup file of it opens anywhere else. */
    removePhraseOnlyQuestion: "Remove {name} from this device? Only its recovery phrase (and extra recovery word, if you added one) can bring it back.",
    /** As above, a wallet whose phrase does not hold all of it (Dash Core's) or that has none. */
    removeKeysOnlyQuestion: "Remove {name} from this device? Only the file or keys you added it with can bring all of it back.",
    /** As above, a closed wallet: whether it has a phrase is not known. */
    removeUnknownOnlyQuestion: "Remove {name} from this device? Only its recovery phrase, or the file or keys you added it with, can bring it back.",
    removeFundedPhraseOnly: "{name} holds {amount}. Only its recovery phrase (and extra recovery word, if you added one) can bring it back.",
    removeFundedKeysOnly: "{name} holds {amount}. Only the file or keys you added it with can bring all of it back.",
    removePhraseUnchecked: "You haven't backed up its recovery phrase yet.",
    removeWatchOnlyQuestion: "Remove the watch-only wallet {name} from this computer? You can add it again with its extended public key.",
    "removeWatchOnlyQuestion@mobile": "Remove the watch-only wallet {name} from this device? You can add it again with its extended public key.",
    removeTrezorQuestion: "Remove {name} from this computer? Its local history and settings will be deleted. You can add the account again with your Trezor.",
    /** In Remove wallet, for a Trezor account other than the first. {number} is its number; "Advanced options" is the section on the Connect your Trezor step. */
    removeTrezorAccount: "To add it again, choose account {number} under Advanced options.",
    /** In Remove wallet, for a Trezor account on a custom path. {path} is the path, such as m/44'/5'/0'/7. */
    removeTrezorPath: "Write down its derivation path first: {path}. Without the path, you can't add this account again or find its funds.",
    /** In place of the two above, when the app can't read which account it is. */
    removeTrezorUnread: "DashPay can't read this account's number or derivation path. Unless it's account 1, you need that to add the account again and find its funds.",
    removeFundedTrezor: "The {amount} in {name} will stay accessible with your Trezor.",
    /** Above the Remove question of an open wallet whose balance (Home's total) is above zero. */
    removeFunded: "{name} holds {amount}. Once it is removed, only its recovery phrase (and BIP39 passphrase, if you set one) or a backup can bring these funds back.",
    "removeFunded@mobile": "{name} holds {amount}. Only its recovery phrase (and extra recovery word, if you added one) or a backup can bring it back.",
    removeFundedBackup: "{name} holds {amount}. Once it is removed, only a wallet backup made beforehand, or the file or keys you added it with, can bring these funds back.",
    "removeFundedBackup@mobile": "{name} holds {amount}. Only a backup made before removal, or the file or keys you added it with, can bring it back.",
    removeFundedWatchOnly: "{name} watches {amount}. Removing it does not move these funds: their keys are not on this computer.",
    "removeFundedWatchOnly@mobile": "{name} watches {amount}. Removing it does not move these funds: their keys are not on this device.",
    removeKeepsBackups: "Its automatic backups stay on this computer.",
    "removeKeepsBackups@mobile": "Its backups stay in the app until you delete the app. They can restore it with the wallet's last passphrase, or one it had before. One made while it had a PIN may not open.",
    /** A wallet this phone's PIN, biometric or lock protects, with backup files an earlier version or an earlier passphrase left: no way back is offered. */
    removeKeepsEarlier: "Its earlier backups stay in the app until you delete the app. They open only with a passphrase it had before, never with the PIN. Those made while it had a PIN can't be opened.",
    /** Remove and Wipe, in place of the line on backups that stay, while their list is still read or could not be. */
    backupsMayStay: "Backup files may stay behind.",
    removed: "{name} was removed.",
    removeHeldTitle: "This wallet can't be removed yet",
    removeHeldInFlight: "A Shielded payment from this wallet is still going through, so nothing was removed. Try again once it's confirmed.",
    removeHeldCarriedOver:
      "An earlier Shielded payment from this wallet hasn't settled, so nothing was removed. You can keep using this wallet.",
    removeHeldKeysRemoved:
      "The keys were removed. The wallet stays listed until a Shielded payment from it settles. Try again later.",
    removeHeldOk: "OK",
    removeAwaitingTitle: "Wait before removing this wallet",
    removeAwaiting:
      "A payment from {name} isn't final yet. If you remove and restore it now, its balance may be wrong until that payment confirms. Wait, or remove it anyway.",
    removeAnyway: "Remove anyway",
    xpubTitle: "Extended public key",
    xpubHint: "Anyone with this key can see this wallet's payments.",
    xpubQr: "QR code of the extended public key of {name}",
    account: "Account",
    key: "Key",
    copyXpub: "Copy extended public key",
    watchOnlyTitle: "Add watch-only wallet",
    watchOnlyField: "Extended public key",
    watchOnlyName: "Name (optional)",
    watchOnlyAdd: "Add wallet",
    watchOnlyEmpty: "Paste an extended public key.",
    /** A watch-only wallet added with no name. */
    unnamed: "The wallet",
    watchOnlyAdded: "{name} was added as a watch-only wallet.",
  },
  identities: {
    title: "Identities",
    loading: "Loading identities…",
    readFailed: "Could not read this wallet's identities.",
    tryAgain: "Try again",
    none: "No identities",
    main: "Main",
    index: "Index {index}",
    setMain: "Set as main",
    keys: "Keys",
    refresh: "Refresh",
    refreshAll: "Refresh all",
    findMine: "Find my identities",
    lookUp: "Look up",
    unknown: "Unknown",
    updating: "Updating…",
    unverified: "Unverified",
    refreshed: { one: "Refreshed {count} identity", other: "Refreshed {count} identities" },
    refreshFailed: { one: "{count} identity could not be refreshed: {reason}", other: "{count} identities could not be refreshed: {reason}" },
    refreshedOne: "Identity refreshed",
    found: { one: "Found {count} new identity", other: "Found {count} new identities" },
    foundNone: "No new identities found",
    mainSet: "Main identity changed",
    detail: {
      title: "Identity",
      identity: "Identity ID",
      index: "Index",
      revision: "Revision",
      usernames: "Usernames",
      mainName: "Main name",
      setMainName: "Set as main name",
      notOwned: "This identity no longer owns that name.",
      keys: "Public keys",
      noKeys: "No public keys",
      loading: "Loading keys…",
      close: "Close",
    },
    table: { id: "ID", purpose: "Purpose", level: "Security level", type: "Type", status: "Status", bound: "Bound to" },
    status: { enabled: "Enabled", disabled: "Disabled", readOnly: "Read-only" },
    purpose: {
      authentication: "Authentication",
      encryption: "Encryption",
      decryption: "Decryption",
      transfer: "Transfer",
      system: "System",
      voting: "Voting",
      owner: "Owner",
    },
    level: { master: "Master", critical: "Critical", high: "High", medium: "Medium" },
    keyType: {
      ecdsaSecp256k1: "ECDSA secp256k1",
      bls12381: "BLS12-381",
      ecdsaHash160: "ECDSA Hash160",
      bip13ScriptHash: "BIP13 script hash",
      eddsaHash160: "EdDSA Hash160",
      ecdsaP384: "ECDSA P-384",
      postQuantum: "Post-quantum",
    },
    boundDashPay: "DashPay contact requests",
    find: {
      title: "Look up an identity",
      field: "Identity ID or username",
      submit: "Find",
      invalid: "Enter an identity ID or a username",
      searching: "Searching…",
      notFound: "No identity with this ID or username",
      byId: "Found by identity ID",
      byName: "Found by username {username}",
      noUsername: "No username",
      own: "This is one of your identities",
      balance: "Identity balance",
    },
    errors: {
      unavailable: "Dash Platform did not answer. Try again.",
      context: "Still syncing. Try again shortly.",
      trust: "This identity's data could not be verified against the network.",
      notFound: "This identity is not on Dash Platform.",
      timeout: "Dash Platform took too long to answer. Try again.",
      proof: "Dash Platform's answer could not be verified. Try again.",
      code: "Something went wrong ({code}).",
      unknown: "Something went wrong.",
    },
  },
  about: {
    title: "DashPay Desktop",
    version: "Version",
    copyVersion: "Copy the version",
    engine: "Engine",
    network: "Network",
    userAgent: "User agent",
    dataDir: "Data directory",
    copyDataDir: "Copy data directory",
    backups: "Backup folder",
    copyBackups: "Copy backup folder",
    more: "More",
    "more@mobile": "Support",
    support: {
      open: "Report a problem",
      title: "Report a problem",
      intro: "Includes app version, network and sync status. Never addresses, names, keys or balances.",
      /** A phone's problem report carries the app's log. */
      introLog: "Includes a log of what the app did. Amounts, addresses, names and keys are left out. It does show when the app was used.",
      /** Phones hand the report to the share sheet; a computer copies it. */
      share: "Share report",
      type: "Report type",
      issue: "Issue",
      feature: "Feature request",
      copy: "Copy report",
      email: "Open email",
      issues: "Open support issues",
      unavailable: "Unavailable",
    },
    /** The app's log files, which a computer keeps for reports. */
    logs: {
      open: "Open logs folder",
      hint: "Logs help find the cause of a problem. They can include your addresses, transaction IDs, usernames, folder names and network peers, never your recovery phrase or keys. Share them only with people you trust.",
      failed: "The logs folder couldn't be opened.",
      failedPath: "The logs folder couldn't be opened. Open it in your file manager: {path}",
      copyPath: "Copy logs folder",
    },
    /** Pages About opens in the browser. */
    links: {
      title: "Help and source",
      issues: "Report a problem",
      /** About's and More's link to the same public issues page, beside Report a problem, which composes the report. */
      issueTracker: "Issue tracker",
      issuesHint: "Reports are public. Never include your recovery phrase, passphrase or private keys, and never send them to anyone who asks.",
        /** A phone's Report a problem opens the share sheet; only the issues page is public. */
        "issuesHint@mobile": "You choose where the report goes. The support issues page is public. Never include your recovery phrase, passphrase or private keys, and never send them to anyone who asks.",
      sourceCode: "Source code",
      website: "Dash website",
      /** `{url}` follows as selectable text with a copy button. */
      failed: "The browser couldn't be opened. Copy the link instead: {url}",
    },
    license: {
      title: "License",
      /** A phone's row, and the page it opens. */
      open: "Licenses",
      text: `MIT License

Copyright (c) Dash Wallet Desktop contributors

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`,
      thirdParty: "DashPay Desktop is built on open-source software, including Dash Platform, rust-dashcore, Tauri, React and the Inter typeface, each under its own license.",
      /** Opens every bundled component's own license, and titles that sheet. */
      thirdPartyOpen: "Third-party licenses",
    },
  },
  security: {
    encryption: "Wallet encryption",
    "encryption@mobile": "Protection",
    /** A phone's one line on what protects the wallet. `method`: "Face ID", "fingerprint". */
    protectedBy: {
      device: "Protected by {method} and your phone's screen lock",
      "device@ios": "Protected by {method} and your iPhone passcode",
      screenLock: "Protected by your phone's screen lock",
      "screenLock@ios": "Protected by your iPhone passcode",
      passphrase: "Protected by your passphrase",
      nothing: "Not protected: anyone who can use this phone can spend",
    },
    /** A phone's app PIN (briefs/pin-unlock.md). */
    pin: {
      change: "Change PIN",
      set: "Set a PIN",
      usePassphrase: "Use a passphrase instead",
      next: "Next",
      setKeepsBackups: "Earlier backups still open with this passphrase.",
      changed: "PIN changed",
      isSet: "PIN set",
      passphraseSet: "Passphrase set",
      confirmEvery: "Confirm every payment",
      turnOnText: "Turn on: every payment asks you to confirm it.",
      /** The spending limit on a PIN wallet: payments up to it skip the prompt from the unlock until
       * the wallet locks or the user leaves the app; Face ID or fingerprint confirms any amount, so it
       * is no cap. */
      turnOffText: "Turn off: payments up to your limit won't ask until you lock or leave the app.",
      /** A switch under Privacy: the PIN pad's keys show no highlight while they are pressed. */
      hidePresses: "Hide PIN key presses",
      hidePressesNote: "PIN keys don't light up when you press them. A screen recording can still show the mouse pointer.",
      spendLimit: "Pay without confirming up to",
      spendLimitUnreadable: "This limit couldn't be read, so every payment asks you to confirm it. Set it again.",
    },
    status: "Status",
    encrypted: "Encrypted",
    notEncrypted: "Not encrypted",
    deviceProtected: "Protected by this phone's lock",
    addPassphrase: "Add a passphrase…",
    "addPassphrase@mobile": "Add a passphrase",
    addPassphraseTitle: "Add a passphrase",
    addPassphraseText: "From now on, the wallet asks for this passphrase instead of {method}.",
    passphraseAdded: "The wallet is now protected by your passphrase.",
    deviceUnlock: "Fingerprint or screen lock",
    deviceUnlockOn: "On: this phone's lock unlocks the wallet",
    encryptHint: "Anyone using this device can spend from this wallet.",
    encrypt: "Encrypt wallet…",
    "encrypt@mobile": "Encrypt wallet",
    change: "Change passphrase…",
    "change@mobile": "Change passphrase",
    showPhrase: "Show recovery phrase…",
    "showPhrase@mobile": "Show recovery phrase",
    backUpPhrase: "Back up your wallet",
    forgot: "Forgot passphrase?",
    /** Encrypting failed, and the first passphrase may be in force all the same. */
    encryptUnclear: "DashPay Desktop can't tell whether the wallet was encrypted. Keep the new passphrase. Close and reopen the app. If it asks for a passphrase, use the new one.",
    /** dash-qt `AskPassphraseDialog` after `encryptWallet`, then the lock that follows. */
    encryptedLocked: "Your wallet is encrypted and locked. Unlock it with the new passphrase.",
    /** `osKeyRetirementPending`: the passphrase is set, but deleting the data key from the OS
     * secret store (onboarding's "no passphrase" choice) has not finished. */
    oldKeyNotRemoved: "This wallet still opens without your passphrase. Unlock with your passphrase to finish protecting it.",
    /** dash-qt `AskPassphraseDialog` after `changePassphrase`. */
    passphraseChanged: "Wallet passphrase was successfully changed.",
    sameAsOld: "The new passphrase is the same as the current one.",
    unlocking: "Unlocking",
    "unlocking@mobile": "Unlock and auto-lock",
    /** A phone's biometric unlock switch (its name is the lock screen's, lock.biometric). */
    biometric: {
      needsEncryption: "Encrypt the wallet with a passphrase first.",
      confirm: "Enter your passphrase to turn this on.",
      turnOn: "Turn on",
      failed: "Biometric unlock didn't change. Try again.",
      /** After a passphrase change on a phone: the change turned biometric unlock off. `{method}` is "Unlock with Face ID" or similar. */
      off: "{method} is off.",
    },
    quickUnlock: "Quick unlock",
    quickUnlockUnavailable: "Not available on this computer. Set up Touch ID on a supported Mac or Windows Hello on a supported PC.",
    deviceUse: "Use {provider}",
    deviceSend: "Send with {provider}",
    deviceEnable: "Turn on {provider}",
    deviceHint: "Unlock this wallet and approve payments up to the spending limit below. You’ll still need your passphrase at least every 7 days.",
    deviceSetup: "Enter your wallet passphrase, then confirm with {provider}. Changing your passphrase turns off quick unlock.",
    helloSetup: "Windows Hello can use your PIN, face or fingerprint. Setup checks TPM support and may ask you to confirm several times.",
    helloUnsupported: "Windows Hello can’t verify a hardware key on this PC. Quick unlock requires TPM attestation. Use your wallet passphrase instead.",
    helloRetry: "Windows Hello couldn’t verify the TPM. Try again later or use your wallet passphrase.",
    legacyDevice: "This older setup can’t unlock your wallet. Turn off quick unlock, then set it up again on a supported device.",
    deviceFailed: "Quick unlock didn’t finish. Try again or use your wallet passphrase.",
    deviceStale: "Enter your wallet passphrase to use quick unlock again.",
    deviceSetupFailed: "Couldn’t set up quick unlock. Check your device settings and try again.",
    deviceDisabled: "Quick unlock is off.",
    autoLock: "Lock automatically after",
    "autoLock@mobile": "Auto-lock",
    never: "Never",
    /** A phone's Auto-Lock choice: as soon as the app leaves the screen. */
    immediately: "Immediately",
    /** `amount` is `count` as written, ungrouped. */
    seconds: { one: "{amount} second", other: "{amount} seconds" },
    minutes: { one: "{amount} minute", other: "{amount} minutes" },
    hours: { one: "{amount} hour", other: "{amount} hours" },
    lockedAutomatically: "Locked automatically.",
    lockedMixingContinues: "Locked automatically. Mixing continues.",
    privacy: "Privacy",
    autohideBalance: "Hide balances at start",
    payments: "Payments",
    requireAuthentication: "Ask for authentication for every payment",
    /** A device-protected wallet's: `method` is "Face ID", "fingerprint", "passcode". */
    requireDevice: "Confirm every payment with {method}",
    turnOnDeviceText: "Turn on: every payment asks for {method}.",
    turnOnText: "Turn on: confirm every payment.",
    turnOffText: "Turn off: payments up to the spending limit won't ask again for 5 minutes after you unlock with your passphrase.",
    "turnOffText@mobile": "Turn off: payments up to the spending limit won't ask again until you lock or leave the app.",
    /** The spending limit's ⓘ sheet (a phone's limit sheet): what the limit is checked against, how long
     * it lasts, and what 0 means. */
    limitInfo: "Payments up to this amount in total don't ask you to confirm for 5 minutes after you unlock. 0 asks every time.",
    "limitInfo@mobile": "Payments up to this amount in total don't ask you to confirm until you lock or leave the app. 0 asks every time.",
    turnOn: "Turn on",
    turnOff: "Turn off",
    spendLimit: "Spending limit",
    /** A spending limit: `amount` is a number and `unit` is the network's unit name. */
    amountWithUnit: "{amount} {unit}",
    /** The engine reports the sealed spending limit as unreadable (issue 173, item 10). MG's words. */
    spendLimitUnreadable: "Your spending limit couldn't be read, so every payment asks for your passphrase. Set it again.",
    spendLimitSetAgain: "Set limit again…",
    spendLimitChange: "Change the limit from {from} to {to}?",
    encryptFirst: "Encrypt the wallet first.",
    encryptTitle: "Encrypt wallet",
    encrypting: "Encrypting…",
    encryptSubmit: "Encrypt wallet",
    changeTitle: "Change passphrase",
    current: "Current passphrase",
    new: "New passphrase",
    repeat: "Repeat the new passphrase",
    changeSubmit: "Change passphrase",
    changeKeepsFiles: "Backups you saved yourself still open with the old passphrase.",
    wipeCard: "Delete wallet data",
    wipe: "Wipe wallet…",
    "wipe@mobile": "Wipe wallet",
    /** IOS-009 "Delete All Wallets?". */
    wipeTitle: "Delete all wallet data?",
    wipeMessage:
      "Every wallet on this network is removed from this computer: its keys, its recovery phrase, its history and its settings. Your coins stay on the network. A wallet that spends comes back from its recovery phrase, from a backup you kept, or from the file or keys you added it with; a watch-only wallet comes back with its extended public key. A governance proposal you paid for is kept, so it comes back when you add its wallet again.",
    "wipeMessage@mobile": "Every wallet on this network is removed from this device, with its keys and its recovery phrase. Your coins stay on the network: only the recovery phrase, a backup, or the file or keys you added a wallet with, brings them back.",
    /** Every wallet here opens with this phone's PIN, biometric or lock: the backup files left in the app can't be opened from outside it. */
    wipePhraseOnlyMessage: "Every wallet on this network is removed from this device, with its keys and its recovery phrase. Your coins stay on the network: only the recovery phrase brings them back.",
    /** As above, where a wallet holds keys no phrase brings back. */
    wipeKeysOnlyMessage: "Every wallet on this network is removed from this device, with its keys and its recovery phrase. Your coins stay on the network: only the recovery phrase, or the file or keys you added a wallet with, brings them back.",
    /** Under either, when there are backup files an earlier version or an earlier passphrase left. */
    wipeKeepsEarlier: "The earlier backups in the app stay on this device. They open only with a passphrase the wallet had before, never with the PIN. Those made while it had a PIN can't be opened. Before you give this device away, delete the app: that deletes them too.",
    wipedPhraseOnly: "The wallets and the vault were deleted.",
    /** Above a list of wallets, each with its account number or derivation path. */
    wipeTrezorPaths: "Write these down first. You need them to add your Trezor wallets again:",
    /** In that list, in place of a wallet's account number or path. */
    wipeTrezorUnread: "Can't be read",
    /** iOS's sentence, which the user types exactly, in the app's language. */
    wipeAcceptPhrase: "I accept that I will lose my coins if I no longer possess the recovery phrase",
    wipeType: "Type: {sentence}",
    acceptPhraseMismatch: "Type the sentence exactly as shown.",
    continue: "Continue",
    deleteEverything: "Delete everything",
    deleting: "Deleting…",
    tryAgain: "Try again",
    wiped: "The wallets and the vault were deleted. Backups and exports were kept.",
    "wiped@mobile": "The wallets and the vault were deleted.",
    /** Backups and exports are files the user chose to keep: the wipe leaves them (D27). */
    wipeKeeps:
      "Backups and exports in {dir} are not deleted. An export for Dash Core holds private keys in plain text: delete it yourself if you no longer need it.",
    /** A phone shows no folder: its backups live inside the app. */
    "wipeKeeps@mobile": "The backups in the app stay on this device. They can restore only the wallets they were made of, each with its last passphrase, or one it had before. One made while the wallet had a PIN may not open. Before you give this device away, delete the app: that deletes them too.",
    /** `replacedVaultCopies`: a recovery with a recovery phrase kept the vault it replaced, and
     * deleting the vault keeps those copies. Shown only when there is one. */
    wipeKeepsCopies: {
      one: "An earlier copy of the vault, left by a reset with a recovery phrase, stays on this computer. The vault's old passphrase protects its keys.",
      other: "{count} earlier copies of the vault, left by resets with a recovery phrase, stay on this computer. The vault's old passphrases protect their keys.",
    },
    "wipeKeepsCopies@mobile": {
      one: "An earlier copy of your wallet data, kept by a restore or a start over, is deleted too.",
      other: "{count} earlier copies of your wallet data, kept by a restore or a start over, are deleted too.",
    },
    /** The folder, while its path is not known yet. */
    backupFolder: "the backup folder",
    "backupFolder@mobile": "the app's backups",
    wipeNoList: "The list of every wallet could not be read: {reason} Nothing was deleted.",
    /** The wallets are gone but not all of the vault (D33, D45). */
    vaultKept:
      "Every wallet was removed, but the vault could not be fully deleted: {reason} Try again. If you close this instead, part of it may stay on this computer, and a wallet you add next may be kept under the old passphrase.",
    "vaultKept@mobile": "Every wallet was removed, but the vault could not be fully deleted: {reason} Try again. If you close this instead, part of it may stay on this device, and a wallet you add next may be kept under the old passphrase.",
    vaultKeptNoReason:
      "Every wallet was removed, but the vault could not be fully deleted. Try again. If you close this instead, part of it may stay on this computer, and a wallet you add next may be kept under the old passphrase.",
    "vaultKeptNoReason@mobile": "Every wallet was removed, but the vault could not be fully deleted. Try again. If you close this instead, part of it may stay on this device, and a wallet you add next may be kept under the old passphrase.",
    wipeStoppedNone: "{name} could not be removed: {reason} Nothing was deleted.",
    wipeStopped: {
      one: "{name} could not be removed: {reason} The wallet before it was removed; the others and the vault were kept.",
      other: "{name} could not be removed: {reason} The {count} wallets before it were removed; the others and the vault were kept.",
    },
  },
  experimental: {
    title: "Experimental features",
    hint: "Override feature defaults for this network. Changes apply to this network only.",
    mainnetWarning: "Features that are off by default on mainnet have known funds or privacy risks, or have not completed a mainnet funds review.",
    mainnetActiveWarning: "Experimental mainnet overrides are active. Restore defaults when you finish testing.",
    walletConnectMainnetWarning: "WalletConnect is enabled on mainnet. Turn it off when you finish testing.",
    confirmTitle: "Enable {feature} on mainnet?",
    confirmAction: "Enable on mainnet",
    defaultOn: "Default: on",
    defaultOff: "Default: off",
    overridden: "Overridden",
    restoreDefaults: "Restore defaults",
    disabledInSettings: "Disabled in Settings for this network.",
    disabledShort: "Disabled in Settings",
    notes: {
      coinjoinConversions: "Privacy risk: a coordinator can link mixed inputs.",
      identityToPlatformAddresses: "Known defect (issue 1068): nonce race after an unconfirmed App Connect approval.",
    },
    risks: {
      default: "This feature is experimental and has not completed a mainnet funds review. Real Dash on mainnet may be at risk.",
      protxSending: "Not yet cleared for mainnet (issue 438): ProRegTx and ProUpRegTx sends lock and spend masternode collateral (1,000+ DASH) and have not completed mainnet safety checks.",
      sharedMasternodeSends: "Not yet cleared for mainnet (issue 438): shared masternode sends lock collateral across participants and have not completed mainnet safety checks.",
      coinjoinConversions: "Known privacy risk: CoinJoin promotion checks denomination cover from counts rather than foreign prevout values, so a coordinator can link your mixed inputs on mainnet.",
      identityToPlatformAddresses: "Known defect (issue 1068): after an unconfirmed App Connect approval, an identity transfer can reuse its nonce and be falsely reported as landed.",
      platformRegistration: "Not yet reviewed for mainnet: funding DashPay registration from Platform balance has not completed a mainnet funds review.",
      platformContactPayment: "Not yet reviewed for mainnet: paying contacts from Platform balance has not completed a mainnet funds review.",
      shieldedRemainderRecover: "Not yet reviewed for mainnet: recovering remaining funds from refused Shielded transfers has not completed a mainnet funds review.",
      ctxRequestPay: "Not yet reviewed for mainnet: CTX payment requests have not completed a mainnet funds review.",
      walletConnect: "Experimental on mainnet: WalletConnect opens another path for App Connect approvals, which can interact with open issue 1068 and has not completed a mainnet funds review.",
    },
    features: {
      protxSending: "Masternode registration and key-change sends",
      sharedMasternodeSends: "Shared masternode transactions",
      coinjoinConversions: "CoinJoin denomination conversions",
      platformAddressSends: "Platform address transfers",
      identityToPlatformAddresses: "Identity balance to Platform addresses",
      platformRegistration: "DashPay registration from Platform balance",
      shieldedRegistration: "DashPay registration from Shielded balance",
      platformContactPayment: "Contact payments from Platform balance",
      shieldedRemainderRecover: "Shielded remainder recovery",
      shieldedSpends: "Shielded pool spends",
      ctxRequestPay: "CTX payment requests",
    },
  },
} as const satisfies Tree;
