import type { Tree } from "../core";

/** The screens the engine gives for a refused open, by their keys; each value is the engine's English
 * (dw-store-upgrade's copy), `refused` the refusal screen's lines and buttons. The screen shows the
 * engine's own text for a key missing here. `folder` is the network's data folder. `retry` is the
 * screen for an upgrade that stopped on the machine (`copy::retry_copy_for`). `notice` is the banner over
 * the wallet once an upgrade opened it without a before-upgrade copy it can restore (`copy::notice_line`);
 * its `dismiss` is the renderer's own. `restore` and
 * `restored` are the restore flow's (MG's restore copy): the renderer's own screens for `storage_restore`,
 * its confirm and banner, and the foreign screen's keys, which come in the engine's screen. `refused.recover`
 * is the way out for a damaged store or retired backup in the engine's screen, and the Restore screen's once a restore
 * was refused for a shielded hold (`recover.restoreHeld`); `recover` is the renderer's own
 * confirm for it, `folder` there the refused folder. `notPrivate`
 * is the renderer's own screen for `storage_not_private`: `folder` there is the directory others can
 * change, and `reason` says why. */
export const storeUpgrade = {
  recover: {
    confirm: {
      title: "Set up your wallets again?",
      text: "DashPay Desktop restarts with a new, empty data folder. Reconnect your hardware wallet or restore a software wallet from its recovery phrase. Never type your device’s recovery words here. Nothing in {folder} will change.",
      "text@mobile":
        "DashPay Desktop closes. Open it again to start with new wallet data, then restore your wallets from their recovery phrases. The wallet data you have now stays in the app.",
      confirm: "Restart and set up",
      "confirm@mobile": "Close and set up",
      cancel: "Cancel",
    },
    /** The Restore screen's way out once Restore earlier data was refused for a shielded hold and the
     * screen offers Set up from recovery phrase; it replaces `refused.wayOut.restore` there. */
    restoreHeld:
      "DashPay Desktop can't restore your earlier wallet data, because it doesn't know yet whether a Shielded payment from one of your wallets went through. Choose Set up from recovery phrase to start again in a new data folder. After restart, choose Use a hardware wallet to reconnect your device. Never type your device’s recovery words here. Restore software wallets with their own recovery phrases. DashPay Desktop leaves {folder} as it is. If a payment, a username or identity registration, an identity balance top-up or a governance proposal was in progress, or a software wallet’s recovery phrase is missing, choose Report a problem first. If you restart DashPay Desktop, choose Restore earlier data again to get this choice back.",
    "restoreHeld@mobile":
      "DashPay Desktop can't restore your earlier wallet data, because it doesn't know yet whether a Shielded payment from one of your wallets went through. Choose Set up from recovery phrase to start again with new wallet data, and restore your wallets with their recovery phrases. The old wallet data stays in the app. If a payment, a username or identity registration, an identity balance top-up, a governance proposal or a masternode transaction was in progress, or a recovery phrase is missing, choose Report a problem first. If you close DashPay Desktop, choose Restore earlier data again to get this choice back.",
  },
  notPrivate: {
    title: "DashPay Desktop can't use this data folder",
    "title@mobile": "DashPay Desktop can't use its wallet data",
    text: "Other accounts on this computer can change files in {folder}. To keep your wallet safe, DashPay Desktop won't open it until only your account can change that folder.\n\nChange the folder's permissions so only you can write to it, then try again. Your wallet files weren't changed.",
    "text@mobile":
      "Something else on this phone can change DashPay Desktop's wallet data. To keep your wallet safe, DashPay Desktop won't open it. Your wallet data wasn't changed.\n\nDon't remove the app: that deletes the wallet data on this phone. Close DashPay Desktop and open it again. If you see this again, choose Report a problem.",
    reason: {
      groupWritable: "Your group can write to it.",
      "groupWritable@mobile": "Its permissions let others write to it.",
      otherWritable: "Every account can write to it.",
      "otherWritable@mobile": "Its permissions let others write to it.",
      otherOwner: "Another account owns it.",
      "otherOwner@mobile": "It belongs to another account.",
    },
    retry: "Try again",
    report: "Report a problem",
    quit: "Quit",
  },
  refused: {
    title: "DashPay Desktop can't open this wallet data safely",
    intro: "This version of DashPay Desktop can't safely open the wallet data in {folder}",
    "intro@mobile": "This version of DashPay Desktop can't safely open the wallet data on this phone",
    unchanged:
      "DashPay Desktop didn't change anything in it. Keep {folder} as it is: it may hold the only record of recent payments, and support may need it.",
    "unchanged@mobile":
      "DashPay Desktop didn't change anything in it. Don't remove the app: that deletes the wallet data on this phone, and it may hold the only record of recent payments.",
    changedByUpgrade:
      "DashPay Desktop had already started upgrading it. Keep {folder} as it is: it may hold the only record of recent payments, and support may need it.",
    "changedByUpgrade@mobile":
      "DashPay Desktop had already started upgrading it. Don't remove the app: that deletes the wallet data on this phone, and it may hold the only record of recent payments.",
    keep: "Keep {folder} as it is: it may hold the only record of recent payments, and support may need it.",
    "keep@mobile":
      "Don't remove the app: that deletes the wallet data on this phone, and it may hold the only record of recent payments.",
    quit: "Quit",
    report: "Report a problem",
    restore: "Restore earlier data",
    recover: "Set up from recovery phrase",
    /** Where nobody can tell which version opens the data: it begins a paragraph of its own after
     * `wayOut.newer`, and `wayOut.damaged` follows it. */
    startAgain: "If the newer version can't open it either, set DashPay Desktop up again as follows.",
    "startAgain@mobile": "If you still see this after the update, set DashPay Desktop up again as follows.",
    detail: {
      forkUnsupported: "it was written by a version of DashPay Desktop that this one can't upgrade from.",
      shapeMismatch:
        "its layout doesn't match the version it says it is, so another program or a test build may have changed it.",
      rehearsalFailed: "a trial upgrade on a copy of it failed, so DashPay Desktop left the real data as it was.",
      devBuild: "it was written by a development build of DashPay Desktop.",
      tooNew: "it was written by a newer version of DashPay Desktop.",
      /** Where nobody can tell which version wrote it. */
      maybeNewer: "it may have been written by a newer version of DashPay Desktop.",
      historyMismatch:
        "its upgrade history doesn't match any released version of DashPay Desktop, so this version can't tell what it contains.",
      contactsTable: "it holds contact data that this version can't read yet.",
      selfCheck: "a check DashPay Desktop runs on itself before it opens any wallet data didn't pass.",
      unexpected: "it's in a state this version doesn't expect.",
      damaged: "it can't be read as wallet data, so it may be damaged.",
    },
    wayOut: {
      previous:
        "Close this version and keep using, or reinstall, the version of DashPay Desktop you used before. If you do, don't send anything until it has finished syncing. An earlier version may offer coins this version is holding back, and a payment that uses them can fail.",
      "previous@mobile":
        "Update DashPay Desktop to the latest version, then open it again. Check that you have your recovery phrase, and never give it to anyone. If you still see this after the update, choose Report a problem.",
      newer:
        "Install that version of DashPay Desktop, or a later one, to open it. Don't open it with an earlier version.",
      "newer@mobile":
        "Update DashPay Desktop to the latest version, then open it again. Check that you have your recovery phrase, and never give it to anyone.",
      restore:
        "Earlier versions of DashPay Desktop can't open it either, because it has already been upgraded. To go back to your wallet data from before the upgrade, choose Restore earlier data. Otherwise, choose Report a problem.",
      "restore@mobile":
        "To go back to your wallet data from before the upgrade, choose Restore earlier data. DashPay Desktop then upgrades that data again. If you see this screen again after that, choose Report a problem.",
      unverified:
        "Earlier versions of DashPay Desktop can't open it either, because it has already been upgraded. A backup from before the upgrade exists, but it doesn't check out, so DashPay Desktop won't restore from it. Choose Report a problem.",
      "unverified@mobile":
        "A backup from before the upgrade exists, but it doesn't check out, so DashPay Desktop won't restore from it. Choose Report a problem.",
      retired:
        "Earlier versions of DashPay Desktop can't open it either, because it has already been upgraded. DashPay Desktop retired the backup from before the upgrade as part of removing a wallet. Choose Set up from recovery phrase to start again in a new data folder. After restart, choose Use a hardware wallet to reconnect your device. Never type your device’s recovery words here. Restore software wallets with their own recovery phrases. DashPay Desktop leaves {folder} as it is. Payment holds, in-progress operations, imported keys and other local records stay in that folder. If a payment, a governance proposal, a username or identity registration, an identity balance top-up or a masternode transaction was in progress, or a software wallet’s recovery phrase is missing, choose Report a problem first.",
      "retired@mobile":
        "DashPay Desktop retired the backup from before the upgrade as part of removing a wallet. Choose Set up from recovery phrase to start again with new wallet data, and restore your wallets with their recovery phrases. The old wallet data stays in the app, with its payment holds, in-progress operations, imported keys and other local records. If a payment, a governance proposal, a username or identity registration, an identity balance top-up or a masternode transaction was in progress, or a recovery phrase is missing, choose Report a problem first.",
      support: "Choose Report a problem.",
      supportMigrated:
        "Earlier versions of DashPay Desktop can't open it either, because it has already been upgraded. Choose Report a problem.",
      "supportMigrated@mobile": "Choose Report a problem.",
      selfCheck:
        "Quit DashPay Desktop and open it again. If you see this again, free up some disk space and try once more. If it still happens, install the latest version of DashPay Desktop. Until then, don't open this wallet data with an earlier version.",
      "selfCheck@mobile":
        "Close DashPay Desktop and open it again. If you see this again, free up some storage on the phone and try once more. If it still happens, update DashPay Desktop to the latest version. Check that you have your recovery phrase, and never give it to anyone.",
      selfCheckNotMigrated:
        "Quit DashPay Desktop and open it again. If you see this again, free up some disk space and try once more. If it still happens, install the latest version of DashPay Desktop, or keep using the version you used before. If you do, don't send anything until it has finished syncing. An earlier version may offer coins this version is holding back, and a payment that uses them can fail.",
      "selfCheckNotMigrated@mobile":
        "Close DashPay Desktop and open it again. If you see this again, free up some storage on the phone and try once more. If it still happens, update DashPay Desktop to the latest version. Check that you have your recovery phrase, and never give it to anyone.",
      damaged:
        "Choose Set up from recovery phrase to start again in a new data folder. After restart, choose Use a hardware wallet to reconnect your device. Never type your device’s recovery words here. Restore software wallets with their own recovery phrases. DashPay Desktop leaves {folder} as it is and doesn't delete anything. Balances, history, Shielded funds, identities, usernames and DashPay contacts are rebuilt from the network. Imported keys, watch-only wallets and masternode keys aren't, so add them again. Other things saved only in this wallet data, such as labels and your address book, aren't brought across, but they stay in {folder}. If a payment, a governance proposal, a username or identity registration, an identity balance top-up or a masternode transaction was in progress, or a software wallet’s recovery phrase is missing, choose Report a problem first.",
      "damaged@mobile":
        "Choose Set up from recovery phrase to start again with new wallet data, and restore your wallets with their recovery phrases. The old wallet data stays in the app. Balances, history, Shielded funds, identities, usernames and DashPay contacts are rebuilt from the network. Imported keys, watch-only wallets and masternode keys aren't, so add them again. Other things saved only in the old wallet data, such as labels and your address book, aren't brought across. If a payment, a governance proposal, a username or identity registration, an identity balance top-up or a masternode transaction was in progress, or a recovery phrase is missing, choose Report a problem first.",
    },
  },
  retry: {
    noSpace: {
      title: "DashPay Desktop couldn't finish upgrading your wallet data",
      text: "The disk is full, or DashPay Desktop couldn't write to it. Free up some space, then quit DashPay Desktop and open it again. Until then, don't open this wallet data with an earlier version.",
      "text@mobile":
        "The phone's storage is full, or DashPay Desktop couldn't write to it. Free up some space, then close DashPay Desktop and open it again. Don't remove the app to free up space: that deletes the wallet data on this phone.",
    },
  },
  notice: {
    snapshotDamaged:
      "DashPay Desktop upgraded your wallet data. The copy it saved from before the upgrade doesn't check out, so DashPay Desktop won't offer to restore it. Your wallet opened as usual. Don't delete anything in upgrade-backups: support may need it.",
    snapshotOther:
      "DashPay Desktop upgraded your wallet data. The copy in upgrade-backups from before the upgrade doesn't match this wallet, so DashPay Desktop won't offer to restore it. Your wallet opened as usual. Don't delete anything in upgrade-backups: support may need it.",
    dismiss: "Dismiss",
  },
  restored: {
    text: "DashPay Desktop is using your wallet data from before the upgrade, so anything that happened since the upgrade is missing. Until the wallet has finished syncing, coins and Shielded notes you've already spent may show as unspent, so anything that moves your funds is paused until then.",
  },
  restore: {
    banner: "Anything that moves your funds is paused until syncing finishes.",
    /** A phone's one-line notice; the sheet it opens says the rest. */
    short: "Moving funds is paused while syncing",
    waiting: {
      core: "Waiting for the wallet to finish syncing with the Dash network.",
      platform: "Waiting for DashPay Desktop's first check with Dash Platform.",
      history: "Waiting for a wallet's history to load.",
    },
    retry: "Try again",
    finishWithoutPlatform: "Finish without Dash Platform",
    finishWithoutPlatformMeaning:
      "DashPay Desktop reopens without Dash Platform, so your Dash wallet funds can be used again. Dash Platform features and Shielded syncing are off until you next start DashPay Desktop, and your Platform and Shielded funds stay paused until DashPay Desktop has checked them with Dash Platform.",
    platformOnly:
      "Your Dash wallet funds can be used again. Your Platform and Shielded funds stay paused until DashPay Desktop has finished checking this wallet with Dash Platform. That check runs while Dash Platform is on.",
    platformRestored:
      "DashPay Desktop hasn't finished checking this wallet with Dash Platform since it restored your wallet data from before the upgrade, so Platform and Shielded funds are paused and nothing was sent. The check runs while Dash Platform is on.",
    platformRestoredCancel: {
      move: "DashPay Desktop hasn't finished checking this wallet with Dash Platform since it restored your wallet data from before the upgrade, so Platform funds are paused and this cancel wasn't sent. The earlier move can still go through. The check runs while Dash Platform is on. Once it has finished, choose Cancel again.",
      payment: "DashPay Desktop hasn't finished checking this wallet with Dash Platform since it restored your wallet data from before the upgrade, so Platform funds are paused and this cancel wasn't sent. The earlier payment can still go through. The check runs while Dash Platform is on. Once it has finished, choose Cancel again.",
    },
    platformOff: "Nothing was sent: Dash Platform is off until you next start DashPay Desktop, and this needs it.",
    platformOffNotSending: "Dash Platform is off until you next start DashPay Desktop, and this needs it.",
    finishBusy: {
      waitBefore: "Wait for {flows} to finish before DashPay Desktop can reopen without Dash Platform.",
      waitOrStopMixing: "Wait for {flows} to finish, or stop mixing, before DashPay Desktop can reopen without Dash Platform.",
      waitBeforeLockStops: "Wait for {flows} to finish before DashPay Desktop can reopen without Dash Platform. Locking the wallet stops {stops}.",
      waitOrStopMixingLockStops: "Wait for {flows} to finish, or stop mixing, before DashPay Desktop can reopen without Dash Platform. Locking the wallet stops {stops}.",
      stopMixing: "Stop mixing before DashPay Desktop can reopen without Dash Platform.",
      busyDraining: "DashPay Desktop is still finishing a request. Choose Finish without Dash Platform again once it's done.",
    },
    finishFailed: "DashPay Desktop couldn't reopen without Dash Platform, so it opened as usual. You can try again from here. Details: {error}",
    historyFailed: "DashPay Desktop couldn't load the history of {wallet}, so it can't finish checking the wallet data it restored. Anything that moves your funds stays paused.",
    clearFailed:
      "DashPay Desktop finished checking the wallet data it restored, but couldn't save that the check is done, so anything that moves your funds stays paused. The disk may be full, or DashPay Desktop may not be able to write to it. Free up some space, then try again. If this keeps happening, report a problem.",
    confirm: {
      title: "Restore wallet data from before the upgrade?",
      text: "DashPay Desktop restarts and puts back the wallet data it saved before the upgrade, so the wallet won't show anything recorded since then. Until the wallet has finished syncing, coins and Shielded notes you've already spent may show as unspent. The wallet data recorded since the upgrade is kept in the upgrade-backups folder inside {folder}. Don't delete it: it may hold the only record of a recent payment.\n\nThis version of DashPay Desktop pauses sending until syncing finishes. An earlier version doesn't. If you open the wallet with one, don't send anything until it has finished syncing. An earlier version may offer coins this version is holding back, and a payment that uses them can fail.\n\nIf DashPay Desktop closes before the restore finishes, start this version again before you open an earlier one.",
      "text@mobile":
        "DashPay Desktop closes. Open it again: it puts back the wallet data it saved before the upgrade and upgrades it again, so the wallet won't show anything recorded since then. Until the wallet has finished syncing, coins and Shielded notes you've already spent may show as unspent, and sending is paused. The wallet data recorded since the upgrade stays in the app. Don't remove the app: that deletes it, and it may hold the only record of a recent payment.\n\nIf DashPay Desktop closes before the restore finishes, open it again to finish.",
      confirm: "Restart and restore",
      "confirm@mobile": "Close and restore",
      cancel: "Cancel",
    },
    refused: {
      title: "The earlier wallet data couldn't be restored",
      text: "DashPay Desktop couldn't use the wallet data it saved before the upgrade, so nothing was changed. The wallet is using the same data as before you chose to restore.",
      ok: "OK",
    },
    noSpace: {
      title: "Not enough disk space to restore",
      "title@mobile": "Not enough storage to restore",
      text: "DashPay Desktop needs more free disk space to restore your wallet data from before the upgrade, so nothing was changed. Free up space on the disk that holds {folder}, then choose to restore again.",
      "text@mobile":
        "DashPay Desktop needs more free storage to restore your wallet data from before the upgrade, so nothing was changed. Free up space on the phone, then choose to restore again. Don't remove the app: that deletes the wallet data on this phone.",
      ok: "OK",
    },
    held: {
      text: "Nothing was restored. DashPay Desktop doesn't know yet whether a Shielded payment from one of your wallets went through, and restoring earlier data would lose track of it.",
      inFlight: "That payment was still in progress, and DashPay Desktop can check it only once it can open your current wallet data.",
      next: "Choose Set up from recovery phrase to start again in a new data folder. After restart, choose Use a hardware wallet to reconnect your device. Never type your device’s recovery words here. Restore software wallets with their own recovery phrases. DashPay Desktop leaves {folder} as it is. If a payment, a username or identity registration, an identity balance top-up or a governance proposal was in progress, or a software wallet’s recovery phrase is missing, choose Report a problem first.",
      "next@mobile":
        "Choose Set up from recovery phrase to start again with new wallet data, and restore your wallets with their recovery phrases. The old wallet data stays in the app. If a payment, a username or identity registration, an identity balance top-up, a governance proposal or a masternode transaction was in progress, or a recovery phrase is missing, choose Report a problem first.",
    },
    notStarted: {
      title: "DashPay Desktop couldn't start restoring your wallet data",
      text: "DashPay Desktop couldn't start putting back the wallet data it saved before the upgrade, so nothing was changed: your wallet data is as it was before you chose to restore. Check that DashPay Desktop can read and write {folder} and that no other program is using it, then restart DashPay Desktop to try again. To keep your current wallet data instead, choose Cancel restore. If it still can't start, choose Report a problem.",
      "text@mobile":
        "DashPay Desktop couldn't start putting back the wallet data it saved before the upgrade, so nothing was changed: your wallet data is as it was before you chose to restore. Don't remove the app: that deletes the wallet data on this phone. Make sure the phone has free storage, then close DashPay Desktop and open it again to try once more. To keep your current wallet data instead, choose Cancel restore. If it still can't start, choose Report a problem.",
      held: {
        inFlight:
          "DashPay Desktop didn't start putting back the wallet data it saved before the upgrade, because it doesn't know yet whether a Shielded payment from one of your wallets went through, and restoring would lose track of it. Nothing was changed: your wallet data is as it was before you chose to restore, and restarting won't change this. To stop restoring, choose Cancel restore. You can then choose Set up from recovery phrase instead. If something was in progress, choose Report a problem first.",
        "inFlight@mobile":
          "DashPay Desktop didn't start putting back the wallet data it saved before the upgrade, because it doesn't know yet whether a Shielded payment from one of your wallets went through, and restoring would lose track of it. Nothing was changed: your wallet data is as it was before you chose to restore, and opening DashPay Desktop again won't change this. Don't remove the app: that deletes the wallet data on this phone. To stop restoring, choose Cancel restore. You can then choose Set up from recovery phrase instead. If something was in progress, choose Report a problem first.",
        carriedOver:
          "DashPay Desktop didn't start putting back the wallet data it saved before the upgrade, because it doesn't know whether a Shielded payment from one of your wallets went through, or couldn't read its record of one, and restoring would lose track of it. Nothing was changed: your wallet data is as it was before you chose to restore. Check that DashPay Desktop can read and write {folder} and that no other program is using it, then restart DashPay Desktop. If you see this again, choose Cancel restore. You can then choose Set up from recovery phrase instead. If something was in progress, choose Report a problem first.",
        "carriedOver@mobile":
          "DashPay Desktop didn't start putting back the wallet data it saved before the upgrade, because it doesn't know whether a Shielded payment from one of your wallets went through, or couldn't read its record of one, and restoring would lose track of it. Nothing was changed: your wallet data is as it was before you chose to restore. Don't remove the app: that deletes the wallet data on this phone. Close DashPay Desktop and open it again. If you see this again, choose Cancel restore. You can then choose Set up from recovery phrase instead. If something was in progress, choose Report a problem first.",
      },
      restart: "Restart",
      "restart@mobile": "Close DashPay Desktop",
      cancel: "Cancel restore",
      report: "Report a problem",
      quit: "Quit",
    },
    incomplete: {
      title: "DashPay Desktop couldn't finish restoring your wallet data",
      text: "DashPay Desktop stopped partway through putting back the wallet data it saved before the upgrade, so it hasn't opened the wallet data in {folder}. The data saved before the upgrade and the data it was replacing are both still in the upgrade-backups folder inside {folder}: don't delete anything there. Make sure the disk has free space and that DashPay Desktop can write to {folder}, then restart DashPay Desktop to finish. Don't open an earlier version of DashPay Desktop until this one has finished. If it still can't finish, choose Report a problem.",
      "text@mobile":
        "DashPay Desktop stopped partway through putting back the wallet data it saved before the upgrade, so it hasn't opened the wallet. The data saved before the upgrade and the data it was replacing are both still in the app. Don't remove the app: that deletes them. Make sure the phone has free storage, then close DashPay Desktop and open it again to finish. If it still can't finish, choose Report a problem.",
      restart: "Restart",
      "restart@mobile": "Close DashPay Desktop",
      report: "Report a problem",
      quit: "Quit",
    },
    holdsUnchecked: {
      title: "DashPay Desktop couldn't finish this restore",
      text: "A test build of DashPay Desktop started restoring your wallet data from before the upgrade, and this version can't tell whether finishing it would lose track of a Shielded payment, so it hasn't opened the wallet data in {folder}. Don't delete anything in the upgrade-backups folder inside {folder}. Choose Report a problem.",
      "text@mobile":
        "A test build of DashPay Desktop started restoring your wallet data from before the upgrade, and this version can't tell whether finishing it would lose track of a Shielded payment, so it hasn't opened the wallet data. Don't remove the app: that deletes the wallet data on this phone. Choose Report a problem.",
    },
    foreign: {
      title: "These wallet files don't match the restore",
      text: "DashPay Desktop was restoring your wallet data from before the upgrade, but the wallet files now in {folder} don't match that data, so it stopped without changing them. Another version of DashPay Desktop or another program may have replaced them.",
      "text@mobile":
        "DashPay Desktop was restoring your wallet data from before the upgrade, but the wallet files now on this phone don't match that data, so it stopped without changing them. Don't remove the app: that deletes the wallet data on this phone.",
      keep: "Keep the current files",
      keepMeaning:
        "This stops the restore and opens the files in {folder} as they are now. Nothing is deleted: the wallet data saved before the upgrade, and the copy taken when the restore started, stay in the upgrade-backups folder.",
      "keepMeaning@mobile":
        "This stops the restore and opens the wallet files as they are now. Nothing is deleted: the wallet data saved before the upgrade, and the copy taken when the restore started, stay in the app.",
      quit: "Quit",
    },
  },
} as const satisfies Tree;
