import type { Tree } from "../core";

export const onboarding = {
  back: "Back",
  continue: "Continue",
  done: "Done",
  loading: "Loading…",
  advanced: "Advanced options",
  welcome: {
    title: "Welcome to DashPay Desktop",
    addTitle: "Add a wallet",
    restoreOnly: "Restore your wallet with its recovery phrase.",
    restoreOnlyAdd: "For now, you can add a wallet only from its recovery phrase.",
    /** As `restoreOnly`, where a Trezor can be connected (a computer). "Use a hardware wallet" is the button below (`hardware.start`); "Advanced options" is a section on the step it opens. */
    restoreOnlyHardware: "Reconnect your hardware wallet or restore your wallet with its recovery phrase. Never enter hardware wallet recovery words here. If your Trezor funds weren't in account 1, choose Use a hardware wallet, then the same account number or path under Advanced options.",
    restoreOnlyAddHardware: "For now, reconnect your hardware wallet or add a wallet from its recovery phrase. Never enter hardware wallet recovery words here. If your Trezor funds weren't in account 1, choose Use a hardware wallet, then the same account number or path under Advanced options.",
    create: "Create a new wallet",
    restore: "Restore from recovery phrase",
    "restore@mobile": "I already have a wallet",
    restoreFile: "Restore from a file",
    "restoreFile@mobile": "Restore from a backup file",
    words24: "Create a 24-word recovery phrase",
  },
  /** A phone's step indicator in the create and restore flows. */
  progress: "Step {step} of {count}",
  hardware: {
    name: "Trezor",
    start: "Use a hardware wallet",
    title: "Connect your Trezor",
    intro: "Close Trezor Suite and plug in your Model One or Model T by USB.",
    connect: "Connect",
    waiting: "Check your Trezor…",
    checkTitle: "Confirm on your Trezor",
    check: "Approve only if both addresses match.",
    local: "This passphrase protects DashPay on this computer. Do not use your Trezor PIN or hidden wallet passphrase.",
    recovery: "You can add this account again with your Trezor. Never enter its recovery words on this computer.",
    noPassphrase: "Anyone with access to your computer account can see your balance and history. Spending still requires your Trezor.",
    readyTitle: "Your Trezor is ready",
    ready: "You can view your balance and history anytime. Connect your Trezor when you want to send Dash.",
    accounts: {
      /** Read by screen readers for the two buttons below: which account of the Trezor to add. */
      choose: "Trezor account",
      /** A button of that pair: pick an ordinary Dash account by its number. */
      byNumber: "Dash account",
      /** The other button: type a derivation path. */
      byPath: "Custom path",
      /** Label of the field under "Dash account". */
      number: "Account number",
      /** Under that field. {max} is the highest account number, 101. */
      numberHint: "The number Trezor Suite shows, from 1 to {max}. Each account you add is its own wallet.",
      /** The error for a number the field does not take. {max} is 101. */
      numberProblem: "Enter an account number from 1 to {max}.",
      /** Label of the field under "Custom path". */
      path: "Derivation path",
      /** Under that field. /0 and /1 are the ends of a path. "Safety checks" and "Prompt" are Trezor Suite's own setting and value. */
      pathHint: "DashPay receives at /0 and sends change to /1 under this path. For a path outside the Dash accounts, set safety checks to Prompt in Trezor Suite. Your Trezor then warns you each time. Write the path down: your recovery words alone don't show where these funds are.",
      /** A Trezor wallet's account in a list: {number} is its number in Trezor Suite. */
      named: "Account {number}",
    },
    verify: "Verify on Trezor",
    verified: "Address verified on Trezor",
    sign: "Sign on Trezor",
    errors: {
      missing: "No Trezor found. Connect a Model One or Model T by USB and try again.",
      multiple: "Disconnect the other Trezors and try again with just one device.",
      busy: "Finish the current request on your Trezor, then try again.",
      usb: "Close other wallet apps and check USB permissions, then reconnect the Trezor.",
      transport: "The Trezor disconnected or timed out. Reconnect it and try again.",
      firmware: "DashPay couldn't verify the firmware information. Check your device in Trezor Suite before continuing.",
      model: "Dash requires a Trezor Model One or Model T. Trezor Safe models don't support Dash.",
      version: "This firmware version isn't supported. DashPay supports Model One 1.12.1–1.15.x and Model T 2.9–2.13.x. Do not downgrade.",
      universal: "Dash requires universal firmware. Check the firmware type in Trezor Suite.",
      backup: "This Trezor's recovery words aren't backed up yet. Finish the backup on the device with Trezor Suite, then try again.",
      safety: "Set this Trezor's safety checks to strict in Trezor Suite, then try again.",
      notReady: "Finish setup or recovery in Trezor Suite, then close it and reconnect your Trezor.",
      pinTimeout: "The 15-minute session ended while your Trezor was checking the PIN. If the delay is longer, unlock it in Trezor Suite first, then close Suite.",
      wrongPin: "Wrong PIN. Your Trezor waits longer after each wrong PIN and erases itself after too many. Check the grid on your Trezor, then try again.",
      passphraseMismatch: "The two hidden wallet passphrases didn't match. Try again.",
      invalidInput: "Your Trezor can't use this entry. A PIN has 1 to 50 digits, and a hidden wallet passphrase is at most 50 bytes.",
      refused: "The Trezor declined this request. Check the device and its support for Dash.",
      cancelled: "Trezor request cancelled.",
      protocol: "DashPay could not verify the Trezor response. Check your device and reconnect it.",
      mismatch: "This account does not match. Check the device and hidden wallet you selected.",
      pairingExpired: "Pairing expired. Reconnect your Trezor and confirm the account again.",
      /** After connecting a Trezor whose account DashPay already has, as a Trezor wallet or a watch-only one. */
      alreadyAdded: "This account is already in DashPay. If it's a watch-only wallet, remove it in Settings, then add it from your Trezor.",
      /** Under "Derivation path". A step is one part of the path between slashes. */
      invalidPath: "Enter a path of 1 to 6 steps, such as m/44'/5'/0'.",
      /** "Safety checks" and "Prompt" are Trezor Suite's own setting and value. */
      forbiddenPath: "Your Trezor's strict safety checks don't allow this path. Set them to Prompt in Trezor Suite, close Suite, then try again.",
      unsupported: "Use a Dash account on a Model One or Model T. Sign only standard Core payments or plain ASCII messages up to 1,024 characters.",
    },
    prompt: {
      pinTitle: "Enter your Trezor PIN",
      pinText: "Click each PIN position using the numbers on your Trezor.",
      pinEntered: { one: "{count} digit entered", other: "{count} digits entered" },
      pinNone: "No digits entered",
      cell: "Row {row}, column {column}",
      backspace: "Delete last digit",
      pinSubmit: "Confirm PIN",
      recovery: "Never enter your recovery words on this computer.",
      passphraseTitle: "Open a wallet on your Trezor",
      passphraseText: "For a hidden wallet, use the same passphrase you paired with DashPay.",
      pairText: "Each passphrase opens a different hidden wallet.",
      trust: "Only enter a passphrase here if your Model One asks and you trust this computer.",
      standard: "Use standard wallet",
      field: "Hidden wallet passphrase",
      repeat: "Enter it again",
      hint: "Up to 50 bytes. Spaces and capital letters count.",
      submit: "Open hidden wallet",
      problems: {
        empty: "Enter the hidden wallet passphrase, or use the standard wallet.",
        tooLong: "This passphrase is longer than 50 bytes. Trezor can't use it.",
        nul: "This passphrase contains a character Trezor can't use.",
        mismatch: "The passphrases don't match. Enter them again.",
      },
    },
  },
  unlock: {
    title: "Unlock wallet",
    text: "Enter your wallet passphrase to add a wallet.",
    submit: "Unlock",
  },
  restore: {
    title: "Restore a wallet",
    /** The restore step's closed options: they hold the extra recovery word, which a wallet made with
     * one needs (left out, the restore opens another, empty wallet with no error). */
    advanced: "Advanced options: BIP39 passphrase",
    "advanced@mobile": "Advanced options: extra recovery word",
  },
  /** Restore from a file: a DashPay Desktop backup, or a Dash Core wallet.dat or dumpwallet file. */
  file: {
    title: "Restore from a file",
    text: "Choose a DashPay Desktop backup (.dwbackup), or a Dash Core wallet.dat or dumpwallet file.",
    path: "File",
    choose: "Choose File…",
    /** Over the backups the app made by itself, on a phone with no wallet. */
    listed: "Backups on this device",
    /** Their list could not be read; "Try again" is under it. */
    listedUnread: "The backups on this device couldn't be read.",
    pathHelp: "Or type the file's full path.",
    inspect: "Continue",
    confirming: "Confirm in file dialog…",
    confirmInDialog: "Confirm this file in the file dialog to continue.",
    inspecting: "Reading the file…",
    kind: {
      dwBackup: { one: "A DashPay Desktop backup of {count} wallet.", other: "A DashPay Desktop backup of {count} wallets." },
      dumpWallet: "A Dash Core dumpwallet file.",
      walletDat: "A Dash Core wallet.dat.",
      walletDatEncrypted: "An encrypted Dash Core wallet.dat.",
      psbt: "A partially signed transaction, not a wallet.",
      unknown: "DashPay Desktop can't read this file as a wallet.",
    },
    backupPassphrase: "Backup passphrase",
    backupPassphraseHelp: "The passphrase the backup was made with: the old wallet's passphrase, or the backup passphrase you chose.",
    "backupPassphraseHelp@mobile": "The wallet's last passphrase, the one it had when the backup was made, or the backup passphrase you chose.",
    walletDatPassphrase: "wallet.dat passphrase",
    name: "Wallet name (optional)",
    restore: "Restore",
    otherFile: "Choose another file",
    passphraseMissing: "Enter the file's passphrase.",
    /** `network`: the file's network, as the engine names it (mainnet, testnet). */
    otherNetwork: "This file is for {network}, not for the network this window uses.",
    "otherNetwork@mobile": "This file is for {network}, not for the network the app is using.",
    unknownNetwork: "This file is for a network this version of DashPay Desktop doesn't know.",
    emptyBackup: "This backup holds no wallet.",
    psbtRefusal: "Open a partially signed transaction in Tools ▸ PSBT once a wallet is set up.",
    unknownRefusal: "DashPay Desktop reads DashPay Desktop backups, Dash Core wallet.dat files and dumpwallet files.",
    /** On Done, after a Dash Core import that left keys out (QT-107). */
    keysSkipped: {
      one: "1 key outside the HD wallet was not imported. Move its coins to this wallet from Dash Core.",
      other: "{count} keys outside the HD wallet were not imported. Move their coins to this wallet from Dash Core.",
    },
    scriptsSkipped: {
      one: "1 script, such as a multisig address, was not imported. Move its coins to this wallet from Dash Core.",
      other: "{count} scripts, such as multisig addresses, were not imported. Move their coins to this wallet from Dash Core.",
    },
  },
  working: {
    title: "Adding the wallet",
    text: "Adding the wallet…",
  },
  failed: {
    title: "Could not add the wallet",
  },
  ready: {
    title: "Your wallet is ready",
    restored: "Your transactions can take a while to appear.",
    /** A backup that held several wallets. */
    restoredMany: "{count} wallets were restored. Their transactions can take a while to appear.",
    created: "Keep your recovery phrase safe. It is the only way to restore this wallet.",
    /** Created with a BIP39 passphrase: the phrase alone restores a different, empty wallet. */
    createdWithBip39: "Keep your recovery phrase and your BIP39 passphrase safe. You need both to restore this wallet.",
    "createdWithBip39@mobile": "Keep your recovery phrase and your extra recovery word safe. You need both to restore this wallet.",
    listFailed: "The wallet was saved, but the list of wallets could not be read.",
    retry: "Try again",
    open: "Open wallet",
  },
  /** Creating or restoring on a phone (docs/design/MOBILE-UNLOCK.md). */
  device: {
    title: "Protect your wallet",
    text: "Unlock this wallet with your fingerprint, face or this phone's screen lock. Nobody can open it without them.",
    use: "Use this phone's lock",
    orPassphrase: "Or choose a passphrase instead. You will type it every time you unlock.",
    noLock: "This phone has no screen lock, so protect the wallet with a passphrase.",
    /** The phone's own lock, named as the OS names it ("Face ID", "passcode"). */
    useWith: "Protect with {method}",
    usePassphrase: "Use a passphrase instead",
    unsupported: "This phone can't protect the wallet with its lock. Choose a passphrase.",
  },
  /** A phone's app PIN (briefs/pin-unlock.md). */
  pin: {
    usePin: "Use a PIN instead",
  },
  passphrase: {
    title: "Choose a passphrase",
    text: "You'll use it to unlock the wallet and to send Dash.",
    noPassphrase: "Without a passphrase, anyone who can use your account on this computer can spend your Dash.",
    "noPassphrase@mobile": "Without a passphrase, anyone who can use this device can spend your Dash.",
    skip: "Continue without a passphrase",
    empty: "Enter a passphrase.",
    mismatch: "The supplied passphrases do not match.",
    tooLong: "The passphrase is longer than 1024 characters.",
    strength: {
      weak: "Weak",
      fair: "Fair",
      good: "Good",
      strong: "Strong",
    },
  },
  backup: {
    title: "Back up your wallet",
    /** The one reason, under the title: the recovery phrase is irreversibly at stake. */
    why: "Your recovery phrase is the only way back into this wallet.",
    now: "Back up now",
  },
  showPhrase: {
    title: "Your recovery phrase",
    writtenDown: "I have saved my recovery phrase somewhere safe",
    "writtenDown@mobile": "I've saved my phrase somewhere safe",
  },
  createPassphrase: {
    title: "Advanced: add a passphrase",
    "title@mobile": "Advanced: add an extra word",
    text: "Only if you know you need one. It is not the passphrase that unlocks the wallet.",
    "text@mobile": "Only if you know you need one.",
    warning: "If you lose this passphrase, you lose your funds: your recovery phrase alone won't restore this wallet.",
    "warning@mobile": "If you lose this extra word, you lose your funds. Your recovery phrase alone won't restore this wallet.",
    acknowledgement: "I understand that I need this passphrase and my recovery phrase to restore this wallet",
    "acknowledgement@mobile": "I understand that I need this extra word and my recovery phrase to restore this wallet",
    acknowledge: "Confirm that you understand the warning.",
    spaces: "The passphrase can't start or end with a space.",
    submit: "Add passphrase",
    "submit@mobile": "Add extra word",
    added: "This wallet will be created with the passphrase you entered.",
    "added@mobile": "This wallet will be created with the extra word you entered.",
    remove: "Remove passphrase",
    "remove@mobile": "Remove extra word",
    unsaved: "Add the passphrase, or clear both passphrase fields, to continue.",
    "unsaved@mobile": "Add the extra word, or clear both fields, to continue.",
  },
  verify: {
    title: "Verify your recovery phrase",
    "title@mobile": "Verify your phrase",
    text: "Choose the words in the order of their numbers.",
    word: "Word {number}",
    words: "Words",
    mistake: "Wrong word. Try again.",
  },
  /** Before a restore, an import or a reset of the chain data whose download is large, over mobile data or another
   * connection that may charge for it. */
  download: {
    title: "Wait for Wi-Fi?",
    text: "This may download up to {size}. Your connection may charge for data.",
    /** After `text`, where the blocks are looked through again for wallets that are in the app (a rescan, a reset):
     * whichever button is chosen, their ordinary Dash balance can't be spent before the download is through. */
    holds: "You can't send from your Dash balance until it's done.",
    now: "Download now",
    wait: "Wait for Wi-Fi",
    /** The choice could not be stored, so the restore, import or reset did not begin. */
    notKept: "Your choice couldn't be saved, so nothing was done. Try again.",
  },
  options: {
    custom: "Advanced options (customized)",
    bip39Hint: "Only if the wallet was created with one. It is not your wallet passphrase.",
    "bip39Hint@mobile": "Only if the wallet was created with one.",
    coreCompat: "Dash Core compatible (a recovery phrase from Dash Core)",
    "coreCompat@mobile": "Dash Core phrase",
    /** A phone asks it beside the recovery phrase to restore; `firstUsedUnknown`, the default, scans everything, `firstUsedClear` goes back to it. */
    firstUsed: "When did you first use this wallet?",
    firstUsedUnknown: "I don't know",
    firstUsedHint: "A date is faster, but Dash received before it won't show in your balance. You can change the date in Tools ▸ Repair.",
    firstUsedClear: "Clear",
    /** On a phone in Advanced options, the first choice under "Look for payments" once `firstUsed` holds a date. {date} is that day in the user's format, such as "Mar 15, 2024". */
    fromDate: "From {date}",
    scanFrom: "Scan the blockchain from",
    "scanFrom@mobile": "Look for payments",
    genesis: "The beginning (slowest, finds every transaction)",
    "genesis@mobile": "From the beginning",
    date: "The date the wallet was created",
    dateLabel: "Wallet creation date",
    height: "A block height",
    "height@mobile": "From a block height",
    heightLabel: "Block height",
    startsAt: "The scan starts at block {height}.",
    startsAtFirst: "The scan starts at the first block.",
    finish: "Restore wallet",
    birthDateInFuture: "The wallet creation date cannot be in the future.",
    birthDateMissing: "Enter a valid wallet creation date, or choose The beginning.",
    "birthDateMissing@mobile": "Pick the wallet's date, or look from the beginning.",
    /** Before the date field is touched: nothing is wrong yet. */
    datePick: "Choose the date the wallet was created.",
    firstBlockSlow: "This can take a long time. If this recovery phrase belongs to a watch-only wallet already in DashPay Desktop, sending from that wallet is unavailable until the scan finishes.",
  },
  phrase: {
    wordCount: "Recovery phrases have 12, 15, 18, 21 or 24 words.",
    coreOnly:
      "A word is probably wrong. This recovery phrase fails the standard check and passes only Dash Core's older, weaker one. Compare every word with your written copy.",
    coreConfirm: "This recovery phrase came from Dash Core (dash-qt). Restore it with Dash Core compatibility.",
    /** Under the phrase, where the eye is: the one word not in the list, as typed. */
    unknownWord: "“{word}” isn't in the word list.",
    unknownCount: { one: "{count} word isn't in the word list.", other: "{count} words aren't in the word list." },
  },
  forgot: {
    title: "Reset passphrase",
    /** A phone whose build makes PIN wallets resets to a new PIN. */
    titlePin: "Reset PIN",
    resetPin: "Your PIN was reset.",
    resettingPin: "Resetting the PIN. This can take a few minutes on a poor connection.",
    prompt: "Enter the recovery phrase of one of your wallets.",
    reset: "Your passphrase was reset.",
    consequences: { one: "Only the wallet whose recovery phrase you enter keeps its keys. {names} will be watch-only until you import its recovery phrase again.", other: "Only the wallet whose recovery phrase you enter keeps its keys. {names} will be watch-only until you import their recovery phrases again." },
    keepsOldVault: { one: "Its keys stay in the old vault on this computer, locked as before.", other: "Their keys stay in the old vault on this computer, locked as before." },
    "keepsOldVault@mobile": { one: "Its keys stay in the old vault on this device, locked as before.", other: "Their keys stay in the old vault on this device, locked as before." },
    /** After a reset of the only wallet. */
    oldVaultStays: "The old vault stays on this device, locked as before.",
    walletsWithoutSecrets: "These wallets are watch-only until you import their recovery phrases again: {names}.",
    /** A wallet the locked window has no name for, by its id's first digits. */
    unnamedWallet: "Wallet {id}",
    resetting: "Resetting the passphrase. This can take a few minutes on a poor connection.",
    unavailable: "There's no wallet here to recover.",
    "unavailable@mobile": "There's no wallet here to recover. To set a new PIN, delete the app and its data, install it again and add your wallet. This removes every wallet, masternode key, backup and gift card in the app.",
    whichWallet: "Which wallet's recovery phrase do you have?",
    submit: "Reset passphrase",
  },
  /** A phone that lost a wallet's key, and no recovery phrase at hand: an empty vault takes the old one's place. */
  startOver: {
    title: "Start over",
    /** The lock screen's second way, under "Restore with recovery phrase". */
    open: "No recovery phrase?",
    lead: "This phone lost the key to your wallet. You can go on with a new PIN and add your wallet again.",
    safe: "Your Dash isn't lost. You still see your balance and can receive.",
    keys: "To pay again, see your gift cards and swaps, or finish transfers under way, you need the wallet's file, keys or recovery phrase. Without one of them, nobody can move the Dash.",
    /** In the place of `keys` where `backupHere` or `backupUnknown` follows. */
    keysOrBackup: "To pay again, see your gift cards and swaps, or finish transfers under way, you need the wallet's file, keys or recovery phrase, or an earlier backup. Without one of them, nobody can move the Dash.",
    /** A backup file in the app's own storage, from before the wallet had a PIN. */
    backupHere: "There is an earlier backup in the app. A passphrase the wallet had before may open it. One made while the wallet had a PIN can't be opened.",
    backupUnknown: "The backups in the app can't be read right now, so the app can't tell whether an earlier one is there.",
    gone: "These don't come back: masternode keys you added by hand, unused invitation links, and who your Shielded payments went to, with their messages.",
    kept: "The old wallet data stays on this phone until you wipe the wallet.",
    lockFirst: "Set a screen lock in your phone's settings first.",
    /** The phone's lock can't be asked, perhaps only for now. */
    notNow: "This phone's lock can't be checked right now. Close this and try again later.",
    working: "Starting over. This can take a few minutes on a poor connection.",
    done: "Your new PIN is set. Add your wallet's file or recovery phrase to pay again. Single keys go in under Settings ▸ Backups.",
    /** Under `done`, where `backupHere` or `backupUnknown` was said. */
    doneBackup: "Look for an earlier backup under Settings ▸ Backups. A passphrase the wallet had before may open it.",
    later: "Later",
    add: "Add wallet",
    /** The four texts of the sheet where the app can't start over: a phrase was backed up, or the phone can't be asked. */
    needs: "This phone lost the key to your wallet. The file or keys you added it with bring it back, or a backup file you saved earlier.",
    /** Under `needs`, in the place of `backupHere`: the app can't be opened here, so the backup can't be reached yet. */
    backupByHand: "There is an earlier backup in the app. Once the app is open again, a passphrase the wallet had before may open it. One made while the wallet had a PIN can't be opened. Deleting the app deletes the backup.",
    /** The way that deletes nothing comes first. */
    byPhrase: "Do you have the recovery phrase of another wallet on this network? Restore with that one, then add the file or keys under Settings ▸ Backups. You delete nothing that way.",
    how: "If you have no recovery phrase at all, but the file or keys outside DashPay, delete the app and install it again. For a file, choose Restore from a backup file on the Welcome screen, on a phone under Advanced options. For keys, create a wallet first, then choose Settings ▸ Backups ▸ Import keys.",
    removes: "Deleting the app removes everything in it, on Mainnet and Testnet: wallets, masternode keys, backups, gift cards and unfinished swaps. Don't delete it unless you can bring back every wallet in it.",
  },
  recovery: {
    title: "Recovery phrase",
    warning: "Keep these words secret.",
    writeDown: "Write these words down, in order, and keep them safe. Anyone with them can take your Dash.",
    noPhrase: "No wallet on this network has a recovery phrase in DashPay Desktop.",
    checking: "Checking…",
    whichWallet: "Which wallet's recovery phrase do you want to see?",
    show: "Show recovery phrase",
    backedUp: "Backed up",
    /** In the recovery phrase's sheet, after its word check: the words were right, but that could not be saved. */
    unsaved: "Your recovery phrase counts as backed up, but that couldn't be saved. You may be asked to back it up again later.",
    bip39: "This wallet also uses a BIP39 passphrase. You need it with the recovery phrase to restore the wallet.",
    "bip39@mobile": "This wallet also needs your extra word. You need it with your recovery phrase to restore the wallet.",
  },
  preRelease: {
    title: "DashPay Desktop is an early release",
    body: "No third-party security audit has been done. Use small amounts only.",
    dismiss: "I understand",
  },
  error: {
    generic: "Something went wrong.",
    withCode: "Something went wrong ({code}).",
    walletOpening: "A wallet is still opening. Try again once it opens.",
  },
  /** The renderer's own text for a failure, by its code: the engine's `message` is never shown. */
  failure: {
    invalid_mnemonic: "The recovery phrase is not valid. Check every word.",
    wallet_already_exists: "This wallet has already been added.",
    network_not_open: "The wallet is not open.",
    wallet_not_found: "This wallet is not open.",
    shielded_spend_unresolved: "DashPay Desktop doesn't know yet whether a Shielded payment from this wallet went through, so closing the wallet now would lose track of it. This usually clears on its own once the payment is confirmed. You can still quit DashPay Desktop.",
    last_startup_wallet: "At least one wallet opens at start.",
    restore_only: "Nothing was added. Until the first sync finishes, reconnect your hardware wallet or restore a software wallet from its recovery phrase.",
    invalid_xpub: "This is not an extended public key (tpub or xpub) of this network.",
    not_implemented: "DashPay Desktop cannot do this yet.",
    io: "The file could not be read or written.",
    storage: "DashPay Desktop could not read or write its data folder. Check that the disk has free space, then try again or restart DashPay Desktop.",
    "storage@mobile": "DashPay Desktop could not read or write its data. Check that this device has free storage, then try again or restart DashPay Desktop.",
    vault: {
      wallet_secret_exists: "This wallet's keys are already in the wallet.",
      locked: "Unlock the wallet and try again.",
      mixing_only: "Unlock the wallet fully and try again.",
      passphrase_rejected: "The wallet rejected this passphrase. Choose another one.",
      os_store_unavailable: "This computer has no secret store to keep an unencrypted wallet's key. Choose a passphrase instead.",
      "os_store_unavailable@mobile": "This device has no secret store to keep an unencrypted wallet's key. Choose a passphrase instead.",
      recovery_mismatch: "This recovery phrase does not belong to the selected wallet.",
      no_secret: "This wallet has no recovery phrase.",
      no_vault: "This network has no wallet yet.",
      already_exists: "This network already has a wallet vault.",
      already_encrypted: "The wallet is already encrypted.",
      not_encrypted: "The wallet is not encrypted.",
      not_empty: "The wallet vault still holds a wallet's keys.",
      credential_required: "Enter your wallet passphrase.",
      quick_unlock_limit_exceeded: "This payment exceeds your quick unlock spending limit. Enter your wallet passphrase.",
      grant_invalid: "The authorization expired. Try again.",
      passphrase_stale: "Enter your passphrase. Biometric unlock asks for it at least once a week.",
      quick_unlock_unavailable: "Biometric unlock was turned off on this phone. Enter your passphrase, then turn it on again in Security.",
      throttled: "Too many wrong passphrases. Wait, then try again.",
      /** A change of the passphrase, or between a PIN, the phone's lock and a passphrase, may or may not be in force. */
      change_unclear: "DashPay Desktop can't tell whether this change was saved. Keep both the old and the new passphrase. Close and reopen the app. If it doesn't accept one, use the other.",
      "change_unclear@mobile": "DashPay Desktop can't tell whether this change was saved. Keep both the old and the new PIN or passphrase. Close and reopen the app. If it doesn't accept one, use the other.",
    },
    backup: {
      already_exists: "A wallet in this backup is already in DashPay Desktop.",
      corrupt: "This file is not a DashPay Desktop backup, or it is damaged.",
      destination_unwritable: "The backup could not be written there: a file with that name exists, or the folder is read-only.",
      "destination_unwritable@mobile": "The backup could not be saved there. Choose another place to save it.",
      network_mismatch: "This backup is of another network.",
      passphrase_required: "Enter the passphrase that protects the backup.",
      unsupported_version: "This backup was made by a newer DashPay Desktop.",
      vault_locked: "Unlock the wallet and try again.",
      wrong_passphrase: "The passphrase does not open this backup.",
      "wrong_passphrase@mobile": "This passphrase doesn't open the backup. Try the wallet's last passphrase, or the one it had when the backup was made. If it only ever had a PIN, this backup can't be opened.",
    },
    /** The phone's lock (docs/design/MOBILE-UNLOCK.md). */
    app: {
      device_unlock_unavailable: "Set a screen lock in the phone's settings, or choose a passphrase.",
      device_unlock_cancelled: "Cancelled. Nothing changed.",
      device_unlock_locked_out: "Too many attempts. Wait, then try again, or unlock another way.",
      device_unlock_key_lost: "Restore this wallet with its recovery phrase to open it again.",
      device_unlock_timeout: "The unlock prompt timed out. Try again.",
      device_unlock_failed: "Couldn't unlock. Try again.",
      /** Also after a device key the vault refused was set aside: a damaged vault file asks for a passphrase nobody chose. */
      device_unlock_not_protected: "Enter your passphrase instead. If this wallet never had one, restore it with its recovery phrase.",
      device_protected_backup: "Your recovery phrase is this wallet's backup. To make backup files, add a passphrase in Security.",
      device_unlock_unsupported: "This phone can't protect the wallet with its lock. Choose a passphrase.",
      device_unlock_required: "This wallet unlocks with the phone's lock.",
      device_unlock_restart: "Close and reopen the app to finish.",
      device_unlock_recovery_unfinished: "Finish restoring this wallet. Start recovery from the lock screen and enter your recovery phrase again.",
      /** The app PIN (docs/design/MOBILE-UNLOCK.md "App PIN (contract)"): the pad says most of it. */
      pin_wrong: "Wrong PIN",
      pin_wait: "Too many attempts. Wait, then try again.",
      pin_destroyed: "Restore this wallet with its recovery phrase.",
      /** The phone dropped the PIN's key for good (a security change): not a wrong PIN. */
      pin_invalidated: "This phone's security changed, so the PIN no longer opens this wallet.",
      /** Adding a wallet after the phone dropped the key: the open wallet comes first. */
      new_pin_needed: "Set a new PIN in Security first, then add the wallet.",
      /** Its write failed, and only the open app still has the key: never say to close it. */
      new_pin_unsaved: "The new PIN wasn't saved. Set it again in Security before the wallet locks.",
      restore_needed: "This phone can no longer open your wallet once it locks. Restore it with its recovery phrase first.",
      pin_biometric_changed: "Enter your PIN.",
      pin_biometric_unavailable: "Enter your PIN.",
      pin_required: "Enter your PIN.",
      pin_not_protected: "This wallet has no PIN.",
      pin_rejected: "A PIN is 6 or 4 digits.",
      pin_unavailable: "A PIN isn't available here yet. Use a passphrase.",
    },
    compat: {
      corrupt: "The file is damaged or incomplete. Keep it. If you have the original, close Dash Core, then copy the original again.",
      destination_unwritable: "The file could not be written there: a file with that name exists, or the folder is read-only.",
      "destination_unwritable@mobile": "The file could not be saved there. Choose another place to save it.",
      file_unreadable: "The file could not be read. Check the path.",
      "file_unreadable@mobile": "The file could not be read.",
      invalid_key_material: "The key material is not valid.",
      network_mismatch: "The keys in this file are of another network.",
      not_flushed: "Dash Core had not finished writing this wallet.dat. Close Dash Core, or open it and close it again. Then choose the file again or make a new copy.",
      no_hd_chain: "This file has no HD wallet, and DashPay Desktop imports only HD wallets. Open the wallet in Dash Core, then send its funds to an address from Receive in DashPay Desktop.",
      /** A descriptor wallet has no private keys, so it cannot be imported or spent here. */
      no_private_keys: "This wallet has no private keys to import.",
      /** A valid Dash Core HD form this wallet cannot restore from its seed-only store. */
      unsupported_hd_material: "DashPay Desktop cannot restore this kind of HD wallet. Create a new wallet here, or open one you have, then send the funds from Dash Core to an address from Receive.",
      "unsupported_hd_material@mobile": "DashPay cannot restore this kind of HD wallet. Create a new wallet here, or open one you have, then send the funds from Dash Core to an address from Receive.",
      passphrase_required: "This wallet.dat is encrypted: enter its passphrase.",
      unsupported_format: "DashPay Desktop cannot read this kind of file.",
      watch_only: "A watch-only wallet has no keys to export.",
      too_many_plain_keys: "This wallet.dat has more standalone keys than DashPay Desktop can check. Open it in Dash Core, then send its funds to an address from Receive in DashPay Desktop.",
      wallet_too_large: "This wallet uses more than 100,000 addresses in a row, more than DashPay Desktop imports. Open it in Dash Core, then send its funds to an address from Receive in DashPay Desktop.",
      extra_hd_account: "This wallet uses an HD account other than the first one, and DashPay Desktop imports only the first. Open it in Dash Core, then send its funds to an address from Receive in DashPay Desktop.",
      wrong_passphrase: "The passphrase does not open this wallet.dat.",
    },
  },
  /** A balance's sheet and Home's line for transfers a restore found funded on Core and not yet added on Platform. */
  unfinished: {
    running: "Finishing…",
    /** Transfers the wallet's own check with the network didn't settle; `checkAgain` is the line's button. */
    uncheckedLine: {
      one: "{count} transfer couldn't be checked",
      other: "{count} transfers couldn't be checked",
    },
    finish: "Finish",
    finishAll: "Finish all",
    checkAgain: "Check again",
    details: "Details",
    retry: "Retry",
    dismiss: "Dismiss",
    /** A transfer to Shielded Platform refused after a penalty, with a value left that can be moved. */
    recover: "Recover",
    /** Home's line for what is left on refused transfers to Shielded. */
    leftOne: "{amount} left on a refused transfer",
    leftSeveral: "{count} refused transfers have {total} left",
    recoverConfirm: {
      title: "Recover leftover value",
      body: "Move the {amount} left on this transfer to your Platform balance? Platform's fee comes out of this amount.",
      confirm: "Recover",
      cancel: "Cancel",
    },
    sheet: {
      pendingTitle: "Pending transfers",
      close: "Close",
      kind: {
        shielded: "Shielded",
        platformAddress: "Add from Dash wallet",
      },
      state: {
        ready: "Ready",
        checking: "Checking",
        reportedUsed: "Checking",
        confirming: "Waiting for the network to confirm",
        notActive: "Not active on this network yet",
        unsupported: "Can't be finished in this version",
        tooSmall: "Too small to finish: worth less than the Platform fee",
        recoverable: "Can be recovered",
      },
      /** The sheet's lines for transfers to Shielded that Platform refused (never the finish lines above). */
      introRecover: "Platform refused these transfers to Shielded after charging a penalty. Recover moves what's left of each to your Platform balance, minus Platform's fee.",
      introRecoverOff: "Platform refused these transfers to Shielded after charging a penalty. What's left is still yours.",
      footerRecover: "Recovering pays only Platform's fee, taken from what's left.",
      /** A refused transfer's row: what is left, then its full value for context. */
      rowLeft: "{left} left of {amount}",
      recoverTooSmall: "The {amount} left on this transfer is less than Platform's fee for moving it, so it can't be recovered.",
      recoverBelowFee: "The value left on this transfer is too small to recover.",
      recoverFinished: "This transfer was already recovered or used up.",
      recoverFailed: "DashPay Desktop couldn't recover this value. It's still listed here, and you can try again.",
      /** A recover that may have gone through: not a refusal. */
      recoverChecking: "DashPay Desktop can't tell yet whether the recovery went through. Trying again is safe: the same amount can't be recovered twice.",
      recoverOff: "This version can recover what's left of a refused transfer on test networks only.",
      /** The "Can be recovered" chip on mainnet. */
      testNetworksOnly: "Test networks only",
      done: {
        appliedPlatformAddress: "Added to your Platform address",
        appliedShielded: "Added to Shielded",
        /** "Check again" names the row's `checkAgain` button: keep the two the same. */
        checking: "This transfer may already be finished. Choose Check again to confirm it. If its amount wasn't added yet, Check again tries to add it. If it still shows Checking, try again later.",
        proofWaiting: "Waiting for the network to confirm",
        reportedUsed: "The network says this was already added. There's nothing left to finish.",
      },
    },
  },
} as const satisfies Tree;
