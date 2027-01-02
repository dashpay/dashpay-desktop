# U-04: Settings and Options, Security, Wallets, About, backups, imports and exports (Tauri)

ROADMAP U-04 for the Tauri renderer. Settings is one route (`settings`, ⌘/Ctrl+,) with seven tabs:
**General · Security · Wallets · CoinJoin · Backups · Advanced · About**. It merges dash-qt's Options dialog (QT-135…141), its
Settings and File menus' wallet actions (QT-015/016, QT-101…117) and the iOS Settings, Security and
Wallets screens (IOS-104…111) into the mobile information architecture (DASHPAY §4, R11; UX-SPEC §4.12,
§4.13, §4.17, §4.18). As in U-02 and U-03, every engine call goes through dw-app's generated commands
(E0-13). U-04 adds two commands of the app's own, `ui_settings` and `set_ui_settings` (D2), and no engine
call. A row the engine or the shell cannot serve yet shows as **not yet**: it names the task that brings
it (ROADMAP §0) and is never stubbed.

| Part | Where |
|---|---|
| View models (no React) | `apps/desktop/src/settings/{prefs,options,security,wallets,files,autoLock}.ts` |
| Their tests (by parity ID) | `apps/desktop/src/settings/*.test.ts` |
| Screens | `src/screens/settings/{SettingsPage,General,Security,Wallets,Backups,About}.tsx` and their sheets |
| UI settings file | dw-app `api/app.rs` (`ui_settings`, `set_ui_settings`), `<data root>/settings.json` |
| Fixture handlers | `src/fixture/settings.ts` (wallet lifecycle, backups, imports, exports, vault credential changes, UI settings) |
| Playwright | `e2e/settings.spec.ts` (flows, axe, light and dark, Chromium and WebKit), `e2e/visual.spec.ts` (baselines) |
| Real app on dashd regtest (T1) | `e2e-tauri/settings.ts`, `scripts/e2e-tauri-settings.sh` (`pnpm e2e:tauri:settings`) |

## Screen inventory

Each row says what it binds to. "not yet (X)" rows show the row with the reason and the owning task X.
The QT and IOS rows keep their status in `docs/parity.md` (D20).

### General (QT-135…141, QT-075, IOS-104/105/106, QT-020/036/039)

| Row | Binds to | Parity |
|---|---|---|
| Appearance: System / Light / Dark | `set_ui_settings.theme` (D2, D3) | QT-140 |
| Unit to show amounts in: DASH / mDASH / μDASH / duffs | `set_ui_settings.unit`; every amount on screen and typed in Pay (D4) | QT-139, QT-152 |
| Decimal digits (2–8) | `set_ui_settings.decimalDigits`; Home's hero and breakdown (UX-SPEC §5.2) | QT-020, QT-036 |
| Subtract fee from amount by default | `set_ui_settings.subtractFeeByDefault`; Pay ▸ To an address starts with it (D5) | QT-137 |
| Enable dust attack protection, threshold 1–1,000,000 duffs | `dustProtection`, `setDustProtection` | QT-075 |
| Network: the window's network and data directory | `launchInfo.network`, `nodeInfo.dataDir` | QT-002 |
| Switch network | **not yet (U-04b, D6)** | IOS-106 |
| User Interface language | **not yet (MP-14)**: English only | QT-139, IOS-118 |
| Local currency | **not yet (MP-01)** | IOS-104 |
| Notifications | **not yet (DP2-09 for DashPay, W-02 for Windows toasts)** | IOS-105, QT-033 |
| Start on system login, tray behaviour | **not yet (W-02 / PK)**, the tray is U-01's | QT-136 |
| SOCKS5 proxy, Tor | **not yet**: the engine has no proxy setting (D7) | QT-138 |
| Not applicable to this wallet (SPV) | an info note listing dash-qt's node-only options | QT-136, QT-138 |
| Reset Options | resets the UI settings file to its defaults after a confirmation (D8) | QT-141 |

### Security (UX-SPEC §4.13, IOS-108/015/016/011/109, QT-111/113)

| Row | Binds to | Parity |
|---|---|---|
| Wallet encryption: Encrypted / Not encrypted | `lockStatus.encrypted` | QT-111 |
| Encrypt wallet… (unencrypted vault) | `authorize(changeCredential, null, unencrypted)`, `encryptVault` (D9) | QT-111 |
| Change passphrase… | `changePassphrase(old, new)` under the lockout policy (D10) | QT-111, IOS-108 |
| Show recovery phrase… | U-02's sheet (`dialog: "recoveryPhrase"`) | QT-113, IOS-108 |
| Touch ID / Windows Hello quick unlock | `quickUnlockProvider`, `enrollQuickUnlock`, `removeQuickUnlock` (D11) | IOS-011 |
| Auto lock: Never, 1 minute, 5 minutes, 1 hour, 24 hours | renderer inactivity timer → `lock` (D12) | IOS-015 |
| Ask for authentication for every payment (off: the signing window), and the spending limit | `paymentAuthentication`, `setPaymentAuthentication(on, changeCredential grant)`; `quickUnlockPolicy`, `setQuickUnlockSpendLimit` (D13) | IOS-016 |
| Autohide balance | `set_ui_settings.autohideBalance`: discreet mode at launch (D14) | IOS-020, IOS-108 |
| Hide PIN key presses (a phone's PIN wallet) | `set_ui_settings.hidePinPresses`: no PIN pad draws a pressed key, for a recording the phone is not told of (iPhone Mirroring recorded on the Mac); while iOS says the screen is captured none is drawn either way | |
| Forgot passphrase? | U-02's `ForgotPassphraseSheet` (D15) | IOS-014 |
| Wipe wallet… | typed sentence, `authorize(wipe)` + `removeWallet` per wallet, `destroyVault` (D16) | IOS-109 |

### Wallets (UX-SPEC §4.17, IOS-110/111, QT-101/114)

| Row | Binds to | Parity |
|---|---|---|
| List: name, id, Open / Closed, watch-only, Open at startup | `walletLoadStates`, `listWallets`, `setLoadOnStartup` (D17) | QT-101, IOS-110 |
| Add wallet… | U-02's onboarding (`ui.onboarding`) | QT-102, IOS-110 |
| Add watch-only wallet… (xpub) | `importWatchOnly` | QT-114 |
| Open / Close | `loadWallet` / `unloadWallet` with the startup list (D17) | QT-101 |
| Rename… | `renameWallet` (1–64 characters) | IOS-110 |
| Show recovery phrase… | U-02's sheet for that wallet | IOS-110 |
| Extended public key… (QR, Copy) | `accountXpub(walletId, 0)`, `qrMatrix` | IOS-111 |
| Remove… | `authorize(wipe, walletId)`, `removeWallet` (D18) | IOS-110 |

### Backups (QT-106…108, QT-110, QT-116)

| Row | Binds to | Parity |
|---|---|---|
| Back up a wallet… | `backupWallet(walletId, <backup directory>/<name>-<time>.dwbackup, passphrase \| null)` (D19) | QT-110 |
| Automatic backups to keep (0–10), their folder, the list | `backupPolicy`, `setBackupPolicy`, `automaticBackups(null)`, `backupDirectory` | QT-116 |
| Show folder | **not yet**: the app has no opener (U-03 D15); the path has Copy (D19) | QT-116 |
| Import a wallet file… (`.dwbackup`, `dumpwallet`, `wallet.dat`) | `inspectWalletFile` → `restoreBackup` / `importDumpWallet` / `importWalletDat` (D19, D21) | QT-106, QT-107, QT-110 |
| Import keys… (HD seed hex, xprv, `listdescriptors true`) | `importKeyMaterial` | QT-108 |

### Advanced (QT-109)

| Row | Binds to | Parity |
|---|---|---|
| Export for Dash Core… (`dumpwallet` file, `importdescriptors` JSON, `wallet.dat`) | `coreMnemonicCompatibility`, `authorize(revealSecret)`, `exportForCore` (D19) | QT-109 |

### About (QT-018, QT-153, IOS-107)

| Row | Binds to | Parity |
|---|---|---|
| Version, engine version, network, data directory, backup folder | `launchInfo`, `nodeInfo.dataDir`, `backupDirectory` | QT-153, IOS-107 |
| Command-line options | **not yet**: dw-app prints them with `--help`; no command returns them (D22) | QT-018 |
| Support, GitHub, log export | **not yet (U-05 Tools, IOS-112)**: no opener (U-03 D15) | IOS-107, IOS-112 |

Help ▸ About keeps U-01's small About sheet.

## Slice plan

1. This document.
2. The UI settings file: dw-app `ui_settings` / `set_ui_settings`, the theme at launch, bindings, fixture, `settings/prefs.ts`.
3. The Settings route with its tabs; General (with Reset Options) and About; `NOT_YET.settings` removed.
4. Security: encrypt, change passphrase, payment authentication, auto lock, autohide, Forgot, Wipe.
5. Wallets: list, open/close, startup, rename, remove, xpub, watch-only, add.
6. Backups: back up, automatic backups, import a file, import keys. Advanced: export for Dash Core.
7. The display unit and decimal digits everywhere; subtract fee by default in Pay.
8. Playwright flows, axe and visual baselines; T1 on regtest; evidence and the test map.

## D-rows

| # | Decision | Why |
|---|---|---|
| D1 | Settings is one route with five tabs (General, Security, Wallets, Backups, About), tabs as U-01's Tools page has them (WAI-ARIA tabs). The tab lives in the shell store (`ui.settingsTab`), so a menu or test can open one. U-02 D23's Wallet card became the Wallets tab: its two buttons keep their test ids `settings-add-wallet` and `settings-recovery-phrase` (T1 presses them). `NOT_YET.settings` is removed. | UX-SPEC §4.12 draws a settings window with toolbar tabs; the Tauri shell has one window, and its routes are pages (U-01 D10). Each tab is a page of `MenuCard`s (C11). |
| D2 | UI settings live in `<data root>/settings.json`, owned by dw-app: `ui_settings` reads it (a missing or unreadable file reads as the defaults), `set_ui_settings` validates and writes it atomically (a temporary file renamed over it). Fields: `theme` (`null` = System), `unit`, `decimalDigits` (2–8), `autohideBalance`, `autoLockSecs` (`null` = Never), `subtractFeeByDefault`. One file for the data root, not per network. Not in `localStorage`. | The Swift host kept them in `settings.json` (m1-swift `SettingsProviding`); the window's state is already `<data root>/window-state.json`. The webview's storage is shared by every data root and survives none of the data root's moves, and T1's fresh data roots would read an earlier run's settings. Display settings are a person's, not a network's. |
| D3 | The theme: `--theme` (tests, the self-test) wins; otherwise the file's. dw-app sets the native window's theme from it at launch and again when `set_ui_settings` changes it, so the title bar follows the page. | The window chrome is native; the page alone would leave a light title bar over a dark page. |
| D4 | The display unit applies to every amount the renderer formats (`format/amount.ts` takes a unit, `useDisplay()` gives the screens the unit and its name), to Pay's amount field (typed in the display unit, parsed by dw-units' `parseAmount(text, unit)`) and to Max. Coin control's fee rate stays DASH/kB, as dash-qt's. The decimal digits apply to Home's hero and breakdown (UX-SPEC §5.2), everything else keeps its unit's full or compact decimals. | QT-139/152: dash-qt's unit is everywhere at once; a unit that changed some amounts would mislabel the rest. |
| D5 | "Subtract fee from amount by default" sets the box's initial state of each new Pay form; Max still turns it on (U-03 D8). dash-qt's other Wallet-tab options are not built: coin control is U-03's collapsed Advanced disclosure (U-03 D7), PSBT controls come with U-05, "Keep custom change address" has no engine setting. "Spend unconfirmed change" became "Spend unconfirmed funds" (QT-065; owner ruling 2026-12-12): on by default, a normal payment spends the wallet's own Dash still confirming (its change, its unshields) once the confirmed Dash falls short; a payment someone else sent stays "still confirming" until it is locked or mined, as in Dash Core. | QT-137's options where they mean something on this wallet; no setting that changes nothing. |
| D6 | Switching networks is **not yet** (follow-up U-04b). General shows the window's network and data directory, and how to open another: launch DashPay Desktop with `--network`. | E0-13 D9: the launch flags (DAPI, SPV peers, the quorum service, CA) are the launch network's trust settings; `openNetwork` on another network would carry them over. A switch needs dw-app to scope those flags to their network and remember the last network for the next launch, and the renderer to drop every query and store keyed to the old one. That is a task of its own, not a Settings row. |
| D7 | Rows with no engine or shell support are listed with "Not available yet" and their owning task: language (MP-14), local currency (MP-01), notifications (DP2-09, W-02), start on login and the tray options (W-02, PK), the proxy (no engine setting; follow-up). An info note lists dash-qt's node-only options as not applicable to an SPV wallet (UX-SPEC §4.12). | ROADMAP §0 and the brief: a row that does nothing must say so, and say who brings it. |
| D8 | Reset Options asks first (dash-qt's "Confirm options reset", without "Client will be shut down"), then writes the defaults. The file holds nothing else, so no backup copy is kept and no restart is needed: the settings apply at once. Dust protection is the engine's, not the file's, and is not reset. | dash-qt quits because its options apply at start-up; ours apply live. |
| D9 | Encrypt wallet (QT-111) on an unencrypted vault: dash-qt's warning ("If you encrypt your wallet and lose your passphrase, you will LOSE ALL OF YOUR DASH!"), the new passphrase twice (U-02's `NewPassphraseForm`, QT-111 rules), then `authorize(changeCredential, null, unencrypted)` and `encryptVault`. The vault ends locked (the engine revokes every lease), so the lock screen follows; the sheet says so when it is unlocked again. | The engine's rule: encrypting needs a `changeCredential` grant and leaves the vault locked. |
| D10 | Change passphrase: one form with the current passphrase and the new one twice, as dash-qt's dialog. The new one is checked first (equal, not empty, at most 1024 characters); then `changePassphrase(old, new)` runs as one `LockModel.attempt` (U-02 D12): a wrong current passphrase counts a failure, shows the attempts left and the wait, and stops at eight. Every field is cleared after each submit. | dw-vault counts a failure on every passphrase check. |
| D11 | Quick unlock requires an unlocked encrypted vault, a passphrase-issued credential-change grant and confirmation on the device. Without a provider show the reason, but keep existing enrollment removable. Changing the passphrase turns it off. Payments uses one limit (D13): per device confirmation including fees, cumulative for the passphrase signing window. | The provider returns status, never a key. Unavailable, canceled and stale prompts leave the passphrase available. |
| D12 | Auto lock (IOS-015): Never (default), 1 minute, 5 minutes, 1 hour, 24 hours; iOS's "Immediately" is left out (a desktop window has no background state to lock on). The timer runs in the renderer (`settings/autoLock.ts`), is armed only while an encrypted vault holds its key (`unlocked` or `unlockedMixingOnly`), restarts on keyboard, pointer and wheel input in the window, and on expiry calls `lock` (the Lock button's call) and says "Locked automatically.". A screen showing a flow's progress is not activity. | E0-04 §4.8: auto lock is `lock_vault`, armed only while the key is held; Q23. The engine's own relock timer (`unlockFor`) counts from the unlock, not from the last input. |
| D13 | Ask for my passphrase for every payment: the toggle reads `paymentAuthentication`; changing it either way asks for the passphrase (`LockModel.attempt` over `authorize(changeCredential)`) and calls `setPaymentAuthentication(on, grant)`. On an unencrypted vault it is off and disabled, with "Encrypt the wallet first." *Amended for the signing window (#173 item 7):* off is the signing window, not "never ask": for five minutes after a passphrase unlock, payments that add up to no more than the sealed spending limit need no passphrase (DESIGN-opus §1.8). An encrypted vault this build creates starts off (on the window) unless storing that default failed, when it asks every time; so does a vault with no stored choice, and one encrypted after it was made without a passphrase. The spending limit is its own selector in the Payments card (`setQuickUnlockSpendLimit`, a `changeCredential` grant). Turning the setting on, or lowering the limit, ends the open window. | E0-13 D11: the engine stores and enforces it per vault and takes a `changeCredential` grant for a change; `vault.not_encrypted` otherwise. |
| D14 | Autohide balance (IOS-020): discreet mode is on when the app starts. The toolbar's Discreet toggle still shows and hides at will; it does not change the setting. | iOS: "Autohide balance" hides the balance on every launch. |
| D15 | Forgot passphrase? opens U-02's sheet (`ui.forgotPassphrase`) from Security as from the lock screen, shown only when the vault is encrypted and holds a wallet's secrets (U-02 D11). | One flow, one sheet. |
| D16 | Wipe wallet (IOS-109): a sheet that says what is deleted (iOS's "Delete All Wallets?" text), asks for iOS's sentence typed exactly, then the passphrase (encrypted vault). Every closed wallet is opened first, before any removal, as the engine removes only loaded wallets (D26). The wallets come from `walletLoadStates` only (D32). Then for every registered wallet it issues a `wipe` grant and calls `removeWallet`, then `destroyVault`. The passphrase stays in the model only until the wipe ends. A failed removal stops before the vault is destroyed and says which wallet. Afterwards the network has no wallet, so onboarding opens (U-02 D1) once the sheet closes (D33). | Swift `SecurityViewModel.wipe` and its tests; `destroyVault` refuses a vault that still holds secrets (`vault.not_empty`). |
| D17 | Wallets list: every registered wallet from `walletLoadStates` in creation order, with `listWallets`' facts (watch-only, recovery phrase) for the open ones. Open adds the wallet to the startup list and Close removes it, as dash-qt's File menu does (QT-101); the toggle sets it alone. Closing the last open wallet is disabled ("Open another wallet first"): with no wallet loaded the shell would start onboarding (U-02 D1), and dash-qt's "No wallet loaded" panel is not part of the mobile layout. If `walletLoadStates` is not available, the list falls back to the open wallets without Open/Close (Swift `IOS110_listFallsBack…`). | QT-101, IOS-110; the empty-network rule stays U-02's. |
| D18 | Remove wallet: iOS's confirmation ("Remove the wallet … from this computer? Its keys are deleted…"), the passphrase (`LockModel.attempt` over `authorize(wipe, walletId)`), then `removeWallet`. The window's wallet falls back to the first; removing the last wallet opens onboarding. | IOS-110; the engine needs a `wipe` grant. |
| D19 | Files without a file chooser. The app has no native file dialog (no dialog plugin; adding one is a new dependency and a permission, follow-up BL "native file chooser" for U-04 and U-05's PSBT). Until then: backups and exports are written into the network's backup folder (`backupDirectory`) under a generated name (`<wallet name>-YYYY-MM-DD-HH-MM-SS.dwbackup`, `…-dumpwallet.txt`, `…-descriptors.json`; names reduced to letters, digits, `-` and `_`), and the result shows the full path with Copy. Imports take a path typed or pasted into a field. The engine never writes over an existing file (`backup.destination_unwritable`, `compat.destination_unwritable`); the seconds in the name keep two backups in one minute apart. *Amended for dialog-bound paths:* `restoreBackup`, `readBackupHeader`, `inspectWalletFile`, `importDumpWallet` and `importWalletDat` refuse arbitrary renderer-supplied paths (`invalid_argument`). They accept only a path the user chose through the native open dialog (`chooseFilePath`, with `walletFile` for imports and `walletFile` or `walletBackup` for restores/headers/inspect), or — for restores, headers and inspect — a regular non-symlink backup file already listed or written by the app in its own backup directory (`automaticBackups`, `backupWallet`). Desktop import and file-restore screens keep the typed/pasted path field: if the submitted path is already chosen or listed, inspection goes straight through; otherwise the renderer opens the native open dialog starting at the typed path or its folder, and the file confirmed in the OS dialog becomes the chosen path. Chosen paths are preserved verbatim (including trailing spaces in file names) rather than trimmed. | dash-qt asks where to save; a fixed folder is the honest subset that works on all three OSes today. With the native dialog in place, a renderer-supplied path is never trusted on its own; confirming a typed or pasted path in the OS dialog keeps typing and pasting ergonomic without letting the renderer probe or import unchosen files. |
| D20 | `docs/parity.md` is left as it is (U-01 D17, U-03 D20): it measures the Swift apps; the Tauri re-baseline moves the rows. The tests below map each row to its TypeScript test by parity ID. | One re-baseline pass, not a row per task. |
| D21 | Import a wallet file reads what the file is (`inspectWalletFile`, from its content) and goes on by kind: a `.dwbackup` asks for its passphrase and restores (`restoreBackup`); a `dumpwallet` file imports (`importDumpWallet`), with the labels imported and the loose keys left out reported; a SQLite `wallet.dat` asks for its passphrase when encrypted (`importWalletDat`); a Berkeley DB `wallet.dat` says to use `dumpwallet` instead; a PSBT says to open it in Tools ▸ PSBT (U-05); anything else is unknown. A file of another network is refused before any import. Errors show copy by code (U-02 D16). | Swift `WalletManagementViewModel.importFile`; dash-qt's import dialogs. |
| D22 | Command-line options (QT-018) are not shown: dw-app prints them for `--help`, and no command returns them. A copy in the renderer would drift. Follow-up: a `launch_usage` command. | No second source of truth. |
| D23 | Every amount field is typed in the display unit, not only Pay's: Receive's request amount and Activity's minimum amount too (dash-qt's `BitcoinAmountField` follows the unit everywhere). The refusal names the unit ("Enter an amount in mDASH, for example 0.25."). The status bar's unit name follows it as well. A form keeps its text when the unit changes; the text is parsed again in the new unit (Settings is another route, so an open form is gone by then). Coin control's custom fee rate stays DASH/kB (D4). | QT-139/152: one unit everywhere, typed and shown. |
| D24 | Display settings are written one at a time, in the order they were made, and each builds on the value the previous save asked for, not on the store (which changes only when dw-app answers). A save that fails leaves the store at the last value dw-app wrote. | T1 lost a unit change: three quick changes each sent the whole file from a store that had not caught up, so the third wrote the first one back. `QT020_aChangeMadeBeforeTheLastSaveAnsweredIsKept`. |
| D25 | *Superseded by D33 (review r1-Sol #4).* Onboarding opened as soon as the last wallet was removed, so the wipe's final `destroyVault` ran behind it and a failure there was hidden. | Kept for the record: deferring it was not accepted. |
| D26 | Remove is disabled for the last open wallet while another wallet is closed ("Open another wallet first to remove this one"). Removing it would empty the wallet list, so onboarding would open with no Cancel, and the closed wallet (off the startup list since Close, D17) could not be reached until a new wallet was made. With no closed wallet, the last wallet can be removed and onboarding opens as U-02 D1 says. The wipe follows the same rule: it opens every closed wallet before its first removal, so a wallet that fails to open stops the wipe with nothing deleted. | D17's rule for Close, which Remove would otherwise get around (found by review). `QT101_theLastOpenWalletCannotBeRemovedWhileAnotherIsClosed`, `IOS109_aClosedWalletThatCannotOpenStopsTheWipeBeforeAnyRemoval`. |
| D27 | The wipe deletes what the engine holds (wallets, vault), not the files in the backup folder: automatic and manual `.dwbackup` files and Dash Core exports stay. The sheet says so under iOS's text, naming the folder (`backupDirectory`), and that an export holds private keys in plain text. A stopped wipe says which wallets before the failing one were already removed. Follow-up (U-04): an opt-in "also delete the backup folder" step, once the engine has a command for it. | dash-qt and iOS keep no backup folder of their own, so their texts do not cover it. A renderer-side delete would need a file-system permission. |
| D28 | The automatic backups list is read again each time the Backups tab shows, not kept until a change. The engine writes an automatic backup on a background task after an import or a restore and sends no event when it is written (`walletCreated` comes before it). Follow-up (engine): a "backup written" event, so an open tab updates as well. | Reading on show is the honest subset: the list is short and local. |
| D29 | Launch reads the display settings (`ui_settings`) before the first render, as it reads `launch_info`, so the first frame has the saved appearance and "Hide balances" (D3, D14). The fixture's `?delay=` stands for a slow engine and does not hold either read. dw-app answers both from memory and `settings.json`, without the engine. | The gate's `loading` scenario waited for a splash that never rendered: the fixture held `ui_settings` for the delay, which dw-app never does. |
| D30 | Backups to keep (QT-110): a count that deletes files asks first. `set_backup_policy` deletes each wallet's automatic backups beyond the new count at once, and 0 deletes every one, so the choice opens "Delete automatic backups?". The sheet says how many backups go and from which folder, counted from the automatic list as the engine prunes it (`deletedByKeep`: each wallet keeps its newest). Cancel, which has the focus, keeps everything. Since D42 every lower count asks, whatever the list shows; a count that is not lower is saved at once. While the list is unknown or still being read again (D28), the question has no number (Opus re-check). Not done: a separate "off" that keeps the existing files. The engine has one setting that both stops new backups and prunes, and a second mode would need a new engine command. The question names the deletion instead. | Review r1-Sol #1. `QT110_aLowerCountSaysHowManyListedBackupsItDeletes`, `QT110_theQuestionNamesWhatGoesAndWhatTheListMayMiss`; e2e `QT116_automaticBackupsListAndKeep` (Cancel keeps the list; the confirm deletes it), `QT116_aListStillBeingReadAsksBeforeALowerCount`. |
| D31 | A sheet that started a destructive or secret-writing action stays open until the action ends: Remove wallet, Export for Dash Core and Payments (payment authentication). Its close button and Escape do nothing while the passphrase is checked (`authorize`) or the action runs (`busy`; on an unencrypted vault as well). Each model also checks an epoch after authorization (D37): `cancel()` when the sheet unmounts anyway, `dispose()` when Payments unmounts, and a round per question. The lock screen draws over the shell and keeps the sheets mounted; a menu command or a link could unmount them, and for the wipe sheet D38 refuses those. A late grant then changes nothing and is revoked. Once a removal or a wipe has begun, it runs to its end or its first failure. | Review r1-Sol #2. `IOS110_aClosedSheetRemovesNothing`, `QT109_aClosedSheetWritesNoKeys`, `IOS016_theQuestionStaysWhileThePassphraseIsChecked`, `IOS109_aClosedSheetDuringThePassphraseDeletesNothing`; e2e `IOS110_removeCannotCloseWhileThePassphraseIsChecked`, `IOS016_theQuestionCannotCloseWhileThePassphraseIsChecked` (the fixture holds `authorize`). |
| D32 | The wipe works only from `walletLoadStates`, the list of every registered wallet. If it cannot be read, the wipe stops before the passphrase with "The list of every wallet could not be read: … Nothing was deleted." The `listWallets` fallback of the Wallets tab (D17) shows only the open wallets: a wipe built on it would delete those, keep the closed ones and fail at the vault. | Review r1-Sol #3. `IOS109_aWipeNeedsTheListOfEveryWallet`. |
| D33 | Onboarding stays closed while the wipe sheet is open (`ui.wiping`, set by the sheet while mounted). The last removal empties the wallet list before the vault is deleted, so a failure there shows on the sheet instead of under onboarding. The wipe is done only once `destroyVault` answers noVault (D43). Otherwise it stops with "Every wallet was removed, but the vault could not be fully deleted: … Try again. If you close this instead, part of it may stay on this computer, and a wallet you add next may be kept under the old passphrase." (D45) Try again asks for the passphrase and deletes what is left (here only the vault). Onboarding opens when the sheet closes: on done, or when the user closes a stopped sheet, having read why and what closing leads to (D39). Supersedes D25. | Review r1-Sol #4. `IOS109_aVaultThatCannotBeDeletedStopsTheWipeAndATryAgainFinishesIt`, `IOS109_theWipeIsDoneOnlyWhenTheDeletionAnswersNoVault`; e2e `IOS009_aVaultThatCannotBeDeletedIsSaidNotCoveredByOnboarding`. T1 (real engine): a directory where dw-vault's `remove_all` expects a replaced copy makes the deletion fail. The sheet says so with no onboarding; Try again after the blocker is gone ends in onboarding and noVault. |
| D34 | The deletion texts say how each kind of wallet comes back. A wallet that spends comes back from its recovery phrase, from a backup you kept, or from the file or keys it was added with. No export for Dash Core is named: DashPay does not open every kind of it. A watch-only wallet comes back from its extended public key. iOS's typed sentence stays word for word. The note that kept exports hold private keys in plain text stays (D27). | Review r1-Sol #5. `IOS109_theWarningSaysHowEachKindOfWalletComesBack`, `IOS110_theQuestionSaysHowTheWalletComesBack`. |
| D35 | No destructive or secret-writing button takes the focus when its step opens: Remove wallet, Delete everything and Export on an unencrypted vault. The sheet's first control (Close) has it, so Enter right after opening deletes nothing. The Remove sheet re-runs its focus once it knows whether the vault is encrypted (`focusKey`). | Review r1-Sol #6. e2e `IOS009_IOS110_destructiveConfirmationsTakeNoFocus`. |
| D36 | A setting's control shows the choice while it is saved, not dw-app's or the engine's last answer. The prefs hook keeps the changes still out as an overlay over the saved settings (`settledPending` drops a key once its own save answers, not a later change of it), and the dust switch keeps its click until `set_dust_protection` answers, disabled meanwhile so two answers cannot cross. Not done: tagging each prefs save. A, B, A in quick succession shows B for a moment, until the third answer arrives. Writes are chained, so they answer in order and it settles on A (Opus re-check nit). A controlled checkbox that followed only the saved value snapped back on click whenever the answer came after the next render. | Found by the gate on `51b950f6`: `QT075_dustProtectionKeepsItsThresholdInRange` failed "Clicking the checkbox did not change its state", 3 of 10 runs alone at load ~53. A real race, not a load flake: a held answer fails it every time. `QT020_aChoiceShowsUntilItsOwnSaveAnswers`; e2e `QT075_theSwitchMovesBeforeTheEngineAnswers`, `IOS020_theSwitchMovesBeforeTheSettingIsSaved` (the fixture holds the save; the dust switch is disabled meanwhile). |
| D37 | The cancel in Remove wallet, Export for Dash Core and the wipe is an epoch, not a flag: `cancel()` moves it on, and an action stops after authorization only if the epoch moved since the action began. React's StrictMode runs each effect's cleanup once and mounts the same model again in a development build, so a one-way flag stopped every remove, export and wipe there after the passphrase. Payments already used a round per question. | Opus re-check of `51b950f6` (Major). Playwright runs the production build, so only the models' tests see it: `IOS110_aSheetMountedAgainStillRemoves`, `QT109_aSheetMountedAgainStillExports`, `IOS109_aSheetMountedAgainStillWipes`. |
| D38 | While the wipe sheet is open, menu and tray commands other than Lock and Hide balances do nothing, and a link is not opened ("The link was not opened: close “Delete all wallet data?” first"). A route change would unmount the sheet in the middle of a wipe; the last removal would then open onboarding, and a failure of the vault's deletion would show nowhere. Lock draws over the sheet and keeps it. | Opus re-check (Minor 2): of the two fixes offered, refusing route changes is the one that keeps a stop on screen; a hold owned by the model would keep onboarding closed with nothing to say why. `IOS109_aMenuCommandLeavesThePageInPlace`, `IOS109_aLinkIsNotOpened`; e2e `IOS009_aVaultThatCannotBeDeletedIsSaidNotCoveredByOnboarding` (Ctrl+2 leaves the sheet). |
| D39 | A stopped wipe's sheet stays closable, with Try again focused: Enter retries, and closing is a choice. The vault-kept text says what closing does (D33): part of the vault may stay, and the next wallet may be kept under the old passphrase (D45). A stop ends the wipe's run before it renders, so Close is offered with it. Not done: a stop that can only be left by Try again. If the vault cannot be deleted at all (a broken disk), that would leave no way out. | Opus re-check (Minor 3). `IOS109_aVaultThatCannotBeDeletedStopsTheWipeAndATryAgainFinishesIt` (the text); e2e `IOS009_aVaultThatCannotBeDeletedIsSaidNotCoveredByOnboarding` (Try again has the focus). |
| D40 | Not in this slice: dw-vault's `remove_all` unlinks `vault.dwv` first, then the temp file and the replaced copies. A failure after the first unlink leaves the engine holding the vault in memory (so Try again works and the sheet's text is true of the engine) while the disk is half deleted, possibly with replaced copies of old encrypted secrets left. The order belongs to dw-vault: delete the copies and the temp file first and `vault.dwv` last, so a failure leaves disk and memory in step. Follow-up below. | Opus re-check (Minor 4); a Rust change outside U-04's renderer slice. T1 meets the half-deleted state on purpose: its blocker is a replaced copy. |
| D41 | One wipe at a time: `wipe()` marks itself running before its first engine call (the list of wallets) and redraws the sheet. `busy` covers that state, so Close, Escape and Delete everything are off from the first click. A second click on Delete everything on an unencrypted vault started a second wipe while the first read the list; the sheet could also be closed then. | Opus re-check (Minor 5; the redraw from its second round). `IOS109_aSecondClickStartsNoSecondWipe`; e2e `IOS109_aWipeReadingItsListCannotClose`. |
| D42 | Every count lower than the current one asks before it is saved, even when the list shows nothing to delete (`keepAsks`). The engine writes automatic backups in the background and sends no event for them (D28), so the list can miss a backup the new count prunes. The question states the rule, then an estimate of how many listed backups go; the confirm reads "Delete backups", with no number. D46 rewords both. Not done: a preview the engine checks against its prune; that needs an engine command. | Review r2-Sol #1 (Major). `QT110_everyLowerCountAsksEvenWhenTheListShowsNothingToDelete`, `QT110_theQuestionNamesWhatGoesAndWhatTheListMayMiss`; e2e `QT116_aBackupWrittenAfterTheListWasReadIsNotDeletedWithoutAsking` (Sol's case: three backups, two listed, keep 2). |
| D43 | The wipe is done when `destroyVault`'s own answer reads noVault. A separate `lockStatus` read after the deletion is gone: when that read failed, a deleted vault was reported as kept. An answer that still shows a vault stops the wipe as D33 says. | Review r2-Sol #2 (Major). `IOS109_aFailedStatusReadAfterTheDeletionStillEndsTheWipe`, `IOS109_theWipeIsDoneOnlyWhenTheDeletionAnswersNoVault`. |
| D44 | When a Try again finds no wallet left, the passphrase check is the vault's deletion itself. Only a passphrase refusal (`vault.wrong_passphrase`, `vault.throttled`) stays on the passphrase step, counted as on the lock screen. Any other failure stops the wipe again with the vault-kept text. It used to land on the passphrase step as a bare error, with the explanation gone. | Review r2-Sol #3. `IOS109_aSecondFailedDeletionStopsAgainAndSaysWhy`. |
| D45 | The vault-kept text no longer promises what is on disk. dw-vault deletes the vault file before its older copies (D40), so after a failure the vault may be in the engine's memory only, and after a restart only some copies may be left. The text says the vault "could not be fully deleted", that part of it "may stay on this computer", and that the next wallet "may be kept under the old passphrase". D40 stays a dw-vault follow-up. | Review r2-Sol #4. `IOS109_aVaultThatCannotBeDeletedStopsTheWipeAndATryAgainFinishesIt` (the text); T1 step 8. |
| D46 | The backup question says only what the engine's prune guarantees. Each wallet keeps its newest K automatic backups, counted when the prune runs, and the rest are deleted. "Which ones go is decided then: a backup written since this list was read counts among the newest, so backups shown here can go too." The count from the list is "the list shown counts N of them; there can be more". No listed file is promised to stay: D42's "None of the backups listed here goes" was false whenever a newer backup had pushed a listed one out. | Review r3-Sol (Major). `QT110_theQuestionNamesWhatGoesAndWhatTheListMayMiss`; e2e `QT116_aBackupWrittenAfterTheListWasReadIsNotDeletedWithoutAsking`. Sol's case: two listed, a third written unseen, keep 2. The confirmed prune deletes the oldest listed backup and keeps the new one. The fixture prunes as the engine does (`set_backup_policy`). One vitest run on the r3 tree failed `sentinels.test.ts` while Playwright ran beside it at high load; three full reruns were clean (472/472). |
| D47 | Changing "Backups to keep" deletes no backup and needs no credential. `set_backup_policy` only stores the count; each wallet's next automatic backup prunes that wallet to it, so 0 (off), which makes no backup, deletes none and asks nothing. A lower count above 0 still asks first (D30, D42), and the question says the oldest go at each wallet's next automatic backup. Backups kept while automatic backups are off are pruned at the next backup under the count chosen next, so from Off any count asks unless every wallet in the list has room for that next backup beside those it has (`keepAsks`). A list that is still being read, or whose last read failed, is not known: it asks. So does any count where the present one could not be read again. The question reads "Keep fewer automatic backups?" and its confirm "Keep N": confirming saves the count, it deletes nothing then (revises D42's "Delete backups"). Revises D30's "at once" and "0 deletes every one", and the fixture prunes no more on `set_backup_policy`. dw-vault's `remove_all` (D40, D45) likewise keeps the `vault.dwv.replaced-*` copies a recovery left: they hold other wallets' seeds under an older passphrase, so deleting the vault no longer takes them. The vault status counts them (`replacedVaultCopies`), and when there is one the wipe sheet says, beside what it keeps, that the earlier copy stays on this computer (device) under the old passphrase; with none the sheet is as before. | A setting the renderer can change without the user's credential must not delete what may be the only copy of a seed. `a_lower_backup_count_deletes_nothing_until_the_next_backup` (dw-engine), `test_IOS_109_destroy_keeps_the_vault_a_recovery_replaced` (dw-vault); `QT110_everyLowerCountAsksEvenWhenTheListShowsNothingToDelete`, `QT110_theQuestionNamesWhatGoesAndWhatTheListMayMiss`; e2e `QT116_automaticBackupsListAndKeep`. |

## Follow-ups to file

None of these is in ROADMAP or the backlog yet; the "not yet" rows and D-rows that name them wait
on a manager to file them:

| Follow-up | Rows waiting on it |
|---|---|
| U-04b: switch networks in the app (D6) | General ▸ Switch network; IOS-106 tests not ported |
| Native file chooser, a dialog plugin (D19) | Backups ▸ Show folder; save-as for backups and exports; U-05's PSBT files |
| An engine proxy setting | General ▸ SOCKS5 proxy or Tor (D7) |
| A `launch_usage` command (D22) | About ▸ Command-line options |
| An engine command to delete the backup folder (D27) | an opt-in step of the wipe |
| An engine "automatic backup written" event (D28) | the Backups tab updating while open |
| dw-vault `remove_all`: unlink `vault.dwv` last (D40) | a vault deletion that fails leaving disk and memory in step |

## Deviations from the slice plan

- Slices 3–6 landed as two commits: the view models of Security, Wallets and Backups with their
  tests (`f5b8d393`), then the screens of all five tabs (`3cd4ce8a`). The screens share one
  `SettingsPage`, the `parts.tsx` rows and one CSS section, so one commit per tab would have
  carried half-built shared parts.
- The fixture models the engine's rules that the screens meet (grants, closed wallets, file kinds
  by content, the network of a file, Berkeley DB, an existing destination), not its file formats:
  a "file" is an entry of `World.settings.files` (`src/fixture/settings.ts`). The real formats are
  T1's (a `.dwbackup` and a dumpwallet export written to disk and read back).
- Ending a wipe closes its sheet: the shell has nothing left to stand on, onboarding opens and a
  toast says "All wallet data was deleted." (found by `e2e/settings.spec.ts`: the sheet's own Done
  sat under onboarding and stayed open behind it).

## T1 evidence

2026-10-15, branch `dw/u-04-settings`: app, renderer and harness built at `6ea452ed` (reviews r1-Sol
and r2-Sol with their Opus re-checks, D30–D45). Run on agentbox (Xvfb, WebKitGTK through tauri-driver)
against `dwd-regtest-dashd:24.0.0-rc.2` (compose project `dw-e2e-settings`).
`scripts/e2e-tauri-settings.sh` → PASS, 10 steps:

1. unlock: Wallet 1 holds 1.5 DASH through SPV (funding txid `3af06d10ace04fc8…`)
2. General: Dark, mDASH with 3 digits (Home 1500.000 mtDASH), Pay starts with Subtract fee;
   `ui_settings` agrees
3. Security: a wrong current passphrase is counted, then the passphrase changes (the old one is
   refused afterwards); payment authentication off and on; autohide on
4. Wallets: Everyday renamed; the account tpub makes the watch-only Watcher; Close leaves it
   unloaded and off the startup list
5. Backups: `Everyday-<date>.dwbackup` written; the dumpwallet export is a `# Wallet dump` file
6. relaunch: `settings.json` kept mDASH, 3 digits, Dark and autohide (Home `#.### mtDASH`);
   Watcher stayed closed; the new passphrase unlocks
7. Wallets: Watcher opened again, then removed with the passphrase
8. Wipe, with a directory blocking dw-vault's `remove_all` (D33, D40): every wallet is removed
   (`wallet_load_states` empty), the vault's deletion fails with the storage error, and the sheet
   says so with no onboarding ("Every wallet was removed, but the vault could not be fully
   deleted: Something went wrong (storage). Try again. If you close this instead, part of it may
   stay on this computer, …")
9. Try again, with the blocker gone: onboarding opens, `list_wallets` is empty and `lock_status`
   reads noVault
10. no phrase or passphrase in the data root, the logs or the other output files

Earlier runs: 9 steps passed at `2c599647`, `dc1e6010` and `1a12d176`, and 10 steps at the
`51b950f6` tree, `743b6796` and `faf15deb`. Two runs failed. Step 2 caught the D24 race (a lost unit change). The wipe step read
`lock_status` the moment onboarding opened, before the final `destroyVault` had answered (D25, now D33).

## Ported view-model tests

The Swift `WalletFeatures` and `WalletRuntime` tests of these screens, ported by parity ID
(`apps/desktop/src/settings/*.test.ts`, `src/format/display.test.ts`, vitest; the settings file in
dw-app's `settings.rs`). The screens' flows by the same IDs are `e2e/settings.spec.ts`.

| Swift test | TypeScript (or Rust) test |
|---|---|
| `OptionsViewModelTests.QT135_okAppliesChangedValuesAndCancelReverts` | not ported: each setting saves when it changes (D2), there is no OK or Cancel; e2e `QT135_theAppearanceFollowsTheSettingWithoutALaunchTheme` |
| `OptionsViewModelTests.QT136_mainTabIsHiddenOnMacOSAndAutostartUsesMinAndNetwork` | not ported: start on login is not yet (W-02, PK; D7), e2e `rows without an engine say who brings them` |
| `OptionsViewModelTests.QT137_walletDefaultsAreDashQts` | `options.test.ts` same name; e2e `QT137_subtractFeeByDefaultStartsEachPayForm` |
| `OptionsViewModelTests.QT075_dustProtectionRangeAndEngineCall` | `QT075_dustThresholdIsBetweenOneAndAMillionDuffs`, `QT075_protectionIsSentToTheEngine`; e2e `QT075_theSwitchMovesBeforeTheEngineAnswers` (D36) |
| `OptionsViewModelTests.QT075_dustProtectionNotImplementedIsShownUnavailable` | not ported: the engine implements dust protection; a failed read shows its error (`settings-dust-error`) |
| `OptionsViewModelTests.QT116_automaticBackupsKeepIsSentToTheEngine` | `files.test.ts` `QT116_automaticBackupsAndFolder`, `QT110_aLowerCountSaysHowManyListedBackupsItDeletes`, `QT110_theQuestionNamesWhatGoesAndWhatTheListMayMiss` (D30), `QT110_everyLowerCountAsksEvenWhenTheListShowsNothingToDelete` (D42); e2e `QT116_automaticBackupsListAndKeep`, `QT116_aListStillBeingReadAsksBeforeALowerCount` (D30), `QT116_aBackupWrittenAfterTheListWasReadIsNotDeletedWithoutAsking` (D42) |
| `OptionsViewModelTests.QT138_proxyAcceptsNumericAddressesOnly` | not ported: no proxy setting in the engine (D7) |
| `OptionsViewModelTests.QT139_displayTabOptionsAndLanguageRestart` | `QT139_unitsAreDashQts`; `display.test.ts` `QT139_QT152_everyAmountIsInTheDisplayUnit`; language is not yet (MP-14, D7) |
| `OptionsViewModelTests.IOS104_localCurrencyListIsSearchable` | not ported: local currency is not yet (MP-01, D7) |
| `OptionsViewModelTests.IOS105_enablingNotificationsAsksTheOSOnce` | not ported: notifications are not yet (DP2-09, W-02; D7) |
| `OptionsViewModelTests.QT033_coinJoinPopupsOptionIsKeptInShellSettings` | not ported: CoinJoin's options come with its screen |
| `OptionsViewModelTests.QT141_resetOptionsConfirmsBacksUpAndQuits` | same name (no backup copy, no quit: D8); e2e `QT141_resetOptionsAsksFirst` |
| `SettingsViewModelTests.IOS106_switchNetworkGoesThroughTheLifecycleQueue`, `IOS018_followsLifecycleTransitions`, `switchFailureIsShown` | not ported: switching networks is U-04b (D6) |
| `SettingsViewModelTests.QT020_QT036_QT039_displaySettingsPersistAndClamp` | same name; `display.test.ts` `QT020_QT036_heroAndBreakdownFloorToTheDecimalDigits`; `options.test.ts` `QT020_aChoiceShowsUntilItsOwnSaveAnswers` (D36) |
| `SettingsViewModelTests.themeAndLanguage` | same name |
| `SettingsViewModelTests.QT111_encryptWallet` | `security.test.ts` same name, `QT111_alreadyEncryptedIsRefused`; e2e `QT111_encryptWalletLocksIt` |
| `SettingsViewModelTests.QT111_changePassphrase` | same name, `QT111_aWrongCurrentPassphraseCountsAsAnAttempt`; e2e `QT111_changePassphrase` |
| `SettingsViewModelTests.QT113_revealNeedsAuthorizationFirst` | U-02's `recovery.test.ts` (`IOS108_…`): Settings reuses its sheet |
| `WalletManagementViewModelTests.QT101_closeKeepsDataAndLeavesLoadOnStartup` | `wallets.test.ts` same name, `QT101_theLastOpenWalletCannotBeClosed`, `QT101_theLastOpenWalletCannotBeRemovedWhileAnotherIsClosed` (D26), `QT101_theStartupListIsSetAlone` |
| `WalletManagementViewModelTests.IOS110_listFallsBackToLoadedWalletsWhileLoadStatesAreNotImplemented` | same name |
| `WalletManagementViewModelTests.IOS110_removeNeedsAWipeGrant` | same name, `IOS110_anUnencryptedVaultRemovesWithoutAPassphrase`, `IOS110_renameKeepsTheEnginesRule`, `IOS110_aClosedSheetRemovesNothing` (D31), `IOS110_theQuestionSaysHowTheWalletComesBack` (D34); e2e `IOS110_removeCannotCloseWhileThePassphraseIsChecked`, `IOS009_IOS110_destructiveConfirmationsTakeNoFocus`; `IOS110_aSheetMountedAgainStillRemoves` (D37) |
| `WalletManagementViewModelTests.QT107_dumpwalletImportReportsKeysNotImported` | `files.test.ts` same name, `QT107_aFileOfAnotherNetworkIsRefusedBeforeAnyImport` |
| `WalletManagementViewModelTests.QT106_encryptedWalletDatAsksForItsPassphrase` | same name |
| `WalletManagementViewModelTests.QT106_berkeleyDBSaysWhatToDoInstead` | same name |
| `WalletManagementViewModelTests.QT078_psbtFileIsHandedToThePSBTDialog` | same name (the dialog is U-05's: the import refuses the file and says so) |
| `WalletManagementViewModelTests.QT108_hdSeedHexGoesIntoAZeroingBuffer` | same name, `QT108_theEnginesRefusalIsShownByCode` |
| `WalletManagementViewModelTests.QT114_watchOnlyWalletFromAnXpub` | `wallets.test.ts` same name |
| `WalletManagementViewModelTests.QT110_backupOfAnUnencryptedVaultNeedsAPassphrase` | `files.test.ts` same name, `QT110_backupOfAnEncryptedVaultUsesItsPassphrase` |
| `WalletManagementViewModelTests.QT110_restoringABackupAsksForItsPassphrase` | same name |
| `WalletManagementViewModelTests.QT116_automaticBackupsAndFolder` | same name |
| `WalletManagementViewModelTests.QT109_exportForCoreNeedsARevealGrantAndReportsWarnings` | same name, `QT109_aLockedVaultStillOffersTheExport`, `QT109_aClosedSheetWritesNoKeys` (D31), `QT109_aSheetMountedAgainStillExports` (D37) |
| `WalletManagementViewModelTests.IOS111_xpubWithQRCode` | `wallets.test.ts` same name |
| `WalletManagementViewModelTests.IOS009_existingDataPromptAndDeleteAllWithTypedSentence` | `security.test.ts` same name |
| `SecurityViewModelTests.IOS011_quickUnlockEnrollsWithAChangeCredentialGrantAndDefaultLimit`, `IOS011_quickUnlockIsHiddenWithoutBiometricsOrEncryption`, `IOS016_spendLimitOptionsAreTheIOSOnes` | `e2e/device.spec.ts`, `e2e/settings.spec.ts`, `settings/security.test.ts` |
| `SecurityViewModelTests.IOS015_autoLockDefaultsToNeverAndIsSet` | same name |
| `SecurityViewModelTests.IOS016_requireAuthenticationAndAutohideBalance` | same name, `IOS016_theQuestionStaysWhileThePassphraseIsChecked` (D31); e2e `IOS016_paymentAuthenticationAsksForThePassphrase`, `IOS016_theQuestionCannotCloseWhileThePassphraseIsChecked`, `IOS020_autohideBalanceIsSavedForTheNextStart`; e2e `IOS020_theSwitchMovesBeforeTheSettingIsSaved` (D36) |
| `SecurityViewModelTests.IOS108_revealPhraseOfAChosenWalletRecordsTheBackup` | U-02's `recovery.test.ts` `IOS108_revealPhraseOfAChosenWalletNeedsThePassphrase` (each wallet row opens it for its wallet) |
| `SecurityViewModelTests.IOS014_forgotPassphraseChecksThePhraseThenReplacesTheVault`, `IOS014_aPhraseOfAnotherWalletIsAMismatch` | U-02's `forgot.test.ts` same names (Settings reuses the flow) |
| `SecurityViewModelTests.IOS109_wipeNeedsTheSentenceThenRemovesEveryWalletAndDestroysTheVault` | `IOS009_existingDataPromptAndDeleteAllWithTypedSentence`, `IOS109_wipeRemovesClosedWalletsToo`, `IOS109_anUnencryptedVaultNeedsNoPassphrase`; e2e `IOS009_deleteAllWithTypedSentence` |
| `SecurityViewModelTests.IOS109_aFailedRemovalStopsBeforeTheVaultIsDestroyed` | same name, `IOS109_aClosedWalletThatCannotOpenStopsTheWipeBeforeAnyRemoval`, `IOS109_aStoppedWipeSaysWhatItAlreadyRemoved`, `IOS109_aWipeNeedsTheListOfEveryWallet` (D32), `IOS109_aVaultThatCannotBeDeletedStopsTheWipeAndATryAgainFinishesIt`, `IOS109_theWipeIsDoneOnlyWhenTheDeletionAnswersNoVault` (D33), `IOS109_aFailedStatusReadAfterTheDeletionStillEndsTheWipe` (D43), `IOS109_aSecondFailedDeletionStopsAgainAndSaysWhy` (D44), `IOS109_aClosedSheetDuringThePassphraseDeletesNothing` (D31), `IOS109_theWarningSaysHowEachKindOfWalletComesBack` (D34); e2e `IOS009_aVaultThatCannotBeDeletedIsSaidNotCoveredByOnboarding`, `IOS009_IOS110_destructiveConfirmationsTakeNoFocus`; `IOS109_aSheetMountedAgainStillWipes` (D37), `IOS109_aSecondClickStartsNoSecondWipe` (D41); `shellBridge.test.ts` `IOS109_aMenuCommandLeavesThePageInPlace`, `IOS109_aLinkIsNotOpened` (D38) |
| `QuickUnlockServiceTests.IOS011_*`, `IOS016_spendLimitOptionsOnly`, `IOS014_IOS109_recoveryAndDestroyDropTheStoredKey` | `dw-vault/tests/quick_unlock.rs` with an injected provider; physical-device checks in H-08 |
| `AutoLockTests.IOS015_defaultIsNeverAndTheIntervalPersists` | `IOS015_autoLockDefaultsToNeverAndIsSet`; dw-app `settings.rs` `a_written_file_reads_back` |
| `AutoLockTests.IOS015_inactivityLocksOnceUntilActivity` | `autoLock.test.ts` `IOS015_locksAfterTheWaitWithoutInput`, `IOS015_inputRestartsTheWait`, `IOS015_disarmingStopsIt`, `IOS015_armedOnlyWhileAnEncryptedVaultHoldsItsKey`; e2e `IOS015_autoLockLocksAfterTheChosenIdleTime` |
| `AutoLockTests.IOS015_sleepScreenLockAndIdleEvents` | not ported: the OS's sleep and screen-lock events are W-02's; this window's own input is the idle signal (D12) |
| `SettingsStoreTests.defaultsWithoutFiles` | dw-app `settings.rs` `a_missing_file_reads_as_the_defaults` |
| `SettingsStoreTests.updatesPersistAndNotify` | `a_written_file_reads_back`; T1 step 6 (the file after a relaunch) |
| `SettingsStoreTests.decimalDigitsOutsideTwoToEightAreRejected` | `out_of_range_values_are_refused`; `options.test.ts` `QT020_QT036_QT039_…` |
| `SettingsStoreTests.corruptFilesMoveToBackupAndDefaultsApply`, `olderFilesWithMissingKeysStillLoad` | `an_unreadable_or_hand_edited_file_falls_back` (no backup copy: the file holds display settings only, D8) |
| `SettingsStoreTests.unwritableLocationReportsSettingsWriteFailed` | not ported as such: dw-app's write error reaches General as "The settings could not be saved." (`useSavePrefs`); refusals in `QT020_QT036_QT039_…` |

QT and IOS parity rows keep their status (D20): the rows above that are not yet stay open with
their owning task.
