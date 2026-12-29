import type { Tree } from "../core";

export const lock = {
  title: "Unlock wallet",
  prompt: "Enter your passphrase to unlock your wallet.",
  passphrase: "Passphrase",
  mixingOnly: "For mixing only",
  mixingContinues: "Mixing continues while locked.",
  unlock: "Unlock",
  unlocking: "Unlocking…",
  showPassphrase: "Show passphrase",
  hidePassphrase: "Hide passphrase",
  /** The lock screen's biometric unlock, named as the OS names it. */
  biometric: {
    faceId: "Unlock with Face ID",
    touchId: "Unlock with Touch ID",
    face: "Unlock with face",
    fingerprint: "Unlock with fingerprint",
    generic: "Unlock with biometrics",
    /** What the OS prompt says it is for. */
    reason: "Unlock your Dash wallet",
  },
  /** The phone's biometric as a label (a switch's title), as the OS names it. */
  methodTitle: {
    faceId: "Face ID",
    touchId: "Touch ID",
    face: "Face unlock",
    fingerprint: "Fingerprint",
    biometrics: "Fingerprint or face",
  },
  /** The phone's unlock method inside a sentence, as the OS names it. */
  method: {
    faceId: "Face ID",
    touchId: "Touch ID",
    face: "face unlock",
    fingerprint: "your fingerprint",
    biometrics: "your fingerprint or face",
    passcode: "your passcode",
    screenLock: "your screen lock",
  },
  forgot: "Forgot passphrase?",
  quickReceive: {
    button: "Quick receive",
    title: "Quick receive",
    addressLabel: "Dash receive address",
    loadingQr: "Loading receive QR",
    address: "Address",
    copyAddress: "Copy address",
    loadingAddress: "Loading receive address…",
    failed: "Could not load the receive address.",
    done: "Done",
  },
  /** Scan a payment QR code while locked; only the payment request is kept until the unlock. */
  scanPay: {
    button: "Scan to pay",
    ready: "Payment ready. Unlock to review it.",
    discard: "Discard payment",
    notPayment: "That QR code isn’t a payment request.",
  },
  disabled: "Too many incorrect attempts. Restore the wallet with your recovery phrase to set a new passphrase.",
  attemptsRemaining: { one: "{count} attempt remaining", other: "{count} attempts remaining" },
  wrongPassphrase: "Wrong passphrase.",
  passphraseRequired: "Enter your wallet passphrase.",
  tryAgainIn: "Too many attempts. Try again in {wait}.",
  /** A phone's app PIN (briefs/pin-unlock.md): titles and the pad, almost no sentences. */
  pin: {
    enter: "Enter PIN",
    set: "Set a PIN",
    confirm: "Confirm PIN",
    current: "Current PIN",
    new: "New PIN",
    /** Set PIN's two entries differ. */
    mismatch: "Doesn't match",
    /** A wait after wrong PINs: shown and said the same, ticking. */
    wait: "Try again in {wait}",
    /** The same with the tries left: `left` is "6 tries left". */
    waitAnd: "{wait} · {left}",
    /** A wait of an hour or more, as a person reads it. */
    waitHours: "{hours} h {minutes} min",
    /** The tries left before the PIN goes, beside a wait: one short line. */
    triesLeft: { one: "{count} try left", other: "{count} tries left" },
    /** The last few: what the last one does (the PIN goes, docs/design/MOBILE-UNLOCK.md). One line. */
    lastTries: { one: "Last try, then you need your phrase", other: "{count} tries, then you need your phrase" },
    forgot: "Forgot PIN?",
    /** Where a new PIN is typed, quiet links under the pad: its other length ("6" or "4"), a passphrase. */
    useDigits: "Use a {digits}-digit PIN",
    usePassphrase: "Use a passphrase",
    /** After the phone dropped the PIN's key: its Face ID or fingerprint sets a new one. */
    setNew: "Set a new PIN",
    /** Under that title in the open wallet: the phone dropped the old one's key, and nobody wrote down the phrase. */
    lost: "This wallet won't open again without one, so set it now and write down your recovery phrase.",
    /** The same where no recovery phrase brings the wallet back. */
    lostKeysOnly: "This wallet won't open again without one. Keep the file or keys you added it with.",
    /** In the same sheet, after a sentence on a new PIN or on the phrase to write down, and over the words of that phrase wherever they show: the phrase alone doesn't bring back all of this wallet. */
    keepKeys: "Keep the file or keys you added this wallet with, too.",
    /** The same once no phrase is left to write down. */
    lostBackedUp: "Without one, this phone can't open the wallet again after it locks.",
    /** In that sheet while the new PIN is being set: the answer waits for a sync under way. */
    setting: "Setting the new PIN. This can take a few minutes on a poor connection.",
    /** In the open wallet's new-PIN sheet, in place of its sentence. Never sends the user out of the app: the wallet could lock meanwhile, and nothing opens it then. */
    unsaved: "The new PIN wasn't saved. Stay in the app and try again. Once the wallet locks, it won't open without one.",
    /** The same, in that sheet too, while its recovery phrase can still be written down there. */
    unsavedPhrase: "The new PIN wasn't saved. Stay in the app and try again, or write down your recovery phrase before the wallet locks.",
    /** Then, in place of any prompt for the old PIN: its button is `setNew`. */
    lostFirst: "The phone lost this wallet's key. Set a new PIN first.",
    /** The biometric offer right after the PIN is set: `method` is "Face ID", "Touch ID"… */
    useBiometric: "Use {method}?",
    /** Under "Use Face ID?": the question names it, the button does not again. */
    useBiometricYes: "Turn on",
    notNow: "Not now",
  },
  /** A device-protected wallet (docs/design/MOBILE-UNLOCK.md): the phone's lock opens it. */
  device: {
    screen: "Use your fingerprint, face or screen lock to unlock your wallet.",
    unlock: "Unlock with fingerprint or screen lock",
    confirm: "Confirm with fingerprint or screen lock",
    confirmHint: "This wallet is protected by this phone's lock.",
    keyLost: "Restore this wallet with its recovery phrase to open it again.",
    unsupported: "This phone can't unlock this wallet right now. Restore it with your recovery phrase.",
    restore: "Restore with recovery phrase",
    /** A phone's lock screen over a wallet its biometric or passcode opens. */
    welcome: "Welcome back",
    screenWith: "Use {method} to open your wallet.",
    unlockWith: "Unlock with {method}",
    confirmWith: "Confirm with {method}",
    sendWith: "Send with {method}",
    /** Where a passphrase wallet shows its field: the phone's prompt confirms instead. */
    confirmNote: "You'll confirm with {method}.",
    usePassphrase: "Use passphrase instead",
    /** The system prompt's own text (Android BiometricPrompt, iOS LocalAuthentication). */
    system: {
      unlockTitle: "Unlock DashPay",
      unlockText: "Use your fingerprint, face or screen lock",
      confirmTitle: "Confirm it's you",
      confirmText: "Use your fingerprint, face or screen lock to continue",
      createTitle: "Protect your wallet",
      createText: "Use your fingerprint, face or screen lock to protect this wallet on this phone",
      addPassphraseText: "Confirm it's you to set a passphrase",
      biometricText: "Use your fingerprint or face to unlock the wallet.",
      enrollTitle: "Turn on biometric unlock",
      enrollText: "Confirm with your fingerprint or face. Your passphrase is not stored.",
      usePassphrase: "Use passphrase",
      /** A PIN wallet's biometric: confirming a payment or another grant, its enrolment, and the
       * button back to the pad. */
      biometricConfirmText: "Use your fingerprint or face to continue",
      pinEnrollText: "Confirm with your fingerprint or face.",
      usePin: "Use PIN",
      /** The biometric-only texts above on a phone with one sensor, as the OS names it. */
      faceId: {
        biometricText: "Use Face ID to unlock the wallet.",
        enrollText: "Confirm with Face ID. Your passphrase is not stored.",
        biometricConfirmText: "Use Face ID to continue",
        pinEnrollText: "Confirm with Face ID.",
      },
      touchId: {
        biometricText: "Use Touch ID to unlock the wallet.",
        enrollText: "Confirm with Touch ID. Your passphrase is not stored.",
        biometricConfirmText: "Use Touch ID to continue",
        pinEnrollText: "Confirm with Touch ID.",
      },
      face: {
        biometricText: "Use your face to unlock the wallet.",
        enrollText: "Confirm with your face. Your passphrase is not stored.",
        biometricConfirmText: "Use your face to continue",
        pinEnrollText: "Confirm with your face.",
      },
      fingerprint: {
        biometricText: "Use your fingerprint to unlock the wallet.",
        enrollText: "Confirm with your fingerprint. Your passphrase is not stored.",
        biometricConfirmText: "Use your fingerprint to continue",
        pinEnrollText: "Confirm with your fingerprint.",
      },
    },
  },
  minutes: { one: "{count} minute", other: "{count} minutes" },
  hours: { one: "{count} hour", other: "{count} hours" },
  report: {
    stopping: { one: "Stopping {count} running action…", other: "Stopping {count} running actions…" },
    allEnded: "Every action the lock stopped has ended.",
    signedBeforeLock: "Lock stops new signatures; a transaction already signed may still be sent",
    beyondReach: "The app cannot check all of these actions, so some may still be sent.",
    checkFailed: "Could not check whether any of these actions may still be sent.",
    checking: "Checking whether any of these actions may still be sent…",
    atLockTime: "At the time of the lock",
    flowLine: "{flow}: {outcome}",
    moreActions: { one: "{count} more action", other: "{count} more actions" },
    moreSteps: { one: "{count} more step", other: "{count} more steps" },
    moreWallets: { one: "{count} more wallet", other: "{count} more wallets" },
    notListed: "{items} not listed here.",
  },
  outcome: {
    cancelled: "Cancelled",
    maybeSent: "May have been sent",
    willBeSent: "Will be sent",
    sent: "Sent",
  },
  flow: {
    registration: "Username registration",
    topUp: "Identity balance top-up",
    withdraw: "Identity balance withdrawal",
    nameRegistration: "Name registration",
    profileEdit: "Profile update",
    contactRequest: "Contact request",
    accept: "Accepting a request",
    acceptAndPay: "Accept and send",
    privateDetails: "Private contact details",
    enableDashPayKeys: "Enabling DashPay keys",
    contactPayment: "Contact payment",
    voting: "Voting",
    masternodeRegistration: "Masternode registration",
    keyChange: "Key change",
    sharedMasternode: "Shared masternode",
    dissolution: "Dissolution",
    proposal: "Proposal fee",
    masternodeWithdraw: "Platform withdrawal",
    platformAddressMove: "Move to Dash wallet",
    platformAddressSend: "Payment from Platform",
    platformAddressFund: "Add from Dash wallet",
    shield: "Shielding",
    shieldedSpend: "Shielded payment",
    shieldDrain: "Moving mixed coins to Shielded",
    contactPayFromBalance: "Contact payment",
    marketplaceTrade: "Username marketplace trade",
    tokenTransfer: "Token transfer",
    appConnect: "App sign-in",
    appDisconnect: "Disconnecting an app",
    appSign: "Signing a transition",
  },
} as const satisfies Tree;
