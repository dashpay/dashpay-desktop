# Secure unlock on phones (N1b)

Status: built for both. Android is proven on emulators, iOS on Simulators;
what still needs a real iPhone is in "What a simulator cannot prove" near the end.

## What the user gets

On a phone, the wallet is protected by the phone's own lock by default. That
means a strong biometric (fingerprint or face) or the screen lock's PIN,
pattern or password. The system prompt appears wherever the desktop asks for
the passphrase: unlock, sends, the signing window, payment authentication,
revealing the recovery phrase, identity and masternode keys, Wipe, and
Forgot passphrase. Each prompt is a fresh authentication.

"Add a passphrase" is the stronger option and is always offered:

- in onboarding, as the second choice;
- later, in Settings ▸ Security.

A passphrase wallet on a phone behaves exactly like one on the desktop, and
can also turn on **biometric unlock** (Settings ▸ Security): Face ID or a
fingerprint opens it, and the phone's PIN does not. The passphrase itself is
never stored; see "Biometric unlock of a passphrase wallet" below.

If the phone has no secure screen lock, onboarding offers only a passphrase
and says why. There is no "no passphrase" choice on a phone: the desktop's
OS-keyring option (Slot O) has no backend there.

## The app PIN's screens (owner ruling 2026-12-11)

"For mobile; the default flow is pin / faceid / touchid. passwords are advanced." A new phone
wallet is protected by an app PIN of six digits (`PIN_LENGTH`), with the phone's biometric offered on
top; a passphrase is under Advanced; the phone's lock alone (below) is no longer offered to a new
wallet, and Security ▸ Advanced moves such a wallet to a PIN. The native side (how the PIN seals
the vault's secret, the attempt counter, the biometric item) is the native lane's contract; until
it lands, `apps/desktop/src/app/pin.ts` holds its names and the renderer passes the PIN's marker
wherever a passphrase is accepted.

"Default to 6; but support both lengths, or a password" (owner ruling 2026-12-21). Every screen that
takes a new PIN (first run, restore, the reset with the recovery phrase, Security ▸ Change PIN and
Set a PIN) has quiet links under its keys (`components/PinChoices.tsx`): the PIN's other length
("Use a 4-digit PIN", "Use a 6-digit PIN") and "Use a passphrase" (not where the wallet has one
already, nor on the lock screen's new PIN after the phone dropped the old one's key). The length link starts the entry over
from its first step. A changed PIN starts at the length the old one had. Nothing judges the choice.

- **The pad** (`components/PinPad.tsx`): a dot a digit and the phone's own keys (iOS: round keys with
  letters; Android: flat Material keys), Delete, and the biometric in the bottom-left key. No text
  field, so no caret and no keyboard; a hardware keyboard types into it. The digits live in a ref,
  never in React state or the DOM, and leave the pad once, as the credential marker. A screen
  reader hears each key's digit as its name and "n of 6 entered" (or of 4), never the digits entered.
- **Lock screen.** One screen on hero blue, the same brand and Quick receive / Scan to pay row for
  every kind of wallet. A PIN wallet's: Enter PIN and the dots, then a lock report when there is
  one, then the pad's flat keys, the quick row below them; it scrolls when it is taller than the
  phone. The biometric asks by itself once
  per appearance, except after a lock the user asked for (below); cancelled, failed or not asked,
  the pad is there, and its biometric key asks. A wrong
  PIN shakes and clears and says "Wrong PIN" while more than three tries remain; for the last
  three, what the last does instead ("2 tries, then you need your phrase", "Last try, then you need
  your phrase"); before a try the line says only the last three; beside a wait only the count; a
  wait is a countdown; after the last attempt only "Restore with recovery phrase" is left, and under it
  "No recovery phrase?", on every lock screen of a wallet whose key the phone lost. Its sheet starts
  over where that is allowed ("No recovery phrase" below). Elsewhere it changes nothing and says what a
  wallet that came from a file or keys comes back from, and how.
- **How many dots.** A pad that asks for the wallet's own PIN draws `DeviceUnlockStatus.pinLength`
  dots from its first frame, and its last digit submits. A change of credential drops what earlier
  reads said (`credentialChanged`), so no lock screen draws the old PIN's dots first.
- **Onboarding.** Set a PIN, Confirm PIN (a mismatch says "Doesn't match" and asks the
  confirmation again), "Use Face ID?" when the phone has a biometric, then the recovery phrase as
  before; restore asks for the PIN after the phrase. The wallet is made, and its biometric turned
  on (the phone's prompt shows then), when the wallet is added.
- **Credential sheets.** With the biometric on, a payment's button raises it ("Send with Face ID");
  a cancel or failure shows the pad in the sheet; without it the pad shows at once. The Send review
  sends on the last digit. The vote and masternode sheets never raise the biometric: their pad
  shows at once and holds the PIN, as a typed passphrase, until their button. Every purpose that
  needs a credential (`requires_credential`: the recovery phrase and keys, Wipe, a credential
  change, governance votes, masternode operations, App Connect and App Disconnect), the backup
  export, the payment and spending settings, a new PIN and turning the biometric on take the PIN
  itself, never the biometric (dw-app `pin_only`, renderer `PIN_ONLY` in `tools/grant.ts`).
- **Security.** Change PIN (the current PIN, then the new one twice, or a passphrase), the biometric's switch
  (turning it on takes the PIN, then the phone's prompt), auto-lock, Confirm every payment, Show
  recovery phrase; under Advanced, a passphrase instead (or a PIN instead, or Set a PIN for a
  wallet the phone's lock protects).
- **The fixture** is a PIN wallet with Face ID by default (PIN `123456`; `pinDigits=4`: `1234`); `unlock=pin-nobio` has
  no biometric on it and `pinFailed=<n>` starts it with that many wrong PINs.

## The phone's screens (wave 4)

- **Lock screen.** A device-protected wallet, or a passphrase wallet with biometric unlock on, asks
  for the phone's prompt by itself once each time the lock screen appears, and only while the app
  is on screen; after a cancel or a failure it waits for the Unlock button and says the wallet is
  still locked. After a lock the user asked for (More ▸ Lock wallet, the header's lock, the lock
  shortcut or the shell's lock command) it does not ask by itself: the lock screen waits for a tap
  on its unlock control, so a face or a finger at the phone does not open the wallet again at once.
  It asks by itself as before at app start, after an automatic lock, and once the user has left
  the app and come back (the shell's `presence: away`; without a shell, the page hidden other than
  by a surface of ours). The wait ends when the wallet opens, by any path, or when a lock fails.
  `app/lockPromptWait.ts` holds this in memory only (a restart asks); it
  only ever holds back a prompt, and a tap asks exactly as the automatic prompt would, under the
  same attempts and waits. A computer's Touch ID or Windows Hello never asks by itself, after any
  lock: it is a button. The button names the method (Face ID, Touch ID, fingerprint, passcode, screen
  lock). A passphrase wallet shows the field with Unlock right under it. Quick Receive (a receive
  address, read while locked) and Scan to pay (app/lockScan.ts: the scanned payment request waits,
  alone, for the unlock, which lands on Pay filled in) sit in the thumb zone. "For mixing only" is not on a
  phone's lock screen.
- **Confirmations.** On a device-protected wallet the Send review, the vote and masternode sheets
  and every `PassphrasePrompt` show no field: their confirm button raises the phone's prompt. A
  cancelled prompt leaves the sheet open, counts no attempt and charges nothing.
- **Onboarding.** Protect with the phone's lock is one tap; a passphrase is the second choice, and
  the only one without a secure screen lock.
- **The fixture** (`apps/desktop/src/fixture/phone.ts`) pretends to be such a phone with
  `?device=ios|android`: a device-protected wallet by default, the prompt drawn over the page, and
  `unlock=`, `phoneLock=` and `prompt=` for the other wallets and the error paths (README, Fixture
  backend).

## Design

1. A device-protected wallet is an ordinary encrypted vault (Argon2id,
   passphrase slot P). Its passphrase is the lowercase hex of a random 32-byte
   secret that the phone's secure store holds behind its own prompt.
2. All the vault's strictness therefore applies unchanged, and `dw-vault`
   does not change at all. That covers:
   - the Locked state, holding no key material;
   - the failed-attempt throttle;
   - grants and `requires_credential` purposes;
   - the signing window, payment authentication and auto-lock.
3. The secret lives in a separate trait in dw-app, `DeviceSecretStore`
   (`rust/crates/dw-app/src/device_unlock.rs`). It is not dw-vault's
   `OsSecretStore` (Slot O), and it can't be wired in as one by mistake: that
   would be a type error. See "Why not Slot O" below.
4. An owner-only, atomically written index in the network's data directory,
   `device-unlock.json`, maps the vault id to the store label
   (`dw-unlock-<32 hex>`). It keeps:
   - a *pending* entry while a wallet is being created, so that a crash between
     the store write and the vault write never leaves an orphan;
   - the *previous* label while a slot is being replaced.
5. The renderer passes one marker, `DEVICE_CREDENTIAL`
   (`apps/desktop/src/app/deviceUnlock.ts`), wherever it would pass a
   passphrase. `IpcBackend` turns it into `CredentialSpec::Device{prompt}`.
   dw-app shows the system prompt, reads the secret and hands the vault a
   `Credential::Passphrase`. Every flow that takes a passphrase therefore takes
   the device credential, with nothing added to the flow.
6. A device credential is bound to the vault id it was read for. If the vault
   changed in between, the result is `CredentialRequired`, and no failed
   attempt is counted.
7. On Android, each entry is an AES-256-GCM key in the Android Keystore. The
   key is:
   - StrongBox-backed, or TEE-backed when StrongBox is missing; a key outside
     secure hardware is refused;
   - usable once per authentication (timeout 0), by `BIOMETRIC_STRONG` or
     `DEVICE_CREDENTIAL`;
   - usable only while the device is unlocked.

   The ciphertext is stored in `noBackupFilesDir` (written, synced, renamed,
   then the directory synced), and the app already has
   `allowBackup=false` with backup rules that exclude everything. The prompt
   is `BiometricPrompt` holding a `CryptoObject`, so the key itself, not the
   app, checks the authentication.
8. On iOS, each entry is a Keychain generic password with:
   - `kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly`;
   - a `.userPresence` access control (biometry, or the passcode as fallback);
   - `kSecAttrSynchronizable = false`;
   - the data-protection keychain.

   The prompt is an `LAContext` evaluated first and then handed to the
   Keychain call.
9. The secret crosses between the native code and Rust exactly once, as a byte
   array through JNI or C FFI, never as JSON or a JS string. Both sides zero
   their copy after the handover. A delivery that arrives after Rust stopped
   waiting is refused.
10. The bridge is synchronous for its callers. dw-app calls it from a blocking
    thread and waits at most 120 s. On timeout it closes the prompt through the
    plugin's `cancel` command. One prompt at a time: a mutex serializes them,
    and flows that change the slot hold a second mutex taken before the prompt.

### Why not Slot O

The brief (and the orchestrator's ruling, point 1) names Slot O. This design
keeps what that asks for: a hardware-backed, non-exportable key, a prompt on
every use, no user passphrase stored, no silent fallback. It does not wire the
store into Slot O, for these reasons.

In dw-vault, Slot O (`OsSecretStore`) means "the OS keeps the key, without a
prompt". `full_dek()` loads it on demand for background signers such as
`prompt_free_signer`, `unattended_signer` and `Credential::None`, and
`LockState::Unencrypted` shows no lock screen. Wiring a prompting store into
that slot would cause two problems:

- prompts would appear out of the blue for background work, or that work
  would fail;
- the wallet would never truly lock, because an unencrypted vault has no
  Locked state.

Making Slot O prompt-aware would be a deep change to dw-vault's unlock model.
The passphrase-in-store design needs none.

The cost is the calibrated Argon2id KDF (at least 256 MiB and about 500 ms) on
every device unlock, on top of the prompt. That is accepted. A later vault slot
type keyed directly by the device secret could remove it, but that is a
`dw-vault` change and is out of scope here.

## Biometric unlock of a passphrase wallet

Per the orchestrator's ruling, a passphrase wallet's Face ID or fingerprint
unlock reuses the vault's existing quick-unlock mechanism. That mechanism is
slot B (IOS-011), the one the macOS Touch ID path enrols: a random 256-bit
wrap key that seals the data key. The passphrase is never stored anywhere.

- **Turning it on.** The renderer checks the passphrase and gets a
  `changeCredential` grant. `enroll_biometric_unlock(grant, prompt)` first
  checks that the phone has a strong biometric enrolled (else
  `app.device_unlock_unavailable`, with slot B untouched), then:
  - has the vault enrol slot B (`Vault::enroll_quick_unlock`);
  - stores the wrap key in the secure store under a `dw-biounlock-` label,
    behind one system prompt;
  - records the slot in `biometric-unlock.json`.

  The key goes from Rust to the native store and back. It never reaches the
  renderer, unlike the desktop's `enroll_quick_unlock` command, which returns
  it for a native host and stays macOS-only.
- **The key's policy is stricter than a device-protected wallet's.** The
  label prefix sets it:
  - Android: `AUTH_BIOMETRIC_STRONG` only, with
    `setInvalidatedByBiometricEnrollment(true)`;
  - iOS: `.biometryCurrentSet`.

  The phone's PIN never stands in for the passphrase, and a new finger or face
  ends biometric unlock. The prompt's button is "Use passphrase".
- **Unlocking.** `unlock_with_biometrics(mixing_only, prompt)` reads the key
  behind the prompt and calls `Vault::unlock_quick`. A full unlock opens the
  payment signing window, as a typed unlock and a PIN unlock do, so payments
  up to the sealed spending limit, in total, need no second prompt, unless
  "Ask for my passphrase for every payment" is on. On a phone the window has
  no deadline (`Vault::keep_signing_window_until_locked`, set by
  `shell/vault_lock.rs` `window_lasts` for every session): it stays open
  through the app's own prompts and the system surfaces opened from inside it
  (the biometric prompt, permission alerts, the share sheet, Paste, the photo
  picker, the camera, Control Center, the in-app browser within its
  allowance) and ends:
  - when the user leaves the app (`away`);
  - when a cover has been up for its own allowance, whatever the Auto-Lock
    setting: 180 s for a system surface (Control Center, split screen, the
    share target), 10 minutes for the in-app browser (180 s under
    "Immediately"). The wallet stays unlocked up to Auto-Lock's own bound,
    `max(setting, allowance)` ("Auto-lock" below); only the window ends
    (`away::Absence::window_due`, on the shell's timer and at every return);
  - when a gift card's cashier view holds the screen bright and on for
    someone else (`device_set_screen_bright` `on`, before the native call);
    dimming opens none;
  - at a lock, a sleep or a stale heartbeat, a passphrase change, a lower
    limit or "Confirm every payment" turned on (a Change PIN only reseals:
    the window stays).

  Only an unlock opens a new one. A computer keeps
  the 5-minute deadline (`SIGNING_WINDOW_SECS`). Every full unlock on a phone
  opens it the same way: the PIN, a PIN wallet's biometric, a typed or
  biometric passphrase, and a device-protected wallet's phone lock
  (`unlock_with_device` → `Vault::unlock`). Settings ▸ Security says the rule
  under the limit: "In total, until you lock or leave the app."
- **Confirming arms.** Every action that confirms (`DashButton`'s `arm`,
  `components/arm.ts`; QuestionSheet's `arm`) takes no press for `ARM_MS` (600 ms) after it appears, and again when the
  same button confirms a new step, so the double tap, double click or held
  Enter that brought it up does not also press it. It looks ready all along:
  no count, no other label, no change of size.
- **A refused key turns it off.** If the key was invalidated (a new
  enrollment), or no longer opens slot B, dw-app removes slot B and the stored
  key and answers `vault.quick_unlock_unavailable`. It does so under the change
  lock and only while the index still names the refused slot, so a
  re-enrollment that finished meanwhile stays on. The lock screen then asks
  for the passphrase, and the switch reads off.
- **Turning it off.** `remove_biometric_unlock` removes slot B and the key, with
  no prompt. Replacing or deleting the vault (create, recover, wipe) forgets
  the key too.

### Why `dw-vault` changed

Slot B was a payment credential only. It issued payment grants within the
spending limit while the passphrase was fresh, and it never unlocked the
vault. To unlock with it, `dw-vault` gains `Vault::unlock_quick`. It applies
slot B's existing rules, plus the throttle of a typed unlock:

- `PassphraseStale` once the passphrase is more than 7 days old
  (`PASSPHRASE_MAX_AGE_SECS`, as for slot B grants);
- `Throttled` while a typed attempt would be;
- `QuickUnlockUnavailable` for a key that opens no slot B, which is not
  counted as an attempt.

Unlocked this way, the vault holds the data key as after a typed unlock. Three
things still need the passphrase:

- revealing the recovery phrase, Wipe, and changing a credential, because
  `requires_credential` asks for it whenever slot P exists;
- backup files, because no backup key is derived without the passphrase;
- automatic backups, which wait until the next typed unlock and record no
  failure (`AutomaticRun::Locked`).

The slot-B open code that `authorize_quick_unlock` already had moved into a
shared `open_slot_b`, so there is one implementation.

### Index file

```json
{"version":1,"slot":"dw-unlock-…","vaultId":"…","previous":{"slot":"dw-unlock-…","vaultId":"…"},"replaces":"…","superseding":true}
```

- `vaultId: null` means *pending*: the store holds the secret, and creating
  the vault has not finished.
- When dw-app resolves the slot, it looks for the recorded vault id, then the
  previous id, then the pending entry. A pending entry never resolves for the
  vault it `replaces` (a recovery that has not written its new vault yet), so
  a recovery from a passphrase wallet that stops midway leaves that wallet a
  passphrase wallet.
- A pending slot is deleted only when the vault write certainly did not
  happen. A create that failed with a storage or I/O error may have renamed the new
  vault into place before failing (the directory sync), so its slot stays pending and
  the vault opens with it at the next launch. A recovery, a start over and a change of
  the passphrase are done only once their write outlasts a power cut; otherwise the
  old file is written back (`Vault::write_or_undo`). `storage` means that the old file
  is on disk for certain: after a change the new slot goes and the old way opens the
  wallet at once, after a recovery or a start over it stays pending until the restart.
  `vault.change_unclear` means that either file may be there, so no slot goes and
  the user is told to keep both. An old file that is back under its name without any
  folder sync that held counts as unclear: a power cut can still bring the new one. Until the network
  is opened again, which reads the vault from disk, another create or
  recovery with the device lock, and any change of the passphrase or the first
  one, is refused (`app.device_unlock_restart`, "close
  and reopen the app"), as its new pending entry would replace the one the
  vault may now use. No refused slot is dropped until then either: the session goes
  by the vault it holds, not by the file. An
  orphan secret costs nothing; a deleted one would brick the vault.
- The store authenticates what it returns (AES-GCM), so a secret the vault
  refuses is the one stored, and either the vault's passphrase changed since
  or the vault file is damaged. "Add a passphrase" marks the slot
  `superseding` before it changes the passphrase, and unmarks it when the
  change is refused without a write. Only the index's own slot can be marked
  (a recovery's previous slot is refused), and a device unlock, which holds
  the change lock from its read to its unlock, clears a mark the vault has
  just disproved, but not in a session whose "Add a passphrase" may have
  written the file (`vault.change_unclear`): that session still holds the old
  passphrase in memory, so the mark waits for the next one, and "Add a
  passphrase" and the device create and recovery are refused
  (`app.device_unlock_restart`) until then. A refused secret whose slot is marked
  is stale (an "Add a passphrase" that stopped before it removed the slot):
  dw-app removes the slot, under the change lock and only if the index still
  names it, and answers `app.device_unlock_not_protected`, so the wallet
  asks for its passphrase from then on. An unmarked one is kept, as the only
  key to any copy of the vault, and the answer is
  `app.device_unlock_key_lost`.
- A marked slot whose key is gone is no slot. "Add a passphrase" re-seals the
  vault, then removes the index and deletes the key; if the index comes back
  after a crash, or the key is invalidated while the mark is set, a device
  slot that is the index's own, marked `superseding`, and whose key the store
  reports exactly `Missing` or `Invalidated` resolves to none (a key state it
  can't read is not gone). The wallet is then a passphrase wallet: the
  status reports `protected: false`, and a typed passphrase is offered.
- After a typed passphrase has just opened the vault (`unlock`,
  `unlock_mixing_only`, `unlock_for`), dw-app removes such a stale index
  (`forget_keyless_mark`). Without the change lock it first reads the device
  index and stops unless it is marked, so an unmarked wallet's unlock never
  waits behind another command. Then, under the change lock and only in a
  settled session, with the vault's id known, it reads the index again and
  goes on only if it is still marked `superseding`, its own slot is the one
  that resolves for this vault id, and the store reports that slot's key
  exactly `Missing` or `Invalidated`. It removes the index, written through
  (the directory synced), and then deletes that one label. A `previous` slot
  the index names stays in the store as an orphan that opens nothing. So does
  the slot of such an index when a recovery onto the device lock replaces it
  before any typed unlock: the slot no longer resolves, so the recovery
  records no `previous`, and the old label stays in the store, opening
  nothing.
- On Unix-family targets (Android, iOS, and the desktop's Linux and macOS)
  every index removal is written through (the directory synced) before the
  keys it named are deleted, so a crash can't bring back an index that names
  deleted keys. Windows has no device store, so no index there to remove.
- Disclosed limit: if the app stops inside "Add a passphrase" before the vault
  is re-sealed, and the screen lock is then removed before the app is opened
  again, the key is invalidated while the vault still takes the device's
  secret. The wallet then shows the passphrase screen, though no passphrase
  opens it; wrong guesses count under the vault's throttle, and "Forgot
  passphrase?" restores it from the recovery phrase, as the key-lost screen
  would have. A fingerprint of the vault's salt recorded with the mark would
  let dw-app tell this case from a re-seal that landed.
- A label the index no longer names (a corrupt index, a create killed during
  its prompt) stays in the store as an orphan that opens nothing.
- `device_unlock_status` reports `keyLost` only when the store says the key
  is missing, invalidated or lost, except for a marked slot whose key is gone,
  which is no slot (above). A state it can't read leaves the prompt offered,
  and the read reports what went wrong.
- A corrupt index, or one naming a label that is not ours, is reported as
  `key lost`. A recovery onto the device lock over such an index puts its
  bytes back if the recovery doesn't happen. Disclosed limit: if the app is
  killed during that recovery's prompt or vault write, the pending entry
  replaces the unreadable bytes and the old vault reads as a passphrase
  wallet whose passphrase nobody knows; its device key was already lost, and
  the recovery phrase still restores it. It is never ignored, so the wallet does not silently become a
  passphrase wallet.
- The file is written owner-only (`dw_fs::create_new_owner_only`), synced,
  and renamed into place; the directory is synced after the rename.

### Commands (`rust/crates/dw-app/src/api/vault.rs`)

| Command | What it does |
| --- | --- |
| `device_unlock_status` | Whether the phone offers device unlock (and why not), whether biometrics are enrolled, whether the open vault is device-protected, and whether its key is lost |
| `create_vault_with_device(prompt)` | Writes the pending index, stores a new secret (prompting), creates the encrypted vault with it, then commits the index. On a refused prompt it rolls back the index and deletes the stored secret; on a vault write that may have landed it keeps the slot pending (see Index file) |
| `unlock_with_device(mixing_only, prompt)` | Prompts, then unlocks |
| `add_passphrase(new, prompt)` | Prompts, changes the vault's passphrase from the device secret to `new`, then forgets the device slot |
| `recover_with_device(wallet, mnemonic, bip39, prompt)` | Forgot-passphrase recovery onto a new device-protected vault |
| `enroll_biometric_unlock(grant, prompt)` | Turns on biometric unlock of a passphrase vault: enrols slot B and stores its key (one prompt) |
| `unlock_with_biometrics(mixing_only, prompt)` | Prompts for a strong biometric, then `Vault::unlock_quick` |
| `remove_biometric_unlock()` | Removes slot B and its stored key, with no prompt |
| `authorize` / `authorize_set` / `authorize_platform_send` / `destroy_vault` | Accept `CredentialSpec::Device` |

A typed passphrase is refused on a device-protected vault before the vault
sees it (`unlock`, `unlock_mixing_only`, `unlock_for`, `change_passphrase`, a
passphrase credential to `authorize*` and `destroy_vault`, and the console's
`walletpassphrase`, checked on the parsed method name, so quoting or escaping
the name does not get past it; the console answers Core's
`RPC_WALLET_WRONG_ENC_STATE`):
`app.device_unlock_required`, with no failed attempt counted. Nobody knows that
vault's passphrase, so a typed guess could only run up the throttle that the
device unlock shares, locking the owner out for days. An index that can't be
read refuses it too, with its own error, as the lock screen treats that
vault as device-protected.

`create_vault`, `recover_with_mnemonic` and `destroy_vault` forget any device
slot after they succeed. `backup_wallet` refuses a device-protected wallet with
`app.device_protected_backup` (see Backups below).

## App PIN (contract)

The owner's ruling (2026-12-11): on a phone the default is an app PIN with Face ID / Touch ID /
fingerprint on top; a passphrase is the advanced choice; the device-protected mode above is no
longer offered to new wallets (existing ones keep working). Desktop is unchanged. The design of the
PIN item and its attempt counter is in "App PIN (design)" below.

### Renderer contract

- `DeviceUnlockStatus.pin`: the network's vault is PIN-protected. `protected` is true as well (no
  passphrase field anywhere); `biometricUnlock` means the PIN's biometric item exists;
  `pinWaitSecs` is the wait before the next PIN attempt after wrong ones (`null`: none). It is
  computed from the attempt record on the boot clock at every status read, so it is current after
  every refused attempt and after a relaunch or a reboot; sheets read it to show the countdown.
  `pinAttemptsLeft` is the attempts left before the last one destroys the PIN, from the first wrong
  one (`null` before any, and always while a wallet's phrase is not backed up, when the last
  destroys nothing). The lock screen and every PIN pad say it in their status line
  (`PinStatus` in `components/PinPad.tsx`, its texts and `FEW_PIN_TRIES` in `app/pin.ts`): before a try only for the last three (`FEW_PIN_TRIES`: "2 tries,
  then you need your phrase"); after a wrong one "Wrong PIN" alone while more than three remain
  (`pinWrong.attemptsLeft` above `FEW_PIN_TRIES`), the last three as before a try; beside a wait
  only the count, on one line.
- `DeviceUnlockStatus.pinLength`: the digits of the wallet's PIN, 6 or 4, readable while locked and
  without the PIN ("PIN length" below). Absent while the seal that says it can't be read; the
  renderer then draws `PIN_LENGTH` dots (`pinLengthOf`) and reads the status again each second (up to
  20 times in a row); a PIN of the wrong length counts nothing meanwhile.
- A destroyed PIN (the last attempt failed, or, on a backed-up wallet, its seal is gone) reads
  `pin: true, keyLost: true, biometricUnlock: false`: only the recovery phrase restores the wallet.
  A PIN wallet whose index can't be read reads the same. A PIN that can no longer open the wallet
  but was not destroyed (the phone invalidated its store key for good; or, while a phrase was never
  backed up, the store lost the seal) answers `app.pin_invalidated` and reads `keyLost: true` only
  while no biometric item opens the wallet. While one does, `resetPinWithBiometric(newPin, prompt)`
  sets a new PIN behind the biometric prompt (see "Flows").
- `pinSupported` (`IpcBackend`): the fixture's choice in the fixture build; in the app, a phone.
  On a computer every PIN flow answers `app.pin_unavailable`.
- `deviceUnlockPinProbe` (`pinReason`, `pinUnknown`): whether this device can keep a new PIN, asked
  only by a screen about to offer one: onboarding's protect step, Security's move to a PIN, and
  Forgot's new credential for every wallet, a PIN wallet's reset included. dw-app writes and deletes
  one throwaway device-bound item (`dw-pinstate-ff…`) exactly as a PIN's seal and record are
  written, on the store's own probe worker (an Android executor, an iOS queue, apart from the one
  every other store call shares), and keeps a lasting answer for the process: the item kept, or the
  store's `unavailable` for want of secure hardware (`noHardware` on the Android emulator, whose
  KeyMint is software), of the OS (`osTooOld`) or of a phone (`notSupported`). A PIN's items need
  no screen lock, so a missing one is never the reason: `unavailable: noSecureLockScreen` (an
  iPhone's locked keychain reads so) is no answer, as is any other failure: the next request offers
  the PIN, and the one after asks again. The request answers at once: one probe is out at a time,
  in the background, and until it answers the request says `pinUnknown` (neither "can" nor
  "cannot"). An item a probe kept but could not delete is deleted again, on the probe's worker, by
  later requests; it is never written again. A screen that offers a PIN waits for the probe's
  answer, asking again each second while `pinUnknown`: onboarding's protect step for 15 s of page
  time (its loading line), then the passphrase for good; Security for 5 s, then its page without a
  move to a PIN (a later answer may add it; once drawn, the page stays); the reset with the
  recovery phrase for 5 s, then a passphrase for the sheet's life. `usePinAvailable()` offers a PIN
  only from the probe's own answer, without a reason: first run goes straight to the passphrase,
  Security offers no move to a PIN, and the reset with the phrase sets a passphrase. A PIN wallet
  made earlier still opens with its own items, and keeps Change PIN.
- The status (`device_unlock_status`) never starts, waits on or queues behind the probe, and makes
  no store call for it: the lock screen and every unlock read only the wallet's own items. It
  reports only an answer the probe already gave (`pinReason`, else `pinUnknown`); `noHardware` and
  `osTooOld` from it also become the status's `reason`, since the device lock's keys need the same
  hardware: a screen lock would not help, and the step says the phone can't protect the wallet
  with its lock.
- A grant asked with no credential (`unencrypted`, as `GrantModel.obtainQuietly` asks) follows the
  vault's policy alone, exactly as on a passphrase wallet: nothing of a PIN outlives the call it
  was sent with.
- `apps/desktop/src/app/deviceUnlock.ts`: `PIN_LENGTH` (6), `PIN_LENGTHS` (6 and 4), `pinCredential(pin)` (a marker passed
  wherever a passphrase is), `isPinCredential(c)`, `isWellFormedPin(pin)`. `BIOMETRIC_CREDENTIAL`
  asks a PIN wallet for its biometric item, as it asks a passphrase wallet for slot B.
- `api/tauri.ts` maps the marker to the PIN commands, as it maps `DEVICE_CREDENTIAL`;
  `engineCredential` turns it into `CredentialSpec::Pin` for grants. On `feat/mobile-pin-contract`
  every PIN flow answers `app.pin_unavailable`.

### Flows that take the PIN credential

| Flow | Renderer call | Notes |
| --- | --- | --- |
| Create with PIN | `createVault(pinCredential(pin))` | then `setPinBiometric(pinCredential(pin), true)` if the user accepts biometrics |
| Restore with PIN | `recoverWithMnemonic(id, phrase, bip39, pinCredential(pin))` | same biometric offer after |
| Unlock (full / mixing only) | `unlock(pinCredential(pin))`, `unlockMixingOnly(…)` | `BIOMETRIC_CREDENTIAL` for the biometric item |
| Every grant and `requires_credential` purpose (pay, signing window, reveal phrase, keys, Wipe) | `authorize*` / `destroyVault` with `{kind: "passphrase", passphrase: pinCredential(pin)}`, or `BIOMETRIC_CREDENTIAL` for the biometric item (`CredentialSpec::Biometric`) | every `requires_credential` purpose (showing the phrase, key export, Wipe, credential changes, governance votes, masternode operations, App Connect, App Disconnect) takes the PIN itself: the biometric item is refused there with `app.pin_required`, before its prompt |
| Change PIN | `changePassphrase(pinCredential(old), pinCredential(new))` | the current PIN is required; biometrics are not enough |
| PIN → passphrase | `changePassphrase(pinCredential(pin), passphrase)` | removes the PIN and biometric items |
| Passphrase → PIN | `changePassphrase(passphrase, pinCredential(pin))` | |
| Device lock → PIN | `changePassphrase(DEVICE_CREDENTIAL, pinCredential(pin))` | one system prompt for the device secret |
| Biometric on / off | `setPinBiometric(pinCredential(pin), on)` | on shows the system biometric prompt |

### Error codes

| Code | Data | Meaning |
| --- | --- | --- |
| `app.pin_wrong` | `pinWrong.attemptsLeft` (from the first wrong one; `null` while the last destroys nothing; `pinAttemptsLeft(e)`) | the attempt was counted |
| `app.pin_wait` | `retryAfter.secs` (`retryAfterSecs(e)`) | no attempt taken until the wait ends |
| `app.pin_destroyed` | | the last attempt failed: PIN and biometric items are gone; restore with the recovery phrase |
| `app.pin_invalidated` | | the PIN can never open the seal again and nothing was deleted: the phone invalidated its store key for good (a security change), or, while a phrase was never backed up, the store lost the seal. No attempt counted. The biometric item may still open the wallet and set a new PIN (`resetPinWithBiometric`), else restore with the recovery phrase. Never a wrong PIN |
| `app.pin_biometric_changed` | | a new fingerprint or face invalidated the biometric item; it is gone, use the PIN |
| `app.pin_biometric_unavailable` | | no biometric item or none enrolled; use the PIN |
| `app.device_unlock_cancelled` | | the biometric prompt was closed; no PIN attempt counted |
| `app.pin_required` | | a typed passphrase or the device lock on a PIN wallet; nothing counted |
| `app.pin_not_protected` | | a PIN for a wallet without one |
| `app.pin_rejected` | | a new PIN that is not one of `PIN_LENGTHS` digits, or a PIN of another length than the wallet's; nothing changed, no attempt counted |
| `app.pin_unavailable` | | no app PIN in this build or on this device |

## App PIN (design)

A PIN wallet is a device-protected wallet whose secret S the PIN releases instead of the phone's
prompt: the vault's passphrase is the hex of S, so `dw-vault` does not change and every vault rule
(Locked state, grants, `requires_credential`, signing window, auto-lock) applies as is. The code is
`rust/crates/dw-app/src/pin_unlock.rs` (seal, attempt record, boot clock, attempt gate) and the PIN
parts of `device_unlock.rs` and `api/vault.rs`.

### Items

| Slot kind | Index | Store label | Holds | Released by |
| --- | --- | --- | --- | --- |
| `Pin` | `pin-unlock.json` | `dw-pin-<32 hex>` | version ‖ salt ‖ nonce ‖ AES-256-GCM(S), key Argon2id(PIN, salt; 64 MiB, 3 passes, 1 lane), AAD the label (77 bytes); a four-digit PIN's: see "PIN length" (78 bytes) | the device-bound store key, no prompt |
| (record) | | `dw-pinstate-<same hex>` | version (2) ‖ failures ‖ clock tag (zero: the boot clock; a version 1 record held a boot id here, read as the boot clock) ‖ ms on that clock at the last failure ‖ install mark | the device-bound store key, no prompt |
| `PinBiometric` | `pin-biometric.json` | `dw-biounlock-pin-<32 hex>` | S | a strong biometric only; a new enrollment invalidates it |

- **Device-bound key** (`dw-pin` prefix). Android: an AES-256-GCM Keystore key in StrongBox or the
  TEE (a software key is refused, as for the other kinds), no user authentication, kept across
  rewrites, and usable only while the device is unlocked (`setUnlockedDeviceRequired`) except on
  Android 12 to 14 (`SecureStore.kt`, `UNLOCKED_BOUND_SINCE`, says why); the ciphertext in `noBackupFilesDir`
  (`allowBackup=false`). iOS: a Keychain generic password, `WhenUnlockedThisDeviceOnly`, no access
  control, not synchronizable, rewritten with `SecItemUpdate` (no Secure Enclave wrap: see the iOS
  list). The blob alone (a backup, a copied file) opens nothing without this key; the key alone
  opens nothing without the PIN.
- **PIN.** Six digits, or four (`PIN_LENGTHS`, `app.pin_rejected` otherwise). It crosses IPC once per
  call, is moved into `Zeroizing` at the command boundary and is never logged, stored or returned;
  S, the derived key and the hex passphrase are zeroing buffers too (`DeviceSecret`'s `Debug` is
  redacted).
- The slot index machinery (pending, previous, superseding) is the device slot's, by kind.

### PIN length

The seal itself says how many digits its PIN has (`pin_unlock::seal_digits`), so a new PIN and its
length are one atomic write: no crash leaves a lock screen that asks for the wrong number.

- Six digits: version 1, unchanged. Wallets made before the choice need no migration, and an older
  build opens a six-digit wallet a newer one made or changed, except on Android 10 (below).
- Four digits: version 2 ‖ digits (one byte) ‖ salt ‖ nonce ‖ AES-256-GCM(S), with version and digits
  after the label in the associated data. An older build can't take four digits anyway: it draws six
  dots, answers a try with a store failure (`app.device_unlock_failed`), counts nothing and keeps the
  seal. The biometric item still opens the wallet there, and so does the PIN after the update.

**Going back to an older build on Android 10.** Builds from before the app PIN worked there refuse to
write its items below Android 11, and an attempt is written before a PIN is tried: a six-digit PIN
answers `app.pin_unavailable`, and a four-digit one fails as above. There is no fingerprint to fall
back on. Nothing is counted or deleted, and the PIN works again once the newer build is back. Until
then only the recovery phrase opens the wallet, onto a passphrase; or change the PIN to a passphrase
before going back.

The length is not in the index file: older builds refuse an index with a field they don't know and
would read the PIN as lost. A status reads the seal once per process for it (one Keystore operation,
as the attempt record's) and keeps the number until it writes a seal.

A PIN that can never open the wallet again (its key invalidated, or its seal gone while a phrase was
never backed up) reports the shortest length, whatever it had: the pad then completes for anyone, and
the attempt answers `app.pin_invalidated` before anything is counted.

**It is not a secret, by decision.** The lock screen shows it to anyone holding the phone, as an
iPhone's own does. Knowing it saves a guesser of a six-digit PIN nothing
they did not have, and tells the guesser of a four-digit one which 10,000 to try; the waits below are
what bounds them, and they are reckoned for someone who knows the length.

### Screen captures

The pad draws the key being pressed, so a recording or a shared screen shows the PIN as it is typed. A
view that takes a credential therefore keeps the screen out of captures while it is mounted
(`useCaptureGuard` in `app/ui.ts`): every PIN pad (`PinKeys`) and every passphrase field, on
**Android** (`FLAG_SECURE`). Unlike the recovery phrase's views (`useSecretScreen`, U-02 D27) it never
waits for the answer: a lock screen draws at once. The protection goes a frame after the last such view,
also when the wallet locks, a screen fails or the page is loaded again.

**iOS** can't keep a capture out, only cover the whole window, and then nobody could unlock while
sharing the screen, nor close a sheet. There the page shows less while the screen is recorded, mirrored
or shared (`data-captured` on its root, set by the plugin from `UIScreen.isCaptured`): the pad draws no
pressed key, a passphrase shown on the lock screen goes back to dots (`useCaptured`), and a field that
shows a secret in the clear is masked (`.capture-mask`). A capture still has the number of digits, their
rhythm and wrong tries, and the keyboard's own pop-ups while such a masked field is typed by hand. A
**computer's** window stays capturable (#2258).

Three fields show a secret in the clear as it is typed (`useClearTextGuard`): an invitation link in Join
DashPay and in Open URI, and the console's line once it reaches the arguments of a command dash-qt keeps
out of its history. Android keeps captures out while they are on screen, a computer while they hold one.
Until the shell has confirmed that, and for good when it fails, the text is drawn as dots; an OS without
such a protection shows it. Nothing is said about it on screen.

### Importing a wallet with its PIN

A native importer (the official wallets' data on this phone) that has checked the old wallet's PIN
itself calls, in `rust/crates/dw-app/src/api/vault.rs`:

```rust
pub(crate) async fn create_pin_vault(
    state: &AppState,
    session: &Arc<NetworkSession>,
    pin: Zeroizing<String>, // six or four ASCII digits
) -> Result<LockStatus, AppError>
```

The caller holds `state.device.changes()` across the call; the function does not take it. It is
`create_vault_with_pin` without the command around it: a new vault sealed under that PIN, left
unlocked, no wallet in it. Neither the PIN nor a phrase passes through the renderer. Then, for each
old wallet, `NetworkSession::import_wallet(phrase, bip39_passphrase, options)`.

- **It trusts its caller**: check the old PIN first, under the old wallet's own limits, or anyone
  holding the unlocked phone gets the wallet. It must not become a command.
- A PIN of another length (`app.pin_rejected`) leaves nothing behind: ask for a new one.
  `vault.already_exists` when there is a vault.
- **Phrase backed up.** Record each wallet before it is added, as `import_wallet` does:
  `phrase_backup::importing`, with the id `api::wallets::wallet_id_of` gives, always saves it as
  `Pending` and returns the record there was before. If that fails, or there is no id (the phrase is
  refused), don't add the wallet. Give `wallet_id_of` the import's own BIP39 passphrase and
  `core_compat`, or it names another wallet. If the wallet is then not added, `not_imported` puts the
  earlier record back. Write another state (`phrase_backup::record`) only once the wallet is added and
  proved, and `Verified` only where the old wallet knew its phrase was backed up. Don't call `phrase_backup::imported`: it takes a phrase this
  process did not make as one the user typed, and would let the tenth wrong PIN destroy the key.
  All of these take the `PinLimit` that `api::vault::adding_wallet` gives: hold it from `importing` to
  the last record, one wallet at a time.
- An error can leave a vault behind (a write that failed after it landed). Another call then answers
  `app.device_unlock_restart` until the app is opened again, and `vault.already_exists` after that,
  for the importer's own vault, whose PIN is the one it was given.
- If the app stops between the vault and the last import, the vault holds fewer wallets than the old
  one. The importer keeps its own record of what is left and goes on after the next unlock; it deletes
  nothing of the old wallet before then. If it stops after a wallet was added and before it noted so,
  importing that wallet again answers `WalletAlreadyExists` with the same id. Put its earlier record
  back (`not_imported`). Note the wallet as added, and go on with the next, only when the vault holds
  its keys (`wallets_with_secrets` in the vault's status names it): a closed wallet gives the same
  answer without them. Then open it (`load_wallet`) and import again, which adds the keys. On this path
  never record it as `Verified`: it is that only if the earlier record already said so.

### Attempts

One mutex (the store's prompt lock) serialises every PIN attempt, so two never read the same count.
A second one (`PinLimit`), taken once the attempt's turn comes, keeps what the last attempt may do
still until it is over: the limit is read under it, and it is held to the end of what a destroyed PIN
deletes. Adding or importing a wallet holds it too (`adding_wallet`), as does every write of the
backup record, so a wallet is there before the limit is read or waits until the attempt is over. A
recovery takes it for its record only: its new vault holds just the wallet whose phrase was typed. A
PIN or biometric unlock waits in turn for an import under way. A wallet that waited for an attempt
that destroyed the PIN is refused (`app.restore_needed`): no one could open it again after the next
lock. The locks are taken in one order: a vault change (`changes`), the prompt, the limit. No prompt
is shown under the limit, so adding a wallet never waits for one. `pin_unlock::attempt`:

1. Read the record. Missing or undecodable while the seal exists counts as tampering: seven failures
   just now, written back at once (three attempts left, after the wait for the eighth). With the
   seal gone too, the PIN is destroyed. A PIN that is not six or four digits is refused before this
   (`app.pin_rejected`) and counts nothing: it can never be right. One of the other length than the
   seal's is refused the same way once the seal is read (step 4).
2. At `PIN_MAX_ATTEMPTS` (10, the brief's cap; the vault throttle itself has none): destroy the seal,
   the record and the biometric item; `app.pin_destroyed`. Only while every wallet's phrase is
   backed up ("Phrase backed up" below, `Cap::Destroys`). Otherwise (`Cap::Waits`) the count stops
   at nine: every next attempt waits the longest wait (9 failures, 32.4 days) and nothing is
   destroyed, so a forgotten PIN on a wallet whose phrase was never written down is not lost funds.
3. During a wait: `app.pin_wait` (`retryAfter.secs`); nothing is counted, not even the right PIN is
   tried.
4. Read the seal (nothing tried yet). A seal this build can't read (truncated, damaged, or a
   newer build's version) is a store failure (`app.device_unlock_failed`): nothing counted,
   nothing deleted, under either cap. A seal the store reports gone is `app.pin_destroyed` on a
   backed-up wallet and `app.pin_invalidated` otherwise; nothing is deleted here either.
5. Write the record with one more failure, durably (`put_bound` returns after fsync + rename on
   Android, `SecItemUpdate` on iOS). Only then:
6. Open the seal. Right: reset the record, return S. Wrong: `app.pin_wrong` (`attemptsLeft` under
   `Cap::Destroys`, `null` under `Cap::Waits`), or at the tenth under `Cap::Destroys`,
   destroy the seal and record (`app.pin_destroyed`; dw-app then removes the biometric item).
   The reset is written up to three times (`RESET_TRIES`); when every try fails the unlock still
   stands and the reset is owed, in memory only: the next read of that record in this process
   (the lock screen's status, the next attempt) writes it again while the record is still the one
   the right PIN counted, never over an attempt counted since. Residual: an owed reset is lost
   when the process ends before that read lands (the system ends a backgrounded app, a crash, or
   a store that refuses every reset until then); the right PIN then stays counted, so after a
   right tenth attempt the next one destroys the PIN (a counted attempt is never taken back,
   since one killed before its try must count).

While a phrase was never backed up (`Cap::Waits`) nothing deletes the seal, the record or the
biometric item: the cap never fires, a gone seal is `app.pin_invalidated`, and a biometric item
goes only when the store itself says it is gone (a new enrollment). The deletes that remain are
the user's own credential changes (Change PIN, PIN to passphrase and back, biometric off, Wipe,
recovery onto a new vault), a slot superseded by a change the vault already made, and, on a
backed-up wallet, the tenth wrong PIN.

A process killed between 5 and 6 leaves the attempt counted. Waits follow the vault throttle's
schedule (`dw_vault::throttle_wait_secs`: free for three, then 60 s × 6^(n−3)) on the **boot clock**
(Android/Linux `CLOCK_BOOTTIME`, Darwin `CLOCK_MONOTONIC`: both count sleep and neither can be set).
There is no boot id: iOS 18 refuses `kern.bootsessionuuid` to apps (Apple DTS: it "was never
considered API"), and none is needed (`pin_unlock::elapsed_ms`). The time that counts is
`now − last`; a clock behind `last` was reset by a reboot, and then the time since boot counts. Both
are at most the real time since the failure: after a reboot with a short uptime the wait counts from
boot; after one with an uptime past `last`, only `now − last` counts, less than has passed. So a
reboot or a restart never shortens a wait (it may lengthen it), and a wall-clock change cannot move
it. The biometric item counts no PIN attempt: a cancel or a failed match is the OS's (its own lockout
applies).

**A boot clock that can't be read** never skips a wait and never makes the wallet unusable for good
(`pin_unlock::reading`). Readings then come from this process's monotonic clock under a random tag of
this process. A reading on one clock counts no time toward a failure recorded on another; the first
read that finds the record on another clock moves its last failure to now (`anchored`), so the wait
restarts once, in full, and then counts down on the clock that reads. The clock is read once per
attempt or status read, and one lock serialises every read-modify-write of a record. `clock_gettime`
on these clocks does not fail in practice; if it failed for good, a wait would run only while the app
stays open and the phone awake (the process clock stops in sleep).

**The store's errors are not a wrong PIN** (the contract the native lanes keep):

- `key_state(label)`: `Present` only when the entry and its key exist and are usable now or once the
  phone is unlocked; `Missing` when there is no entry or key; `Invalidated` only for a permanent
  invalidation by the OS.
- `get` / `get_bound`: `KeyLost` only for a permanent loss. Anything passing (the phone locked
  under `setUnlockedDeviceRequired`, a busy Keystore, I/O) is `Failed`.
- Rust believes a `KeyLost` only once `key_state` agrees: `Missing` is a destroyed PIN
  (`app.pin_destroyed`) on a backed-up wallet and `app.pin_invalidated` otherwise, `Invalidated` is
  `app.pin_invalidated` (the biometric item is kept), and `Present` is a store failure
  (`app.device_unlock_failed`), which counts and deletes nothing. The same holds for the PIN's
  biometric item: it is removed only when its `key_state` is `Missing` or `Invalidated`.
- `confirm` asks the phone's own lock (biometrics or the passcode) for a yes alone: no key, no entry,
  nothing written, so a full disk does not stop it.
- A wrong PIN never comes from the store: the AES-GCM check is Rust's.

### Phrase backed up

`rust/crates/dw-app/src/phrase_backup.rs` keeps, per wallet, whether its recovery phrase was backed
up: `phrase-backup.json` in the network's data directory (owner-only, written whole and renamed),
`verified` or `pending`. Only two paths set `verified`:

- the reveal-and-check path: `reveal_mnemonic`, or `reveal_lost_phrase` for a lost key (and `check_new_phrase` for a phrase this process
  generated) hands out a check ticket naming four positions; `confirm_phrase_backup(ticket, words)`
  answers it. Tickets are single use (gone right or wrong), live two hours and are compared in
  constant time; the words are never stored;
- a restore from the phrase (`import_wallet` of a phrase this app did not generate,
  `recover_with_*`).

`import_wallet` saves its wallet as `pending` before it adds it, and does not add it when that save
fails; what the phrase turns out to be is recorded once the wallet is there. An import that is refused
puts the earlier record back. At the next save a damaged file is set aside
(`phrase-backup.json.damaged`) and every wallet is `pending` again, with `phraseOnly` set
("The phone lost the key while the wallet is open").

A generated phrase imported before its check is `pending` ("Later"); generated phrases are known for
the process's life (the latest 32), so one imported hours later is never mistaken for a restore.
Wallets made before dw-app kept the fact get theirs once per network: the renderer hands over its
earlier "Later" list (`adoptPhraseBackups`, `usePhraseBackupMigration`; the list itself stays for the
other network), each wallet with secrets and no record becomes `pending` if listed and `verified`
otherwise, and the file is marked migrated. On a phone it becomes `pending` either way: the first
published phone build (1.0.0-rc.44) already kept the file, so a record missing there was never saved,
and `verified` is what lets the last wrong PIN destroy the key. A PIN wallet with no record lost it, as
its vault was made with one: `phraseOnly` is set too, since that record may have said `verified`. A new vault's
file is marked migrated before the vault is made, which fails when the mark can't be saved: it has no
earlier wallets. From then on a wallet with no record (a wallet from a backup
file or `create_wallet`) reads as `pending`; nothing the renderer sends can make it `verified`. A
wallet with secrets but no phrase (a wallet.dat or key import) added since therefore keeps the waits,
never the cap: the safe side. The renderer
keeps no fact of its own, only Home's row state: the row for a `pending` wallet that holds funds can only
be put off for a day; an empty wallet's can be dismissed until it holds funds. Watch-only wallets
have none.

### The phone lost the key while the wallet is open

The PIN's key, or the device lock's, can go while the vault is open (Android drops the device lock's
key with the screen lock). Nothing shows it: the wallet works until it locks, and then only the
recovery phrase opens it. The status read says it without a prompt (`key_state`), and
`api::vault::way_back_in` decides, once no biometric item opens the vault either:

- **No wallet is added** on any path (create, import, restore): it would go with the vault at the next
  lock. Nothing is deleted, no attempt is counted.
- **A phrase in the vault was never backed up** (`app.new_pin_needed`, `newPinDue` in the status): the
  app offers a new PIN now, behind the phone's own lock where it has one. Without it that wallet is
  lost for certain.
- **Every phrase is backed up** (`app.restore_needed`): the phrase is the way back. A new PIN would
  carry every PIN-only grant, the phrase itself among them, and an open app proves too little for that:
  on such a wallet a key the phone lost looks the same as a PIN whose ten tries were used up.

Both are read again under the PIN limit's lock right before the new PIN is written, and held until it
is in force. Two things of the open app itself never make a new PIN due. A last attempt on the PIN is
remembered before it is tried (`may_be_spent`; a vault that is open was opened by this process), so a
backup record damaged since changes nothing. A phrase check that could not be saved is saved before a
wrong PIN may destroy anything, or that attempt destroys nothing. And a wallet added while no phrase was known to be
missing a backup sets `phraseOnly` in the backup record until the PIN is given again: its own
unwritten phrase says nothing of the others. An owner who only ever uses the biometric after adding
such a wallet, and never types the PIN or backs the phrase up, is not offered a new PIN for it.
Whatever is not certain takes the phrase: a record that can't be read, a phone whose lock the store
can't ask (Android 10), an index that can't be read.

**The phrase itself** can be written down first, or instead (`revealLostPhrase`; under the pad of the
new-PIN sheet, also after a PIN that could not be saved, and wherever the app offers the backup). No PIN
can be asked for it any more. It is shown only while a new PIN is due and that wallet's own phrase is
recorded as not backed up, both read before the phone's lock is asked and again after it, under the PIN
limit's lock. The phone's lock is asked each time, right before; a phone that has none is held to the
rule of a new PIN (below), no looser. In every other state the phrase stays behind the PIN. The view is
the usual one, with the wallet's name over the words where it is not the wallet shown, and the hint to keep
the file or keys too where the phrase brings the wallet back only in part: capture protection first, no
copy on a phone, dropped from the page when it closes or goes to its check, and no word of it logged.

Its check passed, the wallet counts as backed up, also when the disk is full: the fact then lives in
memory until a later save takes it along (`phrase_backup::UNSAVED`), and the sheet says that it was not
saved. Until then it destroys nothing: neither wrong PINs nor a lost PIN key take the PIN or its biometric
item with them (`saved_pin_cap`). The new PIN stays offered (`DeviceUnlock::keep_new_pin`): whoever was shown the phrase could set
one already, so writing it down takes nothing more. That ends when a new PIN is in force or a credential
opens the vault, and it never outweighs `phraseOnly`.

A restore in the open wallet whose vault write failed leaves the same way on: a new PIN, or, once every
phrase is backed up, the restart that lets the restore through.

The offer reaches only a wallet that is still open: the user has to come back before Auto-Lock (a
minute by default, at once with "Immediately"). The phone's own prompt does not count as leaving.

While a new PIN is due, neither the old PIN nor the phone's lock proves anything. Every place that asks
for one of them says so, asks the phone nothing and offers the new PIN instead; none leads to Forgot,
as a restore replaces the whole vault and keeps only the wallet whose phrase is typed. The new PIN's
sheet (`lostPin`) opens over the sheet that asked, which then goes on with the new PIN: a payment, a
vote, wiping the wallet. The recovery phrase and the masternode keys are dialogs like it, so it takes
their place, and the sheets that change the credential close: these are opened again. An attempt that
itself finds the key gone reads the status again and stays where it was. The places are named, prompt
by prompt, in `e2e/mobile/credentialPlaces.ts`: `credentialPlaces.test.ts` holds that list to the code,
so a prompt added later fails it until it is named, and `e2e/mobile/new-pin-places.spec.ts` walks
through them. The reviews and tools that ask by the one grant step (`GrantSheet`) are walked by seven
of their sheets and pages, not by each.

The new seal is read back and opened before the vault goes by it. The vault's write is tried again when
it fails, and then what is on disk decides (`persist_or_read_back`): a file that landed is in force,
whatever its write said, and its folder is synced again in the background, and at the next start. It is not undone, as nothing
opens the old file, and not an error either: another try would name only its own seal, and if its write
failed nothing would open the file that landed. If it did not land the wallet stays open, the new PIN stays due and no wallet
is added. That holds too where the PIN index that says the old key is lost can't be put back
(`DeviceUnlock::keep_way`): without an index the vault would read as one with a typed passphrase; the next try makes it good, and until then that PIN is not tried on the vault. Every prompt
that is given it answers `app.new_pin_unsaved`, and none sends the user to a restart: only the open app
still has the key. Once the wallet locked there is no key left to lose, and a new session, which reads the
vault from disk, is all that can still help (`app.device_unlock_restart`). A crash between the seal and the vault write loses nothing that was not
lost already: the old key is gone.

Accepted: on a phone that has no lock left to ask, the open wallet is the only proof of who sets the new
PIN. Only a wallet that would otherwise be lost for certain takes it.

### No recovery phrase

A PIN wallet is locked, the phone lost the key, and its owner has no phrase: they added it from a file or
keys, or never wrote the phrase down. The lock screen then also offers **Start over**
(`startOverDue`, `start_over_with_pin`): an empty vault under a new PIN takes the old one's place. It is
the restore from a phrase with no wallet carried over. Every wallet stays, watch-only, until its file,
keys or phrase is added again; the same id gets its keys back, any other file is another wallet.

An earlier backup in the app, from before the wallet had a PIN, brings the keys back too (Settings ▸
Backups ▸ Restore). The sheet names it, as deleting the app deletes it. The locked app gives out no list:
`DeviceUnlockStatus.earlierBackup`, set only while a wallet is locked and its key is lost, says `here` or,
where the folder can't be read, `unknown`, which the sheet never takes for none. A backup of an earlier
vault doesn't tell whether a passphrase or a PIN sealed it, so the sheet says only that one may open it.

**When.** `api::vault::start_over_allowed`, read before the phone's prompt and again after it, under the
PIN limit's lock. All of it must hold, and whatever can't be read means the recovery phrase only:

- The PIN's key is `Missing` or `Invalidated`, and so is the biometric item's, if there is one. A store
  that is locked, busy or fails says nothing: that error is the answer.
- Every wallet in the vault is recorded as not backed up, and `phraseOnly` is off, or the vault holds no
  wallet. The app deletes a PIN's key only while every phrase is backed up. An owner with a phrase that
  is backed up restores with it, which does the same.
- No last attempt was made in this process (`may_be_spent`), and no change of the credential failed in it
  and left an index that no longer says what opens the vault (`DeviceUnlock::keep_way`).
- The install mark is there. A phone backup leaves it out, so data without it came from another phone.
  A PIN attempt or a restore makes the mark, also when it then fails, so on data without one each sets
  `phraseOnly` first.
- The phone has a lock of its own this app can ask. Whoever starts over sees the balances, so a phone
  without one is told to set it first. On Android 10, where the app can't ask it, the sheet says how to
  do it by hand, as where a phrase is backed up: first the way that deletes nothing, the phrase of
  another wallet, then deleting the app and what that removes.

**Order.** The phone's prompt; the new secret sealed under the PIN, its slot pending and read back; a full lock
of a vault that goes on mixing, and every wallet's mixing stopped; the old file copied to `vault.dwv.replaced-<time>` (a name in use is never written over), the copy and its name
synced to disk; the new file renamed
into place; the slot committed. The vault file changes only at that rename. What stops before it leaves
the file and the old slot as they were; a write in doubt is settled at the next start, as a restore's is.
The answer then waits for a Shielded sync pass under way, as after every change of the vault: minutes on a
poor connection. The page says that it is working, and so do a restore's and the new PIN's. Closing the app meanwhile loses nothing: the new PIN
opens it.

**What comes back.** Gift card codes and orders, the sellers' sign-ins, swap orders and WalletConnect
sessions are sealed to the wallet's seed (`seal_wallet_data`), so they open again with it. Only the old
data key opened these, and they are gone: masternode keys added by hand, links kept for later (unused
invitations), and who a Shielded payment was for. `dw-vault/src/sealed_kinds_tests.rs` lists every kind
and fails when one is added without a decision.

**An empty vault** whose key goes again while it is open takes a new PIN, if it holds no record at all (a
masternode key added by hand is one). A forgotten PIN on it has no phrase to restore with: the app says
to install it again.

**Wipe** on a phone deletes the kept copies too, once its credential is right. It first moves the vault and
the copies out of the way (`vault.dwv.wiping`, `vault.dwv.wiping-<time>`). A failure up to there puts them all
back, so the wipe can be tried again and no copy is lost. Only then are they deleted; what can't be, or is left
when the app ends in between, goes at the next start. Where a vault was made meanwhile, it and its own copies stay. The app has no way to open a copy on a phone. A
computer keeps its copies, which open with their old passphrase.

### Flows

| Command | What it does |
| --- | --- |
| `create_vault_with_pin(pin)` | the backup record marked first (no vault without it), new S, PIN slot (index pending → record → seal), vault created with hex(S), slot committed |
| `recover_with_pin(wallet, phrase, bip39, pin)` | as `recover_with_device`, onto a new PIN slot; the old device, biometric and PIN-biometric slots go |
| `unlock_with_pin(pin, mixingOnly)` | one attempt, then `Vault::unlock` with hex(S); a device slot or slot B a cut-short conversion left goes |
| `unlock_with_biometrics` on a PIN wallet | the biometric item (prompt), then `Vault::unlock`; invalidated → the item goes, `app.pin_biometric_changed` |
| `CredentialSpec::Pin` / `::Biometric` | grants, `destroy_vault`; the biometric one is refused before any prompt for `revealSecret`, `changeCredential` and `wipe` (`app.pin_required`) |
| `change_pin(old, new)` | one attempt with the old PIN, then S re-sealed under the new one in place; the vault does not change. Once the store has replaced the seal the new PIN is in force and the change is reported done: a status that can't be read after it answers `null`, never a failure (`device_to_pin` the same). It proves the PIN, not that the vault opens with S, so it leaves a conversion's mark |
| `reset_pin_with_biometric(newPin, prompt)` | only for a PIN that can no longer open the wallet (`app.pin_invalidated`; any other PIN wallet gets `app.pin_required`): the PIN's biometric item releases S behind its prompt, S is checked against the vault, then sealed under `newPin` in a new PIN slot that replaces the dead one. The biometric already releases S (the vault's passphrase), but the new PIN carries every PIN-only grant (the phrase, Wipe, credential changes) and resets the count. That is sound only on this premise: no one holding the biometric alone can make the seal dead while its biometric item lives (Android: the seal's key has no user authentication and outlives lock-screen changes from API 35, and below that removing the lock also invalidates the biometric key; iOS: the seal is `WhenUnlockedThisDeviceOnly`, the item `biometryCurrentSet` + `WhenPasscodeSet`). A store change that splits them must be reviewed against it |
| `replace_lost_pin(newPin, prompt)` | a new PIN for an open wallet whose key the phone lost ("The phone lost the key while the wallet is open"): the phone's own lock (one prompt, where it has one), then a new S sealed in a new marked PIN slot, the vault's passphrase changed to hex(S) with the key in memory in place of the old passphrase, the slot committed, every slot of the lost secret deleted |
| `reveal_lost_phrase(wallet, prompt)` | the phrase of a wallet that is not backed up, while a new PIN is due: the phone's own lock (one prompt each time, where it has one), then the phrase read with the key in memory, with the check `confirm_phrase_backup` takes. Nothing is written |
| `start_over_with_pin(pin, prompt)` | an empty vault in place of one whose PIN's key the phone lost ("No recovery phrase" above) |
| `pin_to_passphrase(pin, new)` | attempt; forget any device slot (a PIN wallet keeps none; one a "Set a PIN" left holds S, and the PIN still opens the vault), aborting if that fails; mark the PIN slot superseding (keeping where its mark came from); change the vault passphrase hex(S) → new; forget every PIN and biometric item (and slot B). A change refused without a write leaves the mark as it was |
| `passphrase_to_pin(passphrase, pin)` | the typed passphrase checked first (one vault attempt; a wrong one writes nothing), then a new S in a PIN slot written already marked superseding, then the vault passphrase typed → hex(S), slot B off, commit. Cut short before its seal: a marked slot without a seal is no PIN slot, and the wallet takes its passphrase. Cut short after the seal, before the change: an unlock with the PIN finds the vault refusing S, removes the marked slot and answers `app.device_unlock_not_protected` (the wallet asks for its passphrase). A change that failed: `storage`, the slot goes and the passphrase still opens the wallet; `vault.change_unclear`, the slot stays and is not tried on the vault until a restart, after which the wallet asks for the PIN first |
| `device_to_pin(pin, prompt)` | the device secret (one prompt), checked to open the vault (a stale one is handled as on unlock and nothing is written), sealed under the PIN in a new PIN slot written marked as coming from the device lock (`superseding`, `fromDevice`), then committed (which clears the mark), then the device slot goes; the vault does not change. Stopped before its seal, the marked slot reads as no PIN (its seal is missing) and the device slot still opens the wallet. With the seal written but not committed (stopped, or a commit that failed, which keeps the device slot), the PIN wins: any unlock the PIN's secret opens (the PIN or its biometric item) clears the mark, and only once that clear is written does the device slot go. The attempt that may destroy the seal (the tenth on a backed-up wallet) runs only once that mark is cleared, under the same one-at-a-time lock as the attempt (a clear that fails tries nothing and counts nothing), and the device slot goes after the destroy: the wallet reads as a destroyed PIN wallet (restore with the phrase), never as the device lock it replaced. A device slot left by a failed forget after that is refused while the wallet reads as a PIN wallet. Change PIN and turning the PIN's biometric item on prove the PIN alone, not that the vault opens with its secret, so they leave the mark. A PIN slot wins over a leftover device slot, and the next PIN unlock removes it |
| `set_pin_biometric(pin, on)` | attempt; on: the biometric item (one biometric prompt); off: it goes |
| `remove_biometric_unlock` | on a PIN wallet, also removes the biometric item (no credential: it only removes a way in) |
| typed passphrase / device lock on a PIN wallet | `app.pin_required`, nothing counted (`refuse_typed`, also the console's `walletpassphrase` and Back up, which refuses as for a device-protected wallet) |

#### When the vault's secret changes: the slots that hold the old one

No vault or slot is ever sealed under one of the app's own credential markers (`\0dw:device-lock`,
`\0dw:biometric`, `\0dw:pin:…`): they are public text that stands for a prompt. `create_vault`,
`encrypt_vault`, `change_passphrase`, `recover_with_mnemonic`, `add_passphrase` and
`pin_to_passphrase` refuse one as the new passphrase (`invalid_argument`) as their first step,
before any prompt, PIN attempt or old-passphrase check, so nothing is counted. The renderer
refuses one there too, before any call. No flow sends one today.

A slot holding a secret the vault no longer takes must never be read as "a credential exists,
so refuse the typed passphrase". At the moment each change writes the vault:

| Change | Old secret | Slots that hold it then | How each can't refuse the passphrase that works |
|---|---|---|---|
| `pin_to_passphrase` | S | the PIN slot; its biometric item; a device slot a "Set a PIN" left | device slot forgotten before the mark (abort on failure); the PIN slot marked first, so the vault's refusal of S forgets it, and with it the biometric item and any device slot; the biometric item's refusal forgets the marked PIN slot the same way |
| `pin_to_passphrase` after a "Set a PIN" that never committed (its PIN slot marked from the device lock) | S | the PIN slot; its biometric item; the device slot it came from | S is checked against the vault before any write (a refusal forgets the marked slots, as above); the device slot goes next (abort on failure), and only then is the mark made plain: the device origin kept the last attempt's clear from falling back to that slot, and once it is gone the origin would only let that clear turn the superseded PIN slot live again. A change refused without a write clears the mark, as S still opens the vault |
| `passphrase_to_pin` | the typed passphrase | none (a passphrase wallet keeps no device or PIN slot; slot B holds its own key, not the passphrase, and goes after) | the new PIN slot is written marked before the change, so one stopped before it reads as no PIN |
| `change_passphrase` (typed → typed) | the typed passphrase | none (slot B as above) | — |
| `add_passphrase` (device lock → typed) | S | the device slot | marked before the change; the vault's refusal of S forgets a marked slot; once the change lands, the index goes (written through) and then the key; a marked slot whose key is gone is no slot, and the typed unlock that opens the vault removes its index |
| `recover_with_pin`, `recover_with_device`, `recover_with_mnemonic` | the old vault's | every slot of the old vault | a new vault id: every slot is looked up by vault id, so the old vault's resolve to nothing, and they are forgotten once the new vault exists |
| `reset_pin_with_biometric`, `device_to_pin`, `change_pin`, `set_pin_biometric` | — | — | the vault's secret does not change |

On the read side, a device slot the vault refuses while nothing marks it and no PIN slot exists
(a damaged or replaced vault file, or a change this table missed) is set aside: its index is
renamed `device-unlock.refused.<label>.json` (one file a slot, so one set aside earlier stays
deletable), its entry kept as the only key to an earlier copy of the vault, and the wallet asks
for its passphrase, so the vault's own answer to a typed one decides. A device-lock wallet's lock
screen has no passphrase field otherwise. When the vault file is damaged rather than changed, no
passphrase opens it: the message also points to restoring with the recovery phrase, which the
lock screen offers.

Wipe (`destroy_vault`), every new vault and every recovery try to delete each set-aside entry, then
its file; an earlier build's `device-unlock.refused.json` goes the same way. They carry on past a
failure:

- An entry the secure store refuses to delete stays, and so does its file, which names it. The
  wipe, new vault or recovery itself still went through and answers success (an error would read
  as "the vault was kept"); the refusal is logged.
- The next new vault or recovery tries again, and so does every start on a vault (opening the
  network): it deletes the set-aside slots recorded for another vault. A start with no vault id
  deletes nothing, as a vault file that can't be read may be the one an entry still opens.
- A file that can't be read is named after its label (`device-unlock.refused.<label>.json`), so
  its entry is deleted and then the file goes. An earlier build's unreadable
  `device-unlock.refused.json` names no label and stays.

So after a wipe whose store refused, the entry outlives it until the next vault is made.

The index files are written one at a time (`device_unlock::replace_file`, which every index write,
the install mark and the phrase-backup file use, and `remove_index` share a lock): they share each
file's temporary name, and the unmark's re-read of the PIN index and its rename are one step for
every other writer.

## Lifecycle

| Event | What happens | Why |
| --- | --- | --- |
| New fingerprint or face enrolled | The wallet still opens with either the biometric or the screen lock | The key is created with `setInvalidatedByBiometricEnrollment(false)`. Invalidation protects nothing here, because the device credential opens the key anyway, and it would lock out every user who adds a finger. Someone who can enroll a finger already knows the PIN. On iOS, `.userPresence` likewise survives enrollment changes |
| All biometrics removed | The screen lock still opens the wallet | `DEVICE_CREDENTIAL` is an allowed authenticator |
| Screen lock removed | The key is gone for good, and the lock screen says so: "Restore from your recovery phrase" | Android invalidates or deletes keys that require user authentication when the secure lock screen is removed. iOS deletes `WhenPasscodeSet` items when the passcode is removed. dw-app reports `key lost`, and the vault stays locked. Nothing falls back |
| App reinstalled, or app data cleared | The vault and the store are both gone, so the wallet must be restored from the recovery phrase | Both live in app-private storage. Keystore keys are deleted with the app. On iOS, Keychain items can outlive an uninstall, but the vault file is gone and the index with it, so an orphan item opens nothing. A new create uses a new label |
| Device restored from a backup, or moved to a new phone | The wallet is not restored with a working device unlock, so the recovery phrase is the path | Android excludes all app data from backup (`allowBackup=false` plus exclusion rules), and Keystore keys never leave the device. On iOS, `ThisDeviceOnly` items are not migrated. Even if an encrypted iTunes backup carried the vault file, it would open only with the secret, which did not move |
| Biometric lockout (5 wrong tries) | The prompt offers the screen lock | That is `BiometricPrompt` with `DEVICE_CREDENTIAL`. Permanent lockout also falls back to the screen lock |
| Prompt cancelled | The wallet stays locked, and no attempt is counted | Cancelling is not a failed credential |
| No secure lock screen at onboarding | Onboarding offers only a passphrase and says why | The phone's prompt would protect nothing |
| Auto-lock | Settings ▸ Security ▸ Lock automatically after: a phone starts at **1 minute** (`settings/autoLock.ts` `defaultAutoLockSecs`, mirrored by dw-app's `UiSettings::default()` under `cfg(mobile)`) and also offers **Immediately**. Every choice is time away from the app, as the official Dash wallets count it: in front the app never locks on its own. A phone's plugin sends `presence` events (`Presence.swift`, `Presence.kt`: `away`, `covered`, `browsing` for the in-app browser (Android's Custom Tab, iOS's Safari view), `front`; docs/mobile.md lists when), and the shell keeps the clock (`shell/away.rs` `Absence`), on the boot clock, never the wall clock (no boot id: a reboot ends the process that holds the reading). Every event stamps it: a cover keeps its first stamp; an `away` during a cover keeps the cover's stamp at the plain limit. Every `front` decides on the stamp, so no timer has to have run (deep sleep, a frozen process): time away locks at the choice; a cover alone at its allowance, `max(choice, 180 s)` for a system surface or the app's own screen, `max(choice, 10 min)` for the in-app browser (180 s under Immediately); the signing window ends sooner, at the cover's own allowance under every choice ("Unlocking" above); a `front` with no stamp after the window paused locks (events lost); so do a boot clock that ran back or can't be read and a wall clock set back more than 5 s. One gate runs every lock and every return: the return waits for a lock already under way, locks when due, and only then says `front`. It waits only until the vault reads locked (`away::lock_closed`); the engine's drain of in-flight work and shielded passes and the follow-ups (WalletConnect, gift-card sign-ins) finish after. The lock fails closed (`shell/vault_lock.rs`): it never waits for, or gives up on, a command holding the session slot (`AppState::session_for_lock`); when the engine's lock fails or the vault does not read locked within 1 s the session locks without the engine's admission (`NetworkSession::lock_vault_unadmitted`), fully, still revoking leases and emitting the lock; and while an owed lock still leaves the vault unlocked the return tries again every 250 ms and sends no `front` (each phone's cover then stays: it lifts by itself only for a page that heard that return's `front`, `Cover.swift` and `Privacy.kt` `revealLate`, and refuses an uncover before the plugin sent this return's `front` to the shell). The signing window's end when the user leaves (`away`; any `Suspended` when presence events are missing), and at a desktop sleep, reads the session the same way. In a phone app the renderer (`app/vaultLockGuard.ts`, `app/appPresence.ts`) keeps no clock at all, from the start: its timers freeze while the app is away (an in-app browser, the app switcher) and would decide on wake, so it only follows the vault's state and takes manual Lock (the menu, the shell's lock command, a reload's lock). Without a shell (a browser), the renderer starts the wall-clock deadline when the page is hidden (our own share sheet, scanner, pickers and permission prompts are not leaving) and locks at it, or on return when the page's timers could not run; a clock set back more than 5 s locks too (`settings/autoLock.ts` `CLOCK_BACK_MS`). Immediately is stored as 1 s (0 is refused) and locks after any time away at all; the shell's timer locks one second into the background (without a shell, the renderer when the page is hidden) | The vault zeroizes its key on lock. dw-app keeps no copy of the device secret: each read is a `Zeroizing` buffer dropped after the vault call |

### Recovery phrase

- During create the phrase is shown, then four words dw-app chose are checked.
  A phone may put that off ("Later"): the wallet stays `pending` ("Phrase
  backed up") until the phrase is shown and checked from Home or Security.
- On a device-protected wallet the phrase is the *only* backup that outlives
  the phone, and onboarding says so.
- Revealing the phrase later prompts again, like any `requires_credential`
  purpose.

### Backups

A `.dwbackup` of an encrypted vault is sealed with the vault's passphrase slot.
For a device-protected wallet that is the device secret, so the file would open
only on this phone, while this phone's store holds the key. That is useless as
a backup. So:

- Back up refuses with `app.device_protected_backup`, and the copy explains
  that the recovery phrase is the backup, or that the user can add a
  passphrase first.
- No automatic backup is made of a device-protected or PIN wallet
  (`NetworkSession::set_device_bound`, set by dw-app from the index files). It
  would be sealed the same way, so it would open on no other phone, and on this
  one nothing reads it back: starting over after a damaged database makes a new
  vault, which can't open it, and a wipe deletes the key. They start again once
  the wallet has a typed passphrase.
- Automatic backups from before the PIN or device lock stay as they are and open
  with what they were made under. Settings, Backups lists them, to restore a
  removed wallet or to save a copy outside the app, and Remove and Wipe say that
  such files stay. They follow the next typed passphrase (`dwbackup-v1.md` §2).
- Settings, Backups shows the recovery phrase in the place of the backup files,
  Home offers no file backup, and Remove and Wipe name the phrase as the only way
  back; for a wallet a phrase doesn't restore whole, the file or keys it was added
  with. Neither names an export for Dash Core: of a wallet without a phrase
  DashPay opens only the dumpwallet file, which Settings, Backups names for
  someone who lost the file or keys. Remove offers the phrase first while it was
  never backed up.

## Threat model

The comparison is with the official Dash wallets' PIN model, as we understand
it:

- **Dash Wallet for Android** encrypts the wallet under a 4- to 6-digit app
  PIN through scrypt. Its fingerprint option keeps the PIN encrypted under a
  Keystore key.
- **dashwallet-ios** keeps the seed in the Keychain
  (`WhenUnlockedThisDeviceOnly`) and checks an app PIN in-app, with lockout
  delays.

| Attacker | Device-protected wallet | Passphrase wallet on a phone (biometric unlock on or off) | Official apps (PIN) |
| --- | --- | --- | --- |
| (a) Stolen phone, locked | Safe while the screen lock holds. Without the screen lock, the Keystore key can't be used (`setUnlockedDeviceRequired`), and the vault needs the 256-bit secret. Brute force is rate-limited by the secure lock screen's hardware throttle | Safe. The thief needs the passphrase, then Argon2id plus the vault's throttle | Android: an extracted data file faces scrypt over a PIN of about 10^4–10^6 values, which falls to offline brute force once the file is extracted (that needs root or an exploit). iOS: the data is protected by the Keychain while the phone is locked |
| (b) Stolen phone, unlocked, app locked | The thief needs a strong biometric or the screen-lock credential at a fresh prompt. A thief who watched the owner type the PIN can open the wallet. This is the main reason to "Add a passphrase" | The thief needs the passphrase, or, with biometric unlock on, the owner's enrolled finger or face. The phone's PIN does not help, and enrolling a new finger with it ends biometric unlock. Revealing the recovery phrase, Wipe, and changing a credential still need the passphrase | The thief needs the app PIN. Watching the phone's PIN does not help, but a 4-digit PIN is guessable within the app's lockout schedule |
| (c) App-data backup (adb backup, cloud, iTunes) | Nothing leaves Android: `allowBackup=false`, the ciphertext sits in `noBackupFilesDir`, and keys are hardware-bound. On iOS, a backup can carry the vault file, but the item is `ThisDeviceOnly` and does not move. Either way the vault opens only with the 256-bit secret | Android: nothing leaves. iOS: the vault file can, and it is as strong as the passphrase under Argon2id | Depends on each app's backup settings. A PIN-protected file falls to offline brute force |
| (d) Root on a running, unlocked phone | Root cannot export the Keystore key, but it can drive the app or read process memory while the wallet is unlocked. While the wallet is locked, root still needs a user authentication to use the key. A root attacker with the PIN can use it | Root can read the passphrase from memory while it is typed, or the key while unlocked. The slot B key is usable only after a biometric match, which root cannot fake on the secure sensor path | Root reads the PIN as it is typed, or brute-forces it offline |

### App PIN against the same attackers

| Attacker | PIN wallet |
| --- | --- |
| Thief with the phone, unlocked, app locked | Ten PIN tries in total on the vault throttle's waits (three free, then 1 min, 6 min, 36 min, 3.6 h, 21.6 h, 5.4 d, 32 d, about 39 days), then the items are destroyed: one in 100,000 for a random six-digit PIN, one in 1,000 for four digits (next section for a wallet never backed up), but common PINs (123456, 000000, dates) are not refused, so a human-chosen PIN falls far more often. A thief who watched the PIN being typed opens the wallet. The biometric item needs the owner's finger or face, and a new enrollment kills it; its tries are capped by the OS lockout only, which the phone's passcode resets. The phrase, Wipe, key export and Change PIN need the PIN itself. On a phone with no screen lock this thief also has the locked phone |
| Thief with the phone, locked | The device-bound key is usable only while the device is unlocked (`setUnlockedDeviceRequired`, except on Android 12 to 14; `WhenUnlocked`); the thief must get past the screen lock first |
| Backup thief (adb, cloud, iTunes) | Nothing on another phone: Android backs up no app data; on iOS the seal and record are `ThisDeviceOnly` and the vault file opens only with S. An encrypted backup restored to the *same* iPhone brings `ThisDeviceOnly` items back, so without more a thief with the phone and its passcode could roll the attempt record back to zero with each restore. The record carries the data directory's install mark (`pin-install-mark`, 16 random bytes, owner-only, `NSURLIsExcludedFromBackupKey`): a restore brings the record back without its mark, and a record bound to another mark reads as tampering (seven failures, the wait for the eighth from the first read). Each restore then buys at most one guess per tampered wait (21.6 h), never a free try. The mark can't tell the owner's own restore from a thief's: an owner who erases and restores their own iPhone waits 21.6 h for the PIN and then has three tries; Face ID comes back only if the restore kept its enrollment, and the recovery phrase restores at once. **Product decision needed** on that cost (the alternative, three tries with no wait, gives a thief three per restore). A record written before the mark (30 bytes, internal builds only) is kept and bound at the next attempt. If the mark can't be kept out of backups, the app logs it and asks again at every read rather than refusing the PIN |
| Malware in the app's sandbox (or root) on the running phone | It runs as the app: it can use the device-bound key, read the seal and **roll the attempt record back or delete it** (a deleted one leaves three attempts; an old copy restores the count). It can also unwrap the seal once through the device key and guess the PIN offline on any machine at Argon2id's cost (64 MiB × 3 passes a guess: all 10^6 PINs are days on one phone core, hours on a rented server; a four-digit PIN falls far sooner), or capture the PIN as it is typed. Neither platform offers an app a rollback-proof counter; this is disclosed, as is the matching limit of the official apps. A 1.x hardening: make each guess need a hardware operation (an HMAC with a Keystore key over Argon2(PIN); an ECDH with a Secure Enclave key), so malware must guess online |
| Compromised renderer | Ten counted tries, the PIN if the user types it into a page it controls, and one biometric touch under a prompt text it chooses (the disclosed prompt-text limit). It cannot reset the counter or reach the secure store, which no capability exposes |

### What four digits guarantee

The seal needs this phone's key, so guesses are made on this phone, through the app, and counted. For
someone who has the phone unlocked, knows the PIN has four digits and tries one the moment each wait
ends:

| Wallet | Tries | A random four-digit PIN | A random six-digit PIN |
| --- | --- | --- | --- |
| Every phrase backed up (`Cap::Destroys`) | 10, over about 39 days; then the PIN is gone | 1 in 1,000 | 1 in 100,000 |
| A phrase never backed up (`Cap::Waits`) | 20 in the first year, 121 in ten | 1 in 500 in a year, 1 in 83 in ten | 1 in 50,000 and 1 in 8,264 |

`Cap::Waits` therefore bounds four digits too: after the ninth failure each try costs 32.4 days, so
half of the 10,000 take about 440 years. The waits are not tightened: the longest one is what a
forgetful owner of a wallet with no other way in has to sit through, and a wait twice as long would
only take the first year from 20 tries to 14 (1 in 500 to 1 in 714). The test is
`the_waits_bound_guesses_at_a_four_digit_pin_that_is_never_destroyed`.

What it does not guarantee, for either length but sooner for four:

- **A chosen PIN is not a random one.** Dates and repeated digits are tried first, and ten tries cover
  far more people's four-digit PINs than one in 1,000. The app doesn't refuse or comment on them.
- **A right PIN clears the count**, as it must, so someone with the phone between the owner's unlocks
  gets three free tries each time.
- **Code running as the app** (the malware row) is not bound by the waits. Neither length holds
  there; only a passphrase resists guessing.

Where an attempt can be made without being counted: nowhere through the app (the count is written
before the PIN is tried; a crash after the write keeps it). Outside the app: only by code that
already runs as the app (the malware row), which can call `open` on a copied seal itself.

Two limits are disclosed:

- **Hardware-throttle coverage.** The vault's own throttle counts wrong
  *passphrases*. With a device credential, wrong biometrics and wrong PINs are
  counted and throttled by the OS (BiometricPrompt lockout, Gatekeeper),
  not by the vault.
- **Compromised OS.** We trust the OS prompt and the secure hardware. A
  compromised OS that fakes the prompt UI still cannot use the key without
  Keystore authorization, but it can capture the PIN.
- **Prompt text.** The renderer writes the system prompt's title, as it
  already sees a typed passphrase. A compromised renderer could label a Wipe
  or a payment's prompt "Unlock". Choosing the text in Rust from the grant's
  purpose would close that; it is not done yet.

## Android notes

- Plugin class: `org.dash.wallet.device.SecureStorePlugin`
  (`rust/crates/tauri-plugin-dw-device/android/src/main/java/SecureStore.kt`).
  It uses `androidx.biometric:biometric:1.1.0`.
- Every Keystore call and file read runs on a single worker thread. The prompt
  is shown on the main thread. Tauri's plugin commands run on the main thread
  too, so the Rust side waits on a blocking thread and never on the UI thread.
- API 30 (Android 11) is the minimum for device unlock and for the biometric
  items. Before it, a key that accepts both biometrics and the device
  credential with a timeout of 0 can't be expressed, and the store reports
  `osTooOld`.
- An app PIN needs API 29 (Android 10; `BOUND_SINCE`). Its keys ask for no
  authentication, so nothing in them is newer than API 28, and the guarantees
  are Android 11's: an AES-256-GCM key made in StrongBox or the TEE and refused
  outside it (`KeyInfo.isInsideSecureHardware`), never exportable, usable only
  while the device is unlocked, and the same attempt record, written before
  each try. No fingerprint on top there. Proven on an API 29 emulator (its
  Keystore is software, below); not tried in a work profile, on 10 or 11. The app's `minSdk` is 29 too.
- The error codes are `cancelled`, `lockedOut`, `lockedOutPermanent`,
  `timeout`, `unavailable` (the message carries the reason), `keyLost` and
  `failed`. They map to `app.device_unlock_*`. An `unavailable` that a screen
  lock or a fingerprint would fix (`noSecureLockScreen`, `noBiometrics`) is
  `app.device_unlock_unavailable`; one it would not (`noHardware`, `osTooOld`,
  `notSupported`) is `app.device_unlock_unsupported`, which says to choose a
  passphrase.
- `availability` can't tell a key outside secure hardware before one is made;
  the PIN probe makes one (`deviceUnlockPinProbe`, above), so such a phone
  offers neither a PIN nor its lock. A `put` refused with `noHardware` anyway
  (logged with the level it saw) stores nothing and writes no vault.
- The emulator's KeyMint is software, so the rule above refuses every key
  there. For testing only, a debuggable build on the emulator accepts a
  software key when `debug.dw.secure_store.software` is `1`
  (`adb shell setprop debug.dw.secure_store.software 1`) and logs
  `TEST ONLY: emulator software key accepted`. Keystore2 still enforces the
  per-use authentication, so the prompts behave as on a phone. A release build
  is never debuggable, so it never takes a software key. Emulator runs prove
  the flows and prompts, not the hardware level.
- The logcat tag is `DwSecureStore`. It logs labels and outcomes, never
  secrets.

## iOS: to verify (the iOS lane)

The biometric-unlock items are listed first:

- A `dw-biounlock-` item is added with `.biometryCurrentSet`. The read
  evaluates `.deviceOwnerAuthenticationWithBiometrics` with
  `localizedFallbackTitle = ""`, so no passcode button appears.
- After a new face or finger is enrolled, the read fails. Swift maps
  `errSecItemNotFound` to `keyLost` (dw-app then turns biometric unlock off)
  and `errSecAuthFailed` to `lockedOut`, which removes nothing. Check which
  status iOS returns: if it is `errSecAuthFailed`, biometric unlock stays on
  and keeps failing until it is turned off, so map it to `keyLost` only if
  it never appears for a transient failure.
- Biometry lockout returns `lockedOut`, and the passcode is never offered for
  that item.
- The iOS lane saw the lock screen report a timeout after "Use passphrase"
  at the Face ID prompt. Swift maps `.userCancel` to `cancelled`, so the
  rejection did not reach Rust before its 120 s timeout. Find out why
  (the `evaluatePolicy` completion, or the `SecItemCopyMatching` that
  follows it). The lock screen now shows nothing for a cancel, or for an
  unanswered biometric prompt, so the user sees no false message meanwhile.
- `keyState` cannot see that a `.biometryCurrentSet` item was invalidated, so
  the Security switch reads "on" until the next read fails and turns it off.
- `availability` puts `reason as Any` with `nil` into the result. Check it
  serializes as `null`; if it fails, the store reports no hardware (closed).
- Zeroing `value` and `secret` likely zeroes a copy-on-write copy. The
  dictionary and the `CFData` that `SecItemCopyMatching` returns are never
  wiped.


`rust/crates/tauri-plugin-dw-device/ios/Sources/SecureStore.swift` is written
to the same API and the same fail-closed rules. Since December 2026 it is built
with Xcode 27.0 in the Tauri iOS project and run on iOS 27.0 Simulators
(iPhone 17 Pro and iPhone SE classes, Face ID and Touch ID): the FFI links and
the plugin registers (1, 2), the Face ID usage string is present (6), and a
reinstall over old items leaves "no vault" while a new create writes new
labels (8). The rest needs a real iPhone; see "What a simulator cannot prove"
below. The original checklist:

1. It compiles in the Tauri iOS project, and the `@_silgen_name` FFI imports
   (`dw_secure_store_take` / `dw_secure_store_deliver`) link against
   `libdw_app.a`.
2. `init_plugin_dw_secure_store` is found by Tauri's `register_ios_plugin`.
3. `SecItemAdd` with `.userPresence` plus `kSecUseAuthenticationContext`:
   - does it prompt at *put* time? We pass an already-evaluated context, so it
     should not prompt twice;
   - does it fail with `errSecAuthFailed` on cancel? This must be mapped to
     `cancelled`.
4. `SecItemCopyMatching` with an evaluated `LAContext`. `touchIDAuthenticationAllowableReuseDuration`
   must be 0, so each read needs its own evaluation.
5. Removing the passcode deletes the item, and the next read maps
   `errSecItemNotFound` to `keyLost`.
6. `NSFaceIDUsageDescription` is in `Info.plist`; without it, Face ID
   crashes the app.
7. Biometric lockout falls back to the passcode with
   `.deviceOwnerAuthentication`. Cancel, `LAError.userCancel`,
   `.systemCancel` and `.userFallback` map to `cancelled`; `.appCancel`
   maps to `timeout`, since only the plugin's `cancel` (sent at Rust's own
   120 s timeout) invalidates a prompt in flight. Rust has already answered
   `Timeout` by then, so the reply only keeps the native side honest.
8. Removal on uninstall: Keychain items survive an uninstall. Verify that a
   reinstall with an old item leaves the wallet as "no vault" and that a new
   create writes a new label. Consider deleting all `dw-unlock-*` items on
   first launch with no vault.
9. The zeroizing of `Data` is best effort (`resetBytes`). Copies made by
   Security.framework are out of our hands.
10. The simulator has no Secure Enclave, but the Keychain and `LAContext`
    work there. Run the scenarios on a real device too.

### What a simulator cannot prove

A Simulator app runs as a macOS process on the Mac's kernel, with a Keychain
in a file and simulated biometry. These still need a real iPhone before a
release, and the PR that ships them says so:

- **Secure Enclave.** The simulator has none; `kSecAttrAccessControl` items are
  enforced by the simulated LocalAuthentication only.
- **A new biometric enrollment invalidating `.biometryCurrentSet` items.** On
  the simulator, unenroll and enroll left the PIN wallet's biometric item
  readable (the read did not fail as `keyLost`).
- **`ThisDeviceOnly` items and real backups.** No encrypted iTunes or iCloud
  backup and restore runs on a simulator: whether a restore to the same phone
  brings the items back (7a), and that the data root stays out of backups
  (`NSURLIsExcludedFromBackupKey` reads back as set on the simulator).
- **Reads while the phone is locked** (`errSecInteractionNotAllowed`, item 3).
- **The boot clock.** `kern.bootsessionuuid` reads on the simulator because
  the process asks the Mac's kernel. Apple removed it from the iOS app sandbox
  in iOS 18 (Apple DTS on the Developer Forums, thread 774658: it "was never
  considered API"). The clock no longer reads it ("Attempts" above): waits and
  Auto-Lock take `CLOCK_MONOTONIC` alone; what a device must still show is that
  a wait counts across sleep and a reboot never shortens it. `CLOCK_MONOTONIC` counts time asleep on Darwin
  (`clock_gettime(3)`: it "will continue to increment while the system is
  asleep"; `CLOCK_UPTIME_RAW`, like `mach_absolute_time`, does not).
- **Third-party keyboards.** `application(_:shouldAllowExtensionPointIdentifier:)`
  refuses them app-wide; a simulator has none installed to prove it.

### After a tao or Tauri upgrade (iOS)

The plugin adds methods to tao's Objective-C classes at start, by name; a rename upstream turns
them off. After any tao, wry or Tauri upgrade, launch a debug build on a simulator and check the
log (a debug build stops at an assertion instead):

- `dw-device: keyboard extensions refused by AppDelegate` (Cover.swift: third-party keyboards
  refused); a release build logs `KEYBOARD EXTENSIONS NOT REFUSED: …` on every start if not;
- quick actions from the Home screen still open Send, Receive and Scan (DevicePlugin.swift
  `installQuickActions`, on `AppDelegate` and `TaoSceneDelegate`).

### App PIN items (iOS)

Built and run on iOS 27.0 Simulators (December 2026): create with a PIN and
Face ID or Touch ID, unlock by biometric match and by PIN after a non-match,
wrong PINs and their waits across a kill and relaunch, Change PIN, PIN to
passphrase and back, the install mark (7a) and reinstall over old items (9).
Verdicts: 1, 2, 5, 7, 9 and 10 shown on the simulator; 6 shown for the
simulator only (its process reads the Mac's kernel; see "What a simulator
cannot prove"); 7a fixed with the install mark; 8 decided (no Secure Enclave
wrap); 3 and 4 need a real iPhone. The original checklist:

1. A `dw-pin-` or `dw-pinstate-` put stores a generic password with
   `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, no `kSecAttrAccessControl`, not
   synchronizable, and never shows a prompt (no `LAContext`, no Face ID usage).
2. A rewrite of the same label (every counted attempt rewrites `dw-pinstate-`) goes through
   `SecItemUpdate` and returns only once the item is written; `errSecItemNotFound` falls back to
   `SecItemAdd`. Kill the app right after a wrong PIN and check the count held.
3. While the phone is locked, a read returns `errSecInteractionNotAllowed`; check it maps to
   `unavailable` (no item removed, no attempt counted), not `keyLost`.
4. `dw-biounlock-pin-` items take the biometric path (`.biometryCurrentSet`); a new enrollment must
   make the read fail as `keyLost`, which removes the item and answers
   `app.pin_biometric_changed`. Same open question as above on `errSecAuthFailed`.
5. `NSFaceIDUsageDescription` is present (the PIN wallet's Face ID unlock uses it).
6. The boot clock: `clock_gettime(CLOCK_MONOTONIC)` must keep counting while the phone sleeps
   (Darwin's does; `CLOCK_UPTIME_RAW` would not); no boot id is read. Check the wait after a
   lock/sleep of several minutes reads as elapsed, and that a reboot never shortens it.
7. `maxSecret` is 128: the seal is 77 or 78 bytes; the transfer channel's limit matches the Rust side.
7a. Same-device restore (the backup row of the threat model): the install mark is in
    (`device_unlock.rs` `install_mark`, `pin_unlock.rs` `bind_record`/`unbind_record`; tests
    `a_record_restored_without_its_install_mark_reads_as_tampering`,
    `a_record_from_before_the_install_mark_is_kept_and_bound`). On a device: make an encrypted
    backup, fail three PINs, restore the backup to the same iPhone, and check the lock screen shows
    the tampered wait (21.6 h), not three free tries; check `isExcludedFromBackup` reads true on
    `<data dir>/pin-install-mark` (the Simulator shows the
    `com.apple.metadata:com_apple_backup_excludeItem` attribute on it after the rename); check
    "Offload App" and reinstalling it keep `pin-install-mark` (an offload that dropped it would read
    as tampering).
8. No Secure Enclave wrap, decided: the seal stays a `ThisDeviceOnly` Keychain item. Its class
   key is already wrapped by the device's hardware UID key, so a Keychain copied off the phone
   reads as nothing; an attacker who can read it on the phone (a jailbreak, code in the app) could
   call an SE key with no access control just the same, unwrap once and guess offline. A wrap adds
   a dependency and changes nothing for either attacker. What would help is the 1.x hardening in
   the malware row: an SE key used once per guess (ECDH over Argon2(PIN)), so guesses stay online
   on this phone; it needs a real-device spike for its cost per guess.
9. Keychain items survive an uninstall: a reinstall with an old `dw-pin-` item and no vault must
   show "no wallet", and a create must write new labels (the index files are app data and go with
   the uninstall).
10. The simulator: Keychain and the PIN path work; Face ID enrollment toggles through
    Features → Face ID. Run the attempts/waits/cap and the enrollment change on a real device too.
