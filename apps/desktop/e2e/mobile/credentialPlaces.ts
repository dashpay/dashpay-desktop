// Every place in the app that asks for the wallet's PIN, passphrase or the phone's lock, by file
// (src/components/credentialPlaces.test.ts holds this list to the code). While the phone has lost the open
// wallet's key and a new PIN is due (docs/design/MOBILE-UNLOCK.md), each leads to that new PIN:
// new-pin-places.spec.ts opens them on both kinds of wallet, by the names in the arrays.

/** The walk's names, or why the state cannot be met there. */
type Reached = readonly string[] | string;
interface Places {
  /** Each prompt or PIN pad drawn, by its test id as the code writes it. */
  asks?: Record<string, Reached>;
  /** What else handles a credential: a PIN's, the biometric's or the phone lock's marker, a pad's entry or a
   * current passphrase's field. */
  handles?: { uses: number; reached: Reached };
}

const LOCKED = "a new PIN is due only while the wallet is fully open, and this opens a locked or mixing-only one";

export const CREDENTIAL_PLACES = {
  "screens/RecoveryPhrase.tsx": { asks: { "recovery-passphrase": ["phraseFromBackups", "phraseFromSecurity"] } },
  "screens/settings/Wallets.tsx": { asks: { "settings-remove-passphrase": ["removeWallet", "removeFindsOut"] } },
  "screens/settings/Backups.tsx": { asks: { "settings-export-passphrase": ["exportForCore"] } },
  "screens/settings/Security.tsx": {
    asks: {
      "settings-biometric-passphrase": ["biometricUnlock"],
      "settings-device": "a computer's Touch ID or Windows Hello",
      "settings-payment-auth-passphrase": ["confirmEveryPayment"],
      "settings-spend-limit-passphrase": ["spendingLimit"],
      "settings-wipe-passphrase": ["wipe"],
    },
    handles: { uses: 2, reached: ["addPassphraseOpen", "securityButton"] },
  },
  "screens/settings/PinSheets.tsx": {
    asks: { "settings-pin-current": "a wallet with a typed passphrase", "settings-pin": ["changePinOpen", "usePassphraseOpen", "deviceToPinOpen"] },
    handles: { uses: 5, reached: ["changePinOpen", "usePassphraseOpen", "deviceToPinOpen"] },
  },
  "screens/masternodes/KeysSheet.tsx": { asks: { "mn-key-${k.index}-passphrase": ["masternodeKey"] } },
  "screens/FundraisingSheet.tsx": { asks: { "fundraising-passphrase": ["fundraiser"] } },
  // Every masternode, vote and proposal sheet draws this one field.
  "screens/masternodes/credential.tsx": {
    asks: { "${testId}-pin": ["proposalVote", "voteStepOpen", "voteFindsOut", "usernameVote", "masternodeChange"] },
    handles: { uses: 8, reached: ["proposalVote", "voteStepOpen", "voteFindsOut", "usernameVote", "masternodeChange"] },
  },
  "screens/pay/ConfirmSheet.tsx": {
    asks: { "pay-confirm-pin": ["payment", "paymentOpen", "paymentFindsOut"], "pay-confirm-pin-ahead": "the pad's room, held unseen" },
    handles: { uses: 6, reached: ["payment", "paymentOpen", "paymentFindsOut"] },
  },
  // Every other review and tool asks by this one step (`GrantSheet`): in its sheet, or in its page's action bar.
  "screens/tools/common.tsx": { asks: { "grant-sheet": ["transfer", "transferOpen", "profile", "appConnect", "appSign", "tips", "username"] } },
  "screens/LockScreen.tsx": { asks: { "unlock-sheet": LOCKED }, handles: { uses: 8, reached: LOCKED } },
  "screens/lock/PhoneLock.tsx": { handles: { uses: 1, reached: LOCKED } },
  "screens/Onboarding.tsx": { asks: { "onboarding-unlock": LOCKED } },
  "onboarding/onboarding.ts": { handles: { uses: 2, reached: "it sets the first credential" } },
  "onboarding/forgot.ts": { handles: { uses: 2, reached: "the recovery phrase sets the credential" } },
  "components/PinPad.tsx": { asks: { testId: "a new PIN's pad" }, handles: { uses: 2, reached: "a new PIN's pad" } },
  "components/passphrase.tsx": { asks: { testId: "the prompts themselves", "${testId}-pin": "the prompts themselves" }, handles: { uses: 5, reached: "the prompts themselves" } },
} as const satisfies Record<string, Places>;

type Names<R> = R extends readonly (infer N)[] ? N : never;
type Of<P> = (P extends { asks: infer A } ? Names<A[keyof A]> : never) | (P extends { handles: { reached: infer R } } ? Names<R> : never);
type All = typeof CREDENTIAL_PLACES;
export type CredentialPlace = { [F in keyof All]: Of<All[F]> }[keyof All];
